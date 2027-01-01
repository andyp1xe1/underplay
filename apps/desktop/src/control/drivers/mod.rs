#[cfg(feature = "fake")]
mod simulated;

use underplay::Virtual;

use crate::platform::{self, Outcome};

/// Whether virtual devices need drivers on this system.
pub fn are_needed() -> bool {
    #[cfg(feature = "fake")]
    if simulated::are_needed() {
        return true;
    }
    platform::NEEDS_DRIVERS
}

pub fn supported() -> Vec<Virtual> {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        return Vec::new();
    }
    underplay::supported()
}

/// Returns what is supported afterwards.
pub fn install() -> (Outcome, Vec<Virtual>) {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        return (simulated::install(), supported());
    }
    (platform::install_drivers(), supported())
}
