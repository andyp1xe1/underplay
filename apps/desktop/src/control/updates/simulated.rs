// `UNDERPLAY_UPDATE=ready` simulates a new version. The first attempt to install it fails. With `none`,
// this version is the newest, and the first check fails.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use underplay::CancellationToken;

use super::{Check, Step, Version, NOT_INSTALLED};

const VERSION: Version = Version::new(0, 2, 0);
const CHECK_TAKES: Duration = Duration::from_secs(1);
const PART_TAKES: Duration = Duration::from_millis(40);
const INSTALL_TAKES: Duration = Duration::from_secs(3);

static HAS_FAILED: AtomicBool = AtomicBool::new(false);

pub fn is_wanted() -> bool {
    wanted().is_some()
}

#[allow(clippy::disallowed_methods)]
fn wanted() -> Option<String> {
    std::env::var("UNDERPLAY_UPDATE").ok()
}

#[allow(clippy::disallowed_methods)]
pub fn check() -> Check {
    std::thread::sleep(CHECK_TAKES);
    if wanted().is_some_and(|value| value == "ready") {
        return Check::Newer(VERSION);
    }
    match HAS_FAILED.swap(true, Ordering::Relaxed) {
        true => Check::Newest,
        false => Check::Failed,
    }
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
