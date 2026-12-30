// The first instance waits for an event. Later ones set it, so that the first shows its window, and
// end. The event exists as long as the first instance.

use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

use crate::control::devices::APP;

pub fn is_first() -> bool {
    match event() {
        Ok((event, true)) => unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            SetEvent(event).is_err()
        },
        _ => true,
    }
}

#[allow(clippy::disallowed_methods)]
pub fn called(mut open: impl FnMut() + Send + 'static) {
    std::thread::spawn(move || {
        if let Ok((event, _)) = event() {
            while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
                open();
            }
        }
    });
}

fn event() -> Result<(HANDLE, bool)> {
    let name = HSTRING::from(format!(r"Local\{APP}.open"));
    unsafe {
        let event = CreateEventW(None, false, false, &name)?;
        Ok((event, GetLastError() == ERROR_ALREADY_EXISTS))
    }
}
