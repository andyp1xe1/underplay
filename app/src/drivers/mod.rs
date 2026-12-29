#[cfg(feature = "fake")]
mod simulated;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(windows)]
pub use windows::install_as_administrator;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Outcome {
    Installed,
    Declined,
    Failed,
}

pub fn are_missing() -> bool {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        return true;
    }
    !cordless::missing_drivers().is_empty()
}

pub fn install() -> Outcome {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        return simulated::install();
    }
    #[cfg(windows)]
    return windows::install();
    #[cfg(not(windows))]
    Outcome::Failed
}
