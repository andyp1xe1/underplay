// `UNDERPLAY_UPDATE=ready` simulates a new version. The first attempt to install it fails.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use underplay::CancellationToken;

use super::{Step, Version, NOT_INSTALLED};

pub const VERSION: Version = Version::new(0, 2, 0);
const PART_TAKES: Duration = Duration::from_millis(40);
const INSTALL_TAKES: Duration = Duration::from_secs(3);

static HAS_FAILED: AtomicBool = AtomicBool::new(false);

#[allow(clippy::disallowed_methods)]
pub fn is_wanted() -> bool {
    std::env::var("UNDERPLAY_UPDATE").is_ok_and(|value| value == "ready")
}

#[allow(clippy::disallowed_methods)]
pub fn fetch(cancel: CancellationToken) -> impl Iterator<Item = Step> {
    let mut has_ended = false;
    let percents = (0..=100).map(Step::Percent).chain([Step::Fetched]);
    percents.map_while(move |step| {
        std::thread::sleep(PART_TAKES);
        let is_cancelled = cancel.is_cancelled();
        let next = (!has_ended).then_some(if is_cancelled {
            Step::Ended(None)
        } else {
            step
        });
        has_ended |= is_cancelled;
        next
    })
}

#[allow(clippy::disallowed_methods)]
pub fn install() -> Step {
    std::thread::sleep(INSTALL_TAKES);
    let has_failed = HAS_FAILED.swap(true, Ordering::Relaxed);
    Step::Ended((!has_failed).then_some(NOT_INSTALLED))
}
