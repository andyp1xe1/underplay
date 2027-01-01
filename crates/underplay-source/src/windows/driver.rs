use std::sync::OnceLock;

use windows::core::{Owned, GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows::Win32::Foundation::{ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Threading::CreateEventW;
#[cfg(feature = "speaker")]
use windows::Win32::System::Threading::SetEvent;
use windows::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED};

use crate::{Error, Result};

pub(super) fn failed(e: windows::core::Error) -> Error {
    Error::Failed(e.to_string())
}

pub(super) fn start_com() -> windows::core::Result<()> {
    static STARTED: OnceLock<windows::core::Result<()>> = OnceLock::new();
    let start = || unsafe { CoIncrementMTAUsage() }.map(drop);
    STARTED.get_or_init(start).clone()
}

pub(super) struct Event(pub(super) Owned<HANDLE>);

unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    pub(super) fn new() -> windows::core::Result<Event> {
        unsafe { Ok(Event(Owned::new(CreateEventW(None, true, false, None)?))) }
    }
}

#[cfg(feature = "speaker")]
impl Event {
    pub(super) fn automatic() -> windows::core::Result<Event> {
        unsafe { Ok(Event(Owned::new(CreateEventW(None, false, false, None)?))) }
    }

    pub(super) fn set(&self) {
        let _ = unsafe { SetEvent(*self.0) };
    }
}

pub(super) fn path(driver: &GUID) -> Option<Vec<u16>> {
    let (mut length, present) = (0, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    let none = PCWSTR::null();
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut length, driver, none, present) != CR_SUCCESS {
            return None;
        }
        let mut path = vec![0; length as usize];
        let result = CM_Get_Device_Interface_ListW(driver, none, &mut path, present);
        let is_found = result == CR_SUCCESS && path.first().is_some_and(|&c| c != 0);
        is_found.then_some(path)
    }
}

pub(super) fn open(driver: &GUID, name: &str) -> Result<Owned<HANDLE>> {
    let missing = || Error::DriverMissing(format!("{name} is not installed"));
    let path = path(driver).ok_or_else(missing)?;
    unsafe {
        let handle = CreateFileW(
            PCWSTR(path.as_ptr()),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            None,
        );
        handle
            .map(|handle| Owned::new(handle))
            .map_err(|e| Error::Unavailable(format!("{name}: {e}")))
    }
}

pub(super) fn request(driver: HANDLE, code: u32, input: &[u8], output: &mut [u8]) -> Result<()> {
    unsafe {
        let done = Event::new().map_err(failed)?;
        let mut state = OVERLAPPED {
            hEvent: *done.0,
            ..OVERLAPPED::default()
        };
        let started = DeviceIoControl(
            driver,
            code,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            Some(output.as_mut_ptr().cast()),
            output.len() as u32,
            None,
            Some(&mut state),
        );
        match started {
            Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => Err(failed(e)),
            _ => GetOverlappedResult(driver, &state, &mut 0, true).map_err(failed),
        }
    }
}
