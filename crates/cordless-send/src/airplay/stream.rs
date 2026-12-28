use std::time::{Duration, Instant};

use super::audio::{
    alac_frame, sync_ntp, sync_ptp, Packetizer, Redundancy, FRAME_SAMPLES, SAMPLE_RATE,
};
use super::quirks::Latency;
use super::time::{Timeline, Timestamp};
use super::video::{parameter_packet, AccessUnit, Parameters};
use super::{audio, video};

// Media further off the schedule restarts it.
const MAX_LATE: Duration = Duration::from_millis(100);
const MAX_EARLY: Duration = Duration::from_secs(1);
// A restart is audible, so video cannot cause one this long after the last sound.
const SOUND_KEEPS_SCHEDULE: Duration = Duration::from_millis(500);

const SYNC_EVERY: Duration = Duration::from_secs(1);
const MIN_AUDIO_LEAD: Duration = Duration::from_millis(5);
// Larger gaps in capture time are also left in RTP time, so that the receiver's mapping
// between the two stays valid.
const SCHEDULE_TOLERANCE: Duration = Duration::from_millis(1);

#[derive(Default)]
pub(crate) struct Schedule {
    start: Option<(Instant, Duration)>,
    last_sound: Option<Instant>,
}

impl Schedule {
    pub(crate) fn sound(&mut self, time: Duration, now: Instant) -> Instant {
        self.last_sound = Some(now);
        self.follow_or_restart(time, now)
    }

    pub(crate) fn video(&mut self, time: Duration, now: Instant) -> Instant {
        let has_sound = self
            .last_sound
            .is_some_and(|at| now.saturating_duration_since(at) < SOUND_KEEPS_SCHEDULE);
        match self.planned(time).filter(|_| has_sound) {
            Some(at) => {
                let earliest = now.checked_sub(MAX_LATE).unwrap_or(now);
                at.clamp(earliest, now + MAX_EARLY)
            }
            None => self.follow_or_restart(time, now),
        }
    }

    fn planned(&self, time: Duration) -> Option<Instant> {
        let (at, start) = self.start?;
        Some(match time.checked_sub(start) {
            Some(after) => at + after,
            None => at.checked_sub(start - time).unwrap_or(at),
        })
    }

    fn follow_or_restart(&mut self, time: Duration, now: Instant) -> Instant {
        let planned = self.planned(time).filter(|&at| {
            let late = now.saturating_duration_since(at);
            let early = at.saturating_duration_since(now);
            late <= MAX_LATE && early <= MAX_EARLY
        });
        planned.unwrap_or_else(|| {
            self.start = Some((now, time));
            now
        })
    }
}

pub(crate) struct VideoStream {
    cipher: video::Cipher,
    latency: Duration,
    parameters: Option<Parameters>,
    needs_keyframe: bool,
    last: Option<Timestamp>,
}

impl VideoStream {
    pub(crate) fn new(cipher: video::Cipher, latency: Latency) -> VideoStream {
        VideoStream {
            cipher,
            latency: Duration::from_millis(latency.video_ms.into()),
            parameters: None,
            needs_keyframe: true,
            last: None,
        }
    }

    pub(crate) fn skip_to_keyframe(&mut self) {
        self.needs_keyframe = true;
    }

    pub(crate) fn packets(
        &mut self,
        unit: AccessUnit,
        captured: Instant,
        timeline: &Timeline,
    ) -> Option<Vec<Vec<u8>>> {
        let new_parameters = unit
            .parameters
            .filter(|p| unit.keyframe && self.parameters.as_ref() != Some(p));
        let has_parameters = self.parameters.is_some() || new_parameters.is_some();
        if !has_parameters || self.needs_keyframe && !unit.keyframe {
            return None;
        }
        self.needs_keyframe = false;
        let mut time = timeline.at(captured) + self.latency;
        if let Some(last) = self.last.filter(|&last| time <= last) {
            time = Timestamp(last.0 + 1);
        }
        self.last = Some(time);
        let mut out = Vec::new();
        if let Some(p) = new_parameters {
            out.push(parameter_packet(&p, time));
            self.parameters = Some(p);
        }
        let frame = self
            .cipher
            .frame_packet(unit.payload, unit.keyframe, time, timeline.id());
        out.push(frame);
        Some(out)
    }
}

struct Playing {
    offset: u32,
    pts: u64,
    captured: Instant,
}

pub(crate) struct AudioStream {
    packetizer: Packetizer,
    latency: Duration,
    latency_samples: u32,
    playing: Option<Playing>,
    first_sync: bool,
    last_sync: Option<Instant>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AudioPackets {
    pub(crate) sync: Option<Vec<u8>>,
    pub(crate) data: Vec<Vec<u8>>,
}

pub(crate) fn samples_to_duration(samples: u64) -> Duration {
    let nanos = samples as u128 * 1_000_000_000 / SAMPLE_RATE as u128;
    Duration::from_nanos(nanos as u64)
}

impl AudioStream {
    pub(crate) fn new(
        cipher: audio::Cipher,
        redundancy: Redundancy,
        latency: Latency,
    ) -> AudioStream {
        AudioStream {
            packetizer: Packetizer::new(cipher, redundancy),
            latency: Duration::from_millis(latency.audio_ms.into()),
            latency_samples: latency.audio_samples(),
            playing: None,
            first_sync: true,
            last_sync: None,
        }
    }

    fn restart_sync(&mut self) {
        self.first_sync = true;
        self.last_sync = None;
    }

    pub(crate) fn packets(
        &mut self,
        pts: u64,
        pcm: &[u8],
        captured: Instant,
        now: Instant,
        timeline: &Timeline,
    ) -> Option<AudioPackets> {
        let frame = FRAME_SAMPLES as u32;
        let offset = match &self.playing {
            None if captured + self.latency <= now + MIN_AUDIO_LEAD => return None,
            None => frame.wrapping_sub(pts as u32),
            Some(p) if pts < p.pts => {
                let next = (p.pts as u32).wrapping_add(p.offset).wrapping_add(frame);
                self.restart_sync();
                next.wrapping_sub(pts as u32)
            }
            Some(p) => {
                let expected = p.captured + samples_to_duration(pts - p.pts);
                let late = captured.saturating_duration_since(expected);
                let offset = p.offset;
                if late > SCHEDULE_TOLERANCE {
                    let gap = late.as_secs_f64() * SAMPLE_RATE as f64;
                    offset.wrapping_add(gap.round() as u32)
                } else {
                    if captured + SCHEDULE_TOLERANCE < expected {
                        self.restart_sync();
                    }
                    offset
                }
            }
        };
        self.playing = Some(Playing {
            offset,
            pts,
            captured,
        });
        let time = (pts as u32).wrapping_add(offset);
        let sync_due = self.last_sync.is_none_or(|t| now - t >= SYNC_EVERY);
        Some(AudioPackets {
            sync: sync_due.then(|| self.sync(time, captured, now, timeline)),
            data: self.packetizer.packets(time, &alac_frame(pcm)),
        })
    }

    fn sync(&mut self, next: u32, captured: Instant, now: Instant, timeline: &Timeline) -> Vec<u8> {
        self.last_sync = Some(now);
        let first = std::mem::take(&mut self.first_sync);
        let playing = next.wrapping_sub(self.latency_samples);
        let time = timeline.at(captured);
        if timeline.is_ptp() {
            sync_ptp(first, playing, time, timeline.id())
        } else {
            sync_ntp(first, playing, time.since_1900(), next)
        }
    }

    pub(crate) fn retransmit(&self, request: &[u8]) -> Vec<Vec<u8>> {
        self.packetizer.retransmit(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airplay::audio::FRAME_BYTES;
    use crate::testing::h264::{frame, keyframe};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn schedule_restarts_when_frames_are_far_off() {
        let start = Instant::now();
        let mut s = Schedule::default();
        let mut captured = |time, now| s.video(ms(time), start + ms(now)) - start;
        assert_eq!(captured(5000, 0), ms(0));
        assert_eq!(captured(5033, 80), ms(33));
        assert_eq!(captured(5066, 20), ms(66));
        assert_eq!(captured(5100, 201), ms(201));
        assert_eq!(captured(5133, 201), ms(234));
        assert_eq!(captured(7000, 300), ms(300));
    }

    #[test]
    fn late_video_does_not_move_sound() {
        let start = Instant::now();
        let mut s = Schedule::default();
        assert_eq!(s.video(ms(0), start), start);
        for now in (0..3000).step_by(10) {
            let at = start + ms(now);
            assert_eq!(s.sound(ms(now), at), at);
            let behind = now / 2;
            let shown = s.video(ms(now - behind), at);
            assert_eq!(shown, at - ms(behind.min(100)));
        }
    }

    #[test]
    fn video_restarts_the_schedule_after_sound_stops() {
        let start = Instant::now();
        let mut s = Schedule::default();
        s.sound(ms(0), start);
        assert_eq!(s.video(ms(100), start + ms(499)), start + ms(399));
        assert_eq!(s.video(ms(100), start + ms(500)), start + ms(500));
        assert_eq!(s.sound(ms(200), start + ms(600)), start + ms(600));
    }

    #[test]
    fn video_starts_at_a_keyframe_with_parameters() {
        let start = Instant::now();
        let line = Timeline::ptp(start, ms(9000).into(), 7);
        let mut v = VideoStream::new(video::Cipher::chacha(&[1; 32]), Latency::DEFAULT);
        let mut kinds = |unit: Vec<u8>, at| {
            let unit = AccessUnit::parse(&unit).unwrap();
            let packets = v.packets(unit, start + ms(at), &line)?;
            let time = |p: &Vec<u8>| u64::from_le_bytes(p[8..16].try_into().unwrap());
            let times: Vec<u64> = packets.iter().map(time).collect();
            assert!(times.windows(2).all(|w| w[0] == w[1]));
            Some((packets.iter().map(|p| p[4]).collect::<Vec<u8>>(), times[0]))
        };
        assert_eq!(kinds(frame(1), 0), None);
        let at = |t: u64| (line.at(start + ms(t)) + ms(170)).0;
        assert_eq!(kinds(keyframe(), 0), Some((vec![1, 0], at(0))));
        assert_eq!(kinds(frame(2), 33), Some((vec![0], at(33))));
        assert_eq!(kinds(frame(3), 33), Some((vec![0], at(33) + 1)));
        assert_eq!(kinds(keyframe(), 66), Some((vec![0], at(66))));
        v.skip_to_keyframe();
        let mut sent = |unit: Vec<u8>| {
            let unit = AccessUnit::parse(&unit).unwrap();
            v.packets(unit, start + ms(99), &line).is_some()
        };
        assert_eq!(
            [frame(4), keyframe(), frame(5)].map(&mut sent),
            [false, true, true]
        );
    }

    type Sync = (u8, u32, u64);

    struct Audio {
        stream: AudioStream,
        start: Instant,
        line: Timeline,
    }

    impl Audio {
        fn new() -> Audio {
            let start = Instant::now();
            Audio {
                stream: AudioStream::new(
                    audio::Cipher::None,
                    Redundancy::Rfc2198,
                    Latency::DEFAULT,
                ),
                start,
                line: Timeline::ptp(start, ms(9000).into(), 7),
            }
        }

        fn push(&mut self, frame: u64, captured: u64, now: u64) -> Option<(u32, Option<Sync>)> {
            let (at, now) = (self.start + ms(captured), self.start + ms(now));
            let pts = frame * FRAME_SAMPLES as u64;
            let p = self
                .stream
                .packets(pts, &[0; FRAME_BYTES], at, now, &self.line)?;
            let u32_at = |d: &[u8], i: usize| u32::from_be_bytes(d[i..i + 4].try_into().unwrap());
            let sync = p.sync.map(|s| {
                let nanos = u64::from_be_bytes(s[8..16].try_into().unwrap());
                (s[0], u32_at(&s, 4), (nanos + 500_000) / 1_000_000)
            });
            Some((u32_at(&p.data[0], 4), sync))
        }
    }

    const LEAD: u32 = 7497;

    #[test]
    fn audio_starts_when_it_can_arrive_in_time() {
        let mut a = Audio::new();
        assert_eq!(a.push(0, 0, 165), None);
        let first = Some((352, Some((0x90, 352u32.wrapping_sub(LEAD), 9000))));
        assert_eq!(a.push(1, 0, 164), first);
        assert_eq!(a.push(2, 8, 172), Some((704, None)));
    }

    #[test]
    fn audio_syncs_every_second() {
        let mut a = Audio::new();
        let syncs = (0..250)
            .filter_map(|i| {
                let at = samples_to_duration(i * FRAME_SAMPLES as u64).as_millis() as u64;
                a.push(i, at, at)?.1
            })
            .collect::<Vec<_>>();
        assert_eq!(syncs.iter().map(|s| s.0).collect::<Vec<_>>(), [0x90, 0x80]);
        let samples = syncs[1].1.wrapping_sub(syncs[0].1) as f64 / SAMPLE_RATE as f64;
        let time = (syncs[1].2 - syncs[0].2) as f64 / 1000.0;
        assert!((samples - time).abs() < 0.002, "{samples} {time}");
    }

    #[test]
    fn a_stall_leaves_a_gap_in_rtp_time() {
        let mut a = Audio::new();
        a.push(0, 0, 0);
        let (time, sync) = a.push(1, 408, 408).unwrap();
        let gap = (time - 704) as f64 * 1000.0 / SAMPLE_RATE as f64;
        assert!((gap - 400.0).abs() < 0.1, "{gap}");
        assert_eq!(sync, None);
    }

    #[test]
    fn a_jump_back_restarts_the_mapping() {
        let mut a = Audio::new();
        a.push(100, 0, 0);
        let (time, sync) = a.push(3, 8, 8).unwrap();
        assert_eq!((time, sync.unwrap().0), (704, 0x90));
    }
}
