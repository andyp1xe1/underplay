// WinHTTP uses the proxy and the certificates of Windows, which schools and companies set up.
// Its handles can be used in any thread.
//
// The installer is started as the user and asks for an administrator itself. Started as
// administrator, it could not open the application as the user afterwards.

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;

use windows::core::{w, Error, Result, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::platform::Outcome;

pub const INSTALLER: Option<&str> = Some("Underplay-setup.exe");

const OPTIONS: [&str; 4] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE"];
// Exit codes of Inno Setup.
const INSTALLED: i32 = 0;
const DECLINED: i32 = 2;
const FOUND: u32 = 200;

struct Handle(*mut c_void);

unsafe impl Send for Handle {}

impl Handle {
    fn new(handle: *mut c_void) -> Result<Handle> {
        match handle.is_null() {
            true => Err(Error::from_thread()),
            false => Ok(Handle(handle)),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

pub struct Download {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    size: u64,
}

impl Download {
    /// 0 if the server does not tell it.
    pub fn size(&self) -> u64 {
        self.size
    }
}

impl Read for Download {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut length = 0;
        let size = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        unsafe {
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr().cast(),
                size,
                &mut length,
            )
        }?;
        Ok(length as usize)
    }
}

pub fn download(url: &str) -> io::Result<Download> {
    let download = open(url)?;
    match number(&download.request, WINHTTP_QUERY_STATUS_CODE) {
        Some(FOUND) => Ok(download),
        status => Err(io::Error::other(format!("status {status:?}"))),
    }
}

fn open(url: &str) -> Result<Download> {
    let url: Vec<u16> = url.encode_utf16().collect();
    let mut parts = URL_COMPONENTS {
        dwStructSize: size_of::<URL_COMPONENTS>() as u32,
        dwHostNameLength: u32::MAX,
        dwUrlPathLength: u32::MAX,
        ..Default::default()
    };
    unsafe { WinHttpCrackUrl(&url, 0, &mut parts) }?;
    let host = text(parts.lpszHostName.0, parts.dwHostNameLength);
    let path = text(parts.lpszUrlPath.0, parts.dwUrlPathLength);
    let flags = match parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS {
        true => WINHTTP_FLAG_SECURE,
        false => WINHTTP_OPEN_REQUEST_FLAGS(0),
    };
    let none = PCWSTR::null();
    unsafe {
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(w!("Underplay"), proxy, none, none, 0))?;
        let connection = Handle::new(WinHttpConnect(session.0, &host, parts.nPort, 0))?;
        let get = w!("GET");
        let types = std::ptr::null();
        let request = WinHttpOpenRequest(connection.0, get, &path, none, none, types, flags);
        let request = Handle::new(request)?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let size = number(&request, WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or_default();
        Ok(Download {
            request,
            _connection: connection,
            _session: session,
            size: size.into(),
        })
    }
}

fn text(start: *const u16, length: u32) -> HSTRING {
    HSTRING::from_wide(unsafe { std::slice::from_raw_parts(start, length as usize) })
}

fn number(request: &Handle, header: u32) -> Option<u32> {
    let mut number = 0u32;
    let mut size = size_of::<u32>() as u32;
    let query = header | WINHTTP_QUERY_FLAG_NUMBER;
    let place = Some((&raw mut number).cast());
    let none = std::ptr::null_mut();
    unsafe { WinHttpQueryHeaders(request.0, query, PCWSTR::null(), place, &mut size, none) }
        .ok()?;
    Some(number)
}

/// Opens a file that others can read, but not change or replace while it is open.
pub fn lock(file: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).share_mode(FILE_SHARE_READ.0).open(file)
}

/// Returns only if the installer has not ended this process.
pub fn update(installer: &Path) -> Outcome {
    let status = Command::new(installer).args(OPTIONS).status();
    match status.map(|status| status.code()) {
        Ok(Some(INSTALLED)) => Outcome::Installed,
        Ok(Some(DECLINED)) => Outcome::Declined,
        other => {
            eprintln!("{}: {other:?}", installer.display());
            Outcome::Failed
        }
    }
}
