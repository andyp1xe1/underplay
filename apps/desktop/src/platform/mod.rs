// Everything that differs between systems. Each has the same functions, and nothing else in the
// application asks which system it runs on.

use std::path::PathBuf;

#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(windows, path = "windows/mod.rs")]
#[cfg_attr(windows, allow(unsafe_code))]
mod system;

pub use system::{called, computer_name, install_drivers, look, start, watch, TRAY};
pub use system::{download, lock, update, Download, INSTALLER};
pub use system::{IS_POINTER_LIVE, NEEDS_DRIVERS};

/// Folder with the licenses of everything in the package, if it has one.
#[allow(clippy::disallowed_methods)]
pub fn licenses() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?.join(system::LICENSES);
    folder.is_dir().then_some(folder)
}

/// Colours of the desktop.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Look {
    pub is_dark: bool,
    pub is_bar_dark: bool,
    /// As `#rrggbb`, if the desktop has one.
    pub accent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Outcome {
    Installed,
    Declined,
    Failed,
}
