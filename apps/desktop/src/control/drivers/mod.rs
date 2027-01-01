#[cfg(feature = "fake")]
mod simulated;

use underplay::Capability;

use crate::platform::{self, Outcome};

/// Whether virtual devices need drivers on this system.
pub fn are_needed() -> bool {
    #[cfg(feature = "fake")]
    if simulated::are_needed() {
        return true;
    }
    platform::NEEDS_DRIVERS
}

pub fn supported() -> Option<Vec<Capability>> {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        let supported = underplay::supported().unwrap_or_default();
        return Some(
            supported
                .into_iter()
                .filter(|c| !matches!(c, Capability::VirtualScreen | Capability::VirtualSpeaker))
                .collect(),
        );
    }
    match underplay::supported() {
        Ok(supported) => {
            log::info!("supported: {supported:?}");
            Some(supported)
        }
        Err(error) => {
            log::warn!("{error}");
            None
        }
    }
}

/// Returns what is supported afterwards.
pub fn install() -> (Outcome, Option<Vec<Capability>>) {
    #[cfg(feature = "fake")]
    if simulated::are_missing() {
        return (simulated::install(), supported());
    }
    (platform::install_drivers(), supported())
}
