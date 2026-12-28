use std::time::{Duration, Instant};

// Receivers expect a continuous stream.
const REPEAT_AFTER: Duration = Duration::from_millis(200);
const MIN_STEP: Duration = Duration::from_millis(1);

pub(crate) struct RateLimit {
    min_gap: Duration,
    last: Option<Duration>,
}

impl RateLimit {
    pub(crate) fn new(fps: u32) -> RateLimit {
        RateLimit {
            min_gap: Duration::from_secs(1) * 4 / (fps * 5),
            last: None,
        }
    }

    pub(crate) fn accept(&mut self, time: Duration) -> bool {
        let accepted = self.last.is_none_or(|last| time >= last + self.min_gap);
        if accepted {
            self.last = Some(time);
        }
        accepted
    }
}

struct Current<P> {
    picture: P,
    time: Duration,
    at: Instant,
}

pub(crate) struct Due<'a, P> {
    pub(crate) picture: &'a P,
    pub(crate) time: Duration,
    pub(crate) keyframe: bool,
}

pub(crate) struct Schedule<P> {
    current: Option<Current<P>>,
    keyframe: bool,
}

impl<P> Schedule<P> {
    pub(crate) fn new() -> Schedule<P> {
        Schedule {
            current: None,
            keyframe: true,
        }
    }

    pub(crate) fn request_keyframe(&mut self) {
        self.keyframe = true;
    }

    pub(crate) fn keyframe_encoded(&mut self) {
        self.keyframe = false;
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.current.as_ref().map(|c| c.at + REPEAT_AFTER)
    }

    pub(crate) fn next(&mut self, new: Option<(P, Duration)>, now: Instant) -> Option<Due<'_, P>> {
        match (new, &mut self.current) {
            (Some((picture, time)), current) => {
                let earliest = current.as_ref().map(|c| c.time + MIN_STEP);
                *current = Some(Current {
                    picture,
                    time: earliest.map_or(time, |t| time.max(t)),
                    at: now,
                });
            }
            (None, Some(c)) if self.keyframe || now - c.at >= REPEAT_AFTER => {
                c.time += (now - c.at).max(MIN_STEP);
                c.at = now;
            }
            _ => return None,
        }
        self.current.as_ref().map(|c| Due {
            picture: &c.picture,
            time: c.time,
            keyframe: self.keyframe,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn repeats_the_last_picture() {
        let start = Instant::now();
        let mut s = Schedule::new();
        let mut next = |new, at| {
            let due = s.next(new, start + ms(at))?;
            let due = (*due.picture, due.time, due.keyframe);
            s.keyframe_encoded();
            Some(due)
        };
        assert_eq!(next(None, 0), None);
        assert_eq!(next(Some(('a', ms(1000))), 5), Some(('a', ms(1000), true)));
        assert_eq!(next(None, 204), None);
        assert_eq!(next(None, 205), Some(('a', ms(1200), false)));
        assert_eq!(next(None, 300), None);
        assert_eq!(
            next(Some(('b', ms(1100))), 310),
            Some(('b', ms(1201), false))
        );
    }

    #[test]
    fn repeats_at_once_for_a_keyframe() {
        let start = Instant::now();
        let mut s = Schedule::new();
        s.next(Some(('a', ms(0))), start);
        s.keyframe_encoded();
        s.request_keyframe();
        let due = s.next(None, start + ms(10)).unwrap();
        assert_eq!((due.time, due.keyframe), (ms(10), true));
        let due = s.next(None, start + ms(10)).unwrap();
        assert_eq!((due.time, due.keyframe), (ms(11), true));
    }

    #[test]
    fn limits_the_rate_with_tolerance() {
        let mut limit = RateLimit::new(30);
        let accepted = [0, 10, 26, 27, 53, 54].map(|t| limit.accept(ms(t)));
        assert_eq!(accepted, [true, false, false, true, false, true]);
    }
}
