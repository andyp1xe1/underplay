// Everything that differs between systems. Each has the same functions, and nothing else in the
// application asks which system it runs on.

#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(windows, path = "windows/mod.rs")]
#[cfg_attr(windows, allow(unsafe_code))]
mod system;

pub use system::{called, install_drivers, look, start, watch, TRAY};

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
