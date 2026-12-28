use std::ffi::c_void;

use windows::core::{Interface, Result, GUID};
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager};

pub(super) struct Gpu {
    pub(super) name: String,
    pub(super) luid: LUID,
    adapter: IDXGIAdapter1,
}

pub(super) struct Device {
    pub(super) device: ID3D11Device,
    pub(super) context: ID3D11DeviceContext,
    pub(super) manager: IMFDXGIDeviceManager,
}

impl Gpu {
    pub(super) fn all() -> Result<Vec<Gpu>> {
        unsafe {
            let factory: IDXGIFactory6 = CreateDXGIFactory1()?;
            let adapters = (0..).map_while(|i| {
                let order = DXGI_GPU_PREFERENCE_MINIMUM_POWER;
                factory
                    .EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, order)
                    .ok()
            });
            let mut gpus = Vec::new();
            for adapter in adapters {
                let about = adapter.GetDesc1()?;
                if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let name = String::from_utf16_lossy(&about.Description);
                gpus.push(Gpu {
                    name: name.trim_end_matches('\0').to_owned(),
                    luid: about.AdapterLuid,
                    adapter,
                });
            }
            Ok(gpus)
        }
    }

    pub(super) fn open(&self) -> Result<Device> {
        let (mut device, mut context) = (None, None);
        let (mut manager, mut token) = (None, 0);
        unsafe {
            D3D11CreateDevice(
                &self.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let device: ID3D11Device = some(device)?;
            let manager: IMFDXGIDeviceManager = some(manager)?;
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            manager.ResetDevice(&device, token)?;
            Ok(Device {
                device,
                context: some(context)?,
                manager,
            })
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
