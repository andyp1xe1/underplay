use std::time::{Duration, Instant};

use crate::wire::rtsp::Headers;

// 1900-01-01 to 1970-01-01.
const NTP_EPOCH_SECONDS: u64 = 2_208_988_800;

const TIMING_LEN: usize = 32;
const TIMING_REQUEST: u8 = 0xd2;
const TIMING_REPLY: u8 = 0xd3;

// 32.32 fixed-point seconds.
const FRACTION_BITS: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Timestamp(pub(crate) u64);

impl From<Duration> for Timestamp {
    fn from(d: Duration) -> Timestamp {
        let fraction = ((d.subsec_nanos() as u64) << FRACTION_BITS) / 1_000_000_000;
        Timestamp(d.as_secs() << FRACTION_BITS | fraction)
    }
}

impl std::ops::Add<Duration> for Timestamp {
    type Output = Timestamp;

    fn add(self, d: Duration) -> Timestamp {
        Timestamp(self.0.wrapping_add(Timestamp::from(d).0))
    }
}

impl Timestamp {
    pub(crate) fn as_nanos(self) -> u64 {
        let fraction = self.0 & u32::MAX as u64;
        (self.0 >> FRACTION_BITS) * 1_000_000_000 + ((fraction * 1_000_000_000) >> FRACTION_BITS)
    }

    pub(crate) fn since_1900(self) -> Timestamp {
        self + Duration::from_secs(NTP_EPOCH_SECONDS)
    }

    pub(crate) fn from_headers(headers: &Headers) -> Option<Timestamp> {
        let ms = |name: &str| headers.get(name)?.trim().parse::<u64>().ok();
        let received = ms("X-Apple-RequestReceivedTimestamp")?;
        let sent = received.checked_add(ms("X-Apple-ProcessingTime")?)?;
        Some(Duration::from_millis(sent).into())
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeline {
    local: Instant,
    remote: Timestamp,
    id: u64,
    ptp: bool,
}

impl Timeline {
    pub(crate) fn ptp(local: Instant, remote: Timestamp, id: u64) -> Timeline {
        Timeline {
            local,
            remote,
            id,
            ptp: true,
        }
    }

    pub(crate) fn ntp(origin: Instant) -> Timeline {
        Timeline {
            ptp: false,
            ..Timeline::ptp(origin, Timestamp(0), 0)
        }
    }

    pub(crate) fn at(&self, t: Instant) -> Timestamp {
        match t.checked_duration_since(self.local) {
            Some(after) => self.remote + after,
            None => {
                let before = Timestamp::from(self.local - t);
                Timestamp(self.remote.0.saturating_sub(before.0))
            }
        }
    }

    pub(crate) fn is_ptp(&self) -> bool {
        self.ptp
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn set_id(&mut self, id: u64) {
        self.id = id;
    }

    pub(crate) fn advance_to(&mut self, local: Instant, remote: Timestamp) {
        (self.remote, self.local) = (remote.max(self.at(local)), local);
    }
}

pub(crate) fn timing_reply(
    request: &[u8],
    received: Timestamp,
    sent: Timestamp,
) -> Option<[u8; TIMING_LEN]> {
    let mut out = *request.first_chunk::<TIMING_LEN>()?;
    if out[..2] != [0x80, TIMING_REQUEST] {
        return None;
    }
    out[1] = TIMING_REPLY;
    out.copy_within(24..32, 8);
    out[16..24].copy_from_slice(&received.since_1900().0.to_be_bytes());
    out[24..32].copy_from_slice(&sent.since_1900().0.to_be_bytes());
    Some(out)
}

pub(crate) fn timing_request(sequence: u16, sent: Timestamp) -> [u8; TIMING_LEN] {
    let mut out = [0; TIMING_LEN];
    out[..2].copy_from_slice(&[0x80, TIMING_REQUEST]);
    out[2..4].copy_from_slice(&sequence.to_be_bytes());
    out[24..32].copy_from_slice(&sent.since_1900().0.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn fixed_point() {
        let t = Timestamp::from(ms(1_201_707_448));
        assert_eq!(t.0, 0x0012_562b_72b0_20c4);
        assert_eq!(t.as_nanos(), 1_201_707_447_999_999);
        assert_eq!(Timestamp::from(ms(1500)).0, 0x1_8000_0000);
    }

    #[test]
    fn response_headers() {
        let mut h = Headers::default();
        h.set("X-Apple-RequestReceivedTimestamp", "1201707321");
        assert_eq!(Timestamp::from_headers(&h), None);
        h.set("X-Apple-ProcessingTime", "127");
        let expected = Timestamp::from(ms(1_201_707_448));
        assert_eq!(Timestamp::from_headers(&h), Some(expected));
        h.set("X-Apple-ProcessingTime", "x");
        assert_eq!(Timestamp::from_headers(&h), None);
    }

    #[test]
    fn timeline_never_moves_back() {
        let start = Instant::now();
        let mut line = Timeline::ptp(start, ms(1_201_707_448).into(), 7);
        let at = |l: &Timeline, t| (l.at(t).as_nanos() + 500_000) / 1_000_000;
        let t = start + ms(1500);
        assert_eq!(at(&line, t), 1_201_708_948);
        line.advance_to(t, ms(1_201_708_000).into());
        assert_eq!(at(&line, t), 1_201_708_948);
        line.advance_to(t, ms(1_201_709_000).into());
        assert_eq!(at(&line, t), 1_201_709_000);
        assert_eq!(at(&line, start), 1_201_707_500);
        assert_eq!(line.id(), 7);
        assert_eq!(Timeline::ntp(t).at(start), Timestamp(0));
    }

    #[test]
    fn timing_packets() {
        let mut request = timing_request(7, Timestamp(0));
        assert_eq!(request[..4], [0x80, 0xd2, 0, 7]);
        assert_eq!(request[24..], (NTP_EPOCH_SECONDS << 32).to_be_bytes());
        request[24..].copy_from_slice(&[9; 8]);
        let reply = timing_reply(&request, Timestamp(1), Timestamp(2)).unwrap();
        assert_eq!(reply[..8], [0x80, 0xd3, 0, 7, 0, 0, 0, 0]);
        assert_eq!(reply[8..16], [9; 8]);
        assert_eq!(reply[16..24], (NTP_EPOCH_SECONDS << 32 | 1).to_be_bytes());
        assert_eq!(reply[24..], (NTP_EPOCH_SECONDS << 32 | 2).to_be_bytes());
        assert!(timing_reply(&reply, Timestamp(1), Timestamp(2)).is_none());
        assert!(timing_reply(&request[..31], Timestamp(1), Timestamp(2)).is_none());
    }
}
