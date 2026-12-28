use std::time::{Duration, Instant};

// The smallest backlog in a window counts, so short bursts such as keyframes are ignored.
const WINDOW: Duration = Duration::from_millis(500);

// Fractions of the backlog limit.
const BEHIND: f64 = 0.3;
const CLEAR: f64 = 0.1;

const CUT: f64 = 0.8;
const CUT_HARD: f64 = 0.6;
const CUT_AGAIN: Duration = Duration::from_secs(1);

const RAISE: f64 = 1.06;
const RAISE_NEAR_LAST_CUT: f64 = 1.02;
const RAISE_AFTER: Duration = Duration::from_secs(3);
const RAISE_EVERY: Duration = Duration::from_secs(1);
const REMEMBER_CUT: Duration = Duration::from_secs(30);

const MIN_FRACTION: u32 = 8;
const MIN_KBPS: u32 = 500;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Backlog {
    pub(crate) delay: Duration,
    pub(crate) limit: Duration,
    pub(crate) dropped: u64,
}

pub(crate) struct Bitrate {
    max: u32,
    min: u32,
    current: u32,
    window_start: Instant,
    least: Option<f64>,
    dropped: Option<u64>,
    dropped_in_window: bool,
    last_cut: Option<(Instant, u32)>,
    clear_since: Option<Instant>,
    last_raise: Option<Instant>,
}

impl Bitrate {
    pub(crate) fn new(max_kbps: u32, now: Instant) -> Bitrate {
        let max = max_kbps.max(1);
        Bitrate {
            max,
            min: (max / MIN_FRACTION).max(MIN_KBPS).min(max),
            current: max,
            window_start: now,
            least: None,
            dropped: None,
            dropped_in_window: false,
            last_cut: None,
            clear_since: None,
            last_raise: None,
        }
    }

    pub(crate) fn reset_counters(&mut self, now: Instant) {
        self.window_start = now;
        self.least = None;
        self.dropped = None;
        self.dropped_in_window = false;
    }

    pub(crate) fn update(&mut self, now: Instant, b: Backlog) -> Option<u32> {
        let ratio = b.delay.as_secs_f64() / b.limit.as_secs_f64().max(0.001);
        self.least = Some(self.least.map_or(ratio, |l| l.min(ratio)));
        self.dropped_in_window |= self.dropped.is_some_and(|d| b.dropped > d);
        self.dropped = Some(b.dropped);
        if now - self.window_start < WINDOW {
            return None;
        }
        self.window_start = now;
        let backlog = self.least.take().unwrap_or_default();
        let dropped = std::mem::take(&mut self.dropped_in_window);
        let since_cut = self.last_cut.map(|(at, _)| now - at);
        let may_cut = |wait| since_cut.is_none_or(|d| d >= wait);
        if backlog >= CLEAR || dropped {
            self.clear_since = None;
        }
        if dropped || backlog >= 1.0 {
            may_cut(WINDOW).then(|| self.cut(now, CUT_HARD))?
        } else if backlog >= BEHIND {
            may_cut(CUT_AGAIN).then(|| self.cut(now, CUT))?
        } else if backlog >= CLEAR {
            None
        } else {
            self.raise(now)
        }
    }

    fn cut(&mut self, now: Instant, factor: f64) -> Option<u32> {
        let kbps = ((self.current as f64 * factor) as u32).max(self.min);
        if kbps >= self.current {
            return None;
        }
        self.last_cut = Some((now, self.current));
        self.current = kbps;
        Some(kbps)
    }

    fn raise(&mut self, now: Instant) -> Option<u32> {
        let since = *self.clear_since.get_or_insert(now);
        let too_soon = self.last_raise.is_some_and(|t| now - t < RAISE_EVERY);
        if self.current >= self.max || now - since < RAISE_AFTER || too_soon {
            return None;
        }
        let near_last_cut = self.last_cut.is_some_and(|(at, kbps)| {
            let ratio = self.current as f64 / kbps as f64;
            now - at < REMEMBER_CUT && (0.9..=1.1).contains(&ratio)
        });
        let factor = if near_last_cut {
            RAISE_NEAR_LAST_CUT
        } else {
            RAISE
        };
        let kbps = ((self.current as f64 * factor) as u32).max(self.current + 50);
        self.last_raise = Some(now);
        self.current = kbps.min(self.max);
        Some(self.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Network {
        bitrate: Bitrate,
        now: Instant,
    }

    impl Network {
        fn new(kbps: u32) -> Network {
            let now = Instant::now();
            Network {
                bitrate: Bitrate::new(kbps, now),
                now,
            }
        }

        fn run(&mut self, ms: u64, backlog: impl Fn(u64) -> (u64, u64)) -> Vec<u32> {
            (0..ms / 10)
                .filter_map(|i| {
                    self.now += Duration::from_millis(10);
                    let (delay, dropped) = backlog(i * 10);
                    let backlog = Backlog {
                        delay: Duration::from_millis(delay),
                        limit: Duration::from_millis(300),
                        dropped,
                    };
                    self.bitrate.update(self.now, backlog)
                })
                .collect()
        }
    }

    #[test]
    fn ignores_keyframe_bursts() {
        let mut n = Network::new(12_000);
        let burst = |ms: u64| (if ms % 500 < 30 { 200 } else { 0 }, 0);
        assert_eq!(n.run(10_000, burst), []);
    }

    #[test]
    fn cuts_on_a_standing_backlog() {
        let mut n = Network::new(10_000);
        assert_eq!(n.run(1_200, |_| (120, 0)), [8_000]);
        assert_eq!(n.run(1_000, |_| (120, 0)), [6_400]);
    }

    #[test]
    fn cuts_hard_on_drops_and_late_frames() {
        let mut n = Network::new(10_000);
        assert_eq!(n.run(500, |ms| (0, (ms >= 200) as u64)), [6_000]);
        assert_eq!(n.run(1_000, |_| (400, 1)), [3_600, 2_160]);
    }

    #[test]
    fn keeps_the_minimum() {
        let mut n = Network::new(8_000);
        assert_eq!(n.run(20_000, |_| (1_000, 0)).last(), Some(&1_000));
    }

    #[test]
    fn recovers_slowly_near_the_last_cut() {
        let mut n = Network::new(10_000);
        assert_eq!(n.run(500, |_| (200, 0)), [8_000]);
        assert_eq!(n.run(2_900, |_| (0, 0)), []);
        let rates = n.run(60_000, |_| (0, 0));
        assert_eq!(rates[..4], [8_480, 8_988, 9_527, 9_717]);
        assert_eq!(rates.last(), Some(&10_000));
    }

    #[test]
    fn holds_with_a_mild_backlog() {
        let mut n = Network::new(10_000);
        assert_eq!(n.run(500, |_| (200, 0)), [8_000]);
        assert_eq!(n.run(10_000, |_| (50, 0)), []);
    }

    #[test]
    fn a_new_connection_restarts_the_drop_counter() {
        let mut n = Network::new(10_000);
        n.run(500, |_| (0, 7));
        n.bitrate.reset_counters(n.now);
        assert_eq!(n.run(1_000, |_| (0, 9)), []);
    }
}
