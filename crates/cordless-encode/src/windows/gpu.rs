use std::ffi::c_void;

use windows::core::{Interface, Result, GUID};
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager};

use crate::Gpu;

pub(super) struct Card {
    pub(super) name: String,
    pub(super) luid: LUID,
    adapter: IDXGIAdapter1,
    device: Option<ID3D11Device>,
}

pub(super) struct Device {
    pub(super) device: ID3D11Device,
    pub(super) context: ID3D11DeviceContext,
    pub(super) manager: IMFDXGIDeviceManager,
}

impl Card {
    pub(super) fn all() -> Result<Vec<Card>> {
        unsafe {
            let factory: IDXGIFactory6 = CreateDXGIFactory1()?;
            let adapters = (0..).map_while(|i| {
                let order = DXGI_GPU_PREFERENCE_MINIMUM_POWER;
                factory
                    .EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, order)
                    .ok()
            });
            let mut cards = Vec::new();
            for adapter in adapters {
                let is_software = DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32;
                if adapter.GetDesc1()?.Flags & is_software == 0 {
                    cards.push(Card::new(adapter, None)?);
                }
            }
            Ok(cards)
        }
    }

    pub(super) fn of(gpu: &Gpu) -> Result<Card> {
        unsafe {
            let adapter = gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?;
            Card::new(adapter.cast()?, Some(gpu.device.clone()))
        }
    }

    fn new(adapter: IDXGIAdapter1, device: Option<ID3D11Device>) -> Result<Card> {
        let about = unsafe { adapter.GetDesc1()? };
        let name = String::from_utf16_lossy(&about.Description);
        Ok(Card {
            name: name.trim_end_matches('\0').to_owned(),
            luid: about.AdapterLuid,
            adapter,
            device,
        })
    }

    pub(super) fn open(&self) -> Result<Device> {
        let device = match &self.device {
            Some(device) => device.clone(),
            None => self.create_device()?,
        };
        let (mut manager, mut token) = (None, 0);
        unsafe {
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = some(manager)?;
            manager.ResetDevice(&device, token)?;
            let context = device.GetImmediateContext()?;
            Ok(Device {
                device,
                context,
                manager,
            })
        }
    }

    fn create_device(&self) -> Result<ID3D11Device> {
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                &self.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device: ID3D11Device = some(device)?;
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            Ok(device)
        }
    }
}

pub(super) unsafe fn make<T: Interface>(
    create: impl FnOnce(*const GUID, *mut *mut c_void) -> Result<()>,
) -> Result<T> {
    let mut made = None::<T>;
    create(&T::IID, (&raw mut made).cast())?;
    some(made)
}

pub(super) fn some<T>(made: Option<T>) -> Result<T> {
    made.ok_or_else(|| windows::Win32::Foundation::E_POINTER.into())
}
