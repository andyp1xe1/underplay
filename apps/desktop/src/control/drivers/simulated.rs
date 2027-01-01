// `UNDERPLAY_DRIVERS=missing` simulates missing drivers. The first attempt to install them fails.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::platform::Outcome;

const TAKES: Duration = Duration::from_secs(3);
const ATTEMPTS: u32 = 2;

static DONE: AtomicU32 = AtomicU32::new(0);

#[allow(clippy::disallowed_methods)]
pub fn are_needed() -> bool {
    std::env::var("UNDERPLAY_DRIVERS").is_ok_and(|value| value == "missing")
}

pub fn are_missing() -> bool {
    are_needed() && DONE.load(Ordering::Relaxed) < ATTEMPTS
}

#[allow(clippy::disallowed_methods)]
pub fn install() -> Outcome {
    std::thread::sleep(TAKES);
    match DONE.fetch_add(1, Ordering::Relaxed) + 1 {
        ATTEMPTS => Outcome::Installed,
        _ => Outcome::Failed,
    }
}
