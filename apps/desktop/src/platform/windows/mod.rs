mod colours;
mod drivers;
mod instance;
mod updates;

use std::process::ExitCode;

use windows::core::PWSTR;
use windows::Win32::System::SystemInformation::{
    ComputerNamePhysicalDnsHostname, GetComputerNameExW,
};

pub use colours::{look, watch};
pub use drivers::install as install_drivers;
pub use instance::called;
pub use updates::{download, lock, update, Download, INSTALLER};

pub const TRAY: &str = "Tray.qml";
pub const IS_POINTER_LIVE: bool = true;
pub const NEEDS_DRIVERS: bool = true;
/// From the folder of the program.
pub const LICENSES: &str = "licenses";

pub fn computer_name() -> Option<String> {
    let mut size = 0;
    let format = ComputerNamePhysicalDnsHostname;
    let _ = unsafe { GetComputerNameExW(format, None, &mut size) };
    let mut name = vec![0; size as usize];
    unsafe { GetComputerNameExW(format, Some(PWSTR(name.as_mut_ptr())), &mut size) }.ok()?;
    String::from_utf16(name.get(..size as usize)?).ok()
}

/// Prepares the process, or returns its exit code if there is nothing to show.
pub fn start() -> Option<ExitCode> {
    if let Some(code) = drivers::act_as_administrator() {
        return Some(code);
    }
    if !instance::is_first() {
        return Some(ExitCode::SUCCESS);
    }
    colours::allow_dark_menus();
    None
}
