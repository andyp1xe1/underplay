mod colours;
mod drivers;
mod instance;

use std::process::ExitCode;

pub use colours::{look, watch};
pub use drivers::install as install_drivers;
pub use instance::called;

pub const TRAY: &str = "Tray.qml";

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
