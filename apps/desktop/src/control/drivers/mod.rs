#[cfg(feature = "fake")]
mod simulated;

use crate::platform::{self, Outcome};

pub fn are_missing() -> bool {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        return true;
    }
    !underplay::missing_drivers().is_empty()
}

pub fn install() -> Outcome {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        return simulated::install();
    }
    platform::install_drivers()
}
