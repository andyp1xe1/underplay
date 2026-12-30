use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::audio::{FRAME_BYTES, FRAME_SAMPLES, SAMPLE_RATE};
use super::bitrate::{Backlog, Bitrate};
use super::quirks::Latency;
use super::stream::{samples_to_duration, AudioStream, Schedule, VideoStream};
use super::time::Timeline;
use super::video::{heartbeat, AccessUnit};

const MAX_QUEUED: usize = 32;
const MAX_QUEUED_BYTES: usize = 8 << 20;

const HEARTBEAT_EVERY: Duration = Duration::from_secs(1);
const MEASURE_EVERY: Duration = Duration::from_millis(100);
const MIN_BACKLOG_LIMIT: Duration = Duration::from_millis(100);

const BURST: u32 = 12;
const BURST_EVERY: Duration = Duration::from_millis(5);

const MAX_SOUND_GAP: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Notice {
    Live,
    NeedsKeyframe,
    Bitrate(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Datagram {
    Sync(Vec<u8>),
    Audio(Vec<u8>),
}

#[derive(Default)]
struct Blocks {
    pending: Vec<u8>,
    start: Option<Instant>,
    pts: u64,
}

impl Blocks {
    fn push(&mut self, pcm: &[[i16; 2]], time: Instant) -> Vec<(u64, Instant, Vec<u8>)> {
        let mut start = *self.start.get_or_insert(time);
        let pending = (self.pending.len() / 4) as u64;
        let expected = start + samples_to_duration(self.pts + pending);
        let late = time.saturating_duration_since(expected);
        let early = expected.saturating_duration_since(time);
        if late.max(early) > MAX_SOUND_GAP {
            self.pending.clear();
            start = start.min(time);
            self.start = Some(start);
            self.pts = ((time - start).as_secs_f64() * SAMPLE_RATE as f64).round() as u64;
        }
        self.pending
            .extend(pcm.iter().flatten().flat_map(|s| s.to_le_bytes()));
        let whole = self.pending.len() / FRAME_BYTES * FRAME_BYTES;
        let rest = self.pending.split_off(whole);
        let blocks = std::mem::replace(&mut self.pending, rest);
        let blocks = blocks.chunks_exact(FRAME_BYTES).map(<[u8]>::to_vec);
        blocks
            .map(|block| {
                let pts = self.pts;
                self.pts += FRAME_SAMPLES as u64;
                (pts, start + samples_to_duration(pts), block)
            })
            .collect()
    }
}

pub(crate) struct Sending<'a> {
    video: VideoStream,
    audio: Option<AudioStream>,
    blocks: Blocks,
    schedule: Schedule,
    packets: VecDeque<(Vec<u8>, Instant)>,
    packet_bytes: usize,
    writing: Option<Instant>,
    dropped: u64,
    live: bool,
    next_heartbeat: Option<Instant>,
    datagrams: VecDeque<Datagram>,
    burst: Option<(Instant, u32)>,
    bitrate: &'a mut Bitrate,
    backlog_limit: Duration,
    next_measure: Instant,
    notices: VecDeque<Notice>,
}

impl<'a> Sending<'a> {
    pub(crate) fn new(
        video: VideoStream,
        audio: Option<AudioStream>,
        latency: Latency,
        bitrate: &'a mut Bitrate,
        now: Instant,
    ) -> Sending<'a> {
        bitrate.reset_counters(now);
        Sending {
            video,
            audio,
            blocks: Blocks::default(),
            schedule: Schedule::default(),
            packets: VecDeque::new(),
            packet_bytes: 0,
            writing: None,
            dropped: 0,
            live: false,
            next_heartbeat: None,
            datagrams: VecDeque::new(),
            burst: None,
            bitrate,
            backlog_limit: latency.duration().max(MIN_BACKLOG_LIMIT),
            next_measure: now + MEASURE_EVERY,
            notices: VecDeque::new(),
        }
    }

    pub(crate) fn video(
        &mut self,
        unit: AccessUnit,
        time: Instant,
        timeline: &Timeline,
        now: Instant,
    ) {
        let captured = self.schedule.video(time, now);
        let bytes = self.packet_bytes + unit.payload.len();
        if self.packets.len() >= MAX_QUEUED || bytes > MAX_QUEUED_BYTES {
            self.dropped += 1;
            self.video.skip_to_keyframe();
            self.notices.push_back(Notice::NeedsKeyframe);
            return;
        }
        match self.video.packets(unit, captured, timeline) {
            None => self.notices.push_back(Notice::NeedsKeyframe),
            Some(packets) => {
                for packet in packets {
                    self.packet_bytes += packet.len();
                    self.packets.push_back((packet, now));
                }
            }
        }
    }

    pub(crate) fn sound(
        &mut self,
        pcm: &[[i16; 2]],
        time: Instant,
        timeline: &Timeline,
        now: Instant,
    ) {
        let Some(audio) = self.audio.as_mut().filter(|_| self.live) else {
            return;
        };
        for (pts, time, block) in self.blocks.push(pcm, time) {
            let captured = self.schedule.sound(time, now);
            if let Some(packets) = audio.packets(pts, &block, captured, now, timeline) {
                self.datagrams.extend(packets.sync.map(Datagram::Sync));
                self.datagrams
                    .extend(packets.data.into_iter().map(Datagram::Audio));
            }
        }
    }

    pub(crate) fn retransmit(&self, request: &[u8]) -> Vec<Vec<u8>> {
        let audio = self.audio.as_ref();
        audio.map_or_else(Vec::new, |a| a.retransmit(request))
    }

    pub(crate) fn next_packet(&mut self, now: Instant) -> Option<Vec<u8>> {
        if let Some((packet, queued)) = self.packets.pop_front() {
            self.packet_bytes -= packet.len();
            self.writing = Some(queued);
            return Some(packet);
        }
        let due = self.next_heartbeat.is_some_and(|at| now >= at);
        due.then(|| heartbeat().to_vec())
    }

    pub(crate) fn packet_written(&mut self, now: Instant) {
        self.writing = None;
        self.next_heartbeat = Some(now + HEARTBEAT_EVERY);
        if !std::mem::replace(&mut self.live, true) {
            self.notices.push_back(Notice::Live);
        }
    }

    pub(crate) fn packet_deadline(&self) -> Option<Instant> {
        self.next_heartbeat
    }

    pub(crate) fn next_datagram(&mut self, now: Instant) -> Option<Datagram> {
        if let Some(Datagram::Sync(_)) = self.datagrams.front() {
            return self.datagrams.pop_front();
        }
        if self
            .burst
            .is_some_and(|(start, _)| now >= start + BURST_EVERY)
        {
            self.burst = None;
        }
        let (start, sent) = self.burst.unwrap_or((now, 0));
        if sent >= BURST {
            return None;
        }
        let datagram = self.datagrams.pop_front()?;
        self.burst = Some((start, sent + 1));
        Some(datagram)
    }

    pub(crate) fn datagram_deadline(&self) -> Option<Instant> {
        let (start, _) = self.burst?;
        (!self.datagrams.is_empty()).then_some(start + BURST_EVERY)
    }

    pub(crate) fn measure(&mut self, now: Instant) {
        if now < self.next_measure {
            return;
        }
        self.next_measure = now + MEASURE_EVERY;
        let waiting = self.packets.front().map(|(_, queued)| *queued);
        let oldest = self.writing.or(waiting);
        let backlog = Backlog {
            delay: oldest.map_or(Duration::ZERO, |at| now - at),
            limit: self.backlog_limit,
            dropped: self.dropped,
        };
        let change = self.bitrate.update(now, backlog);
        self.notices.extend(change.map(Notice::Bitrate));
    }

    pub(crate) fn measure_deadline(&self) -> Instant {
        self.next_measure
    }

    pub(crate) fn next_notice(&mut self) -> Option<Notice> {
        self.notices.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airplay::audio::{self, Redundancy};
    use crate::airplay::video;
    use crate::testing::h264::{frame, keyframe};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    struct Test {
        start: Instant,
        line: Timeline,
    }

    impl Test {
        fn new() -> Test {
            let start = Instant::now();
            Test {
                start,
                line: Timeline::ptp(start, ms(9000).into(), 7),
            }
        }

        fn sending<'a>(&self, bitrate: &'a mut Bitrate) -> Sending<'a> {
            let latency = Latency::DEFAULT;
            let video = VideoStream::new(video::Cipher::chacha(&[1; 32]), latency);
            let audio = AudioStream::new(audio::Cipher::None, Redundancy::Repeat, latency);
            Sending::new(video, Some(audio), latency, bitrate, self.start)
        }

        fn video(&self, s: &mut Sending<'_>, data: &[u8], at: u64) {
            let unit = AccessUnit::parse(data).unwrap();
            s.video(unit, self.start + ms(at), &self.line, self.start + ms(at));
        }

        fn write_all(&self, s: &mut Sending<'_>, at: u64) -> Vec<u8> {
            let now = self.start + ms(at);
            let mut kinds = Vec::new();
            while let Some(packet) = s.next_packet(now) {
                kinds.push(packet[4]);
                s.packet_written(now);
            }
            kinds
        }
    }

    fn notices(s: &mut Sending<'_>) -> Vec<Notice> {
        std::iter::from_fn(|| s.next_notice()).collect()
    }

    fn bitrate() -> Bitrate {
        Bitrate::new(6000, Instant::now())
    }

    #[test]
    fn heartbeats_fill_pauses() {
        let (t, mut b) = (Test::new(), bitrate());
        let mut s = t.sending(&mut b);
        assert_eq!(
            (t.write_all(&mut s, 0), s.packet_deadline()),
            (vec![], None)
        );
        t.video(&mut s, &keyframe(), 0);
        assert_eq!(t.write_all(&mut s, 0), [1, 0]);
        assert_eq!(notices(&mut s), [Notice::Live]);
        assert_eq!(s.packet_deadline(), Some(t.start + ms(1000)));
        assert_eq!(t.write_all(&mut s, 999), []);
        assert_eq!(t.write_all(&mut s, 1000), [2]);
        t.video(&mut s, &frame(1), 1500);
        assert_eq!(t.write_all(&mut s, 1500), [0]);
        assert_eq!(s.packet_deadline(), Some(t.start + ms(2500)));
        assert!(notices(&mut s).is_empty());
    }

    #[test]
    fn a_full_queue_drops_frames_until_a_keyframe() {
        let (t, mut b) = (Test::new(), bitrate());
        let mut s = t.sending(&mut b);
        t.video(&mut s, &keyframe(), 0);
        (1..=31).for_each(|i| t.video(&mut s, &frame(1), i));
        assert_eq!(notices(&mut s), [Notice::NeedsKeyframe]);
        assert_eq!(t.write_all(&mut s, 40).len(), MAX_QUEUED);
        t.video(&mut s, &frame(1), 41);
        assert_eq!(t.write_all(&mut s, 41), []);
        t.video(&mut s, &keyframe(), 42);
        assert_eq!(t.write_all(&mut s, 42), [0]);
    }

    #[test]
    fn a_stalled_connection_lowers_the_bitrate() {
        let (t, mut b) = (Test::new(), bitrate());
        let mut s = t.sending(&mut b);
        t.video(&mut s, &keyframe(), 0);
        s.next_packet(t.start);
        let mut lowered = None;
        for at in (0..2000).step_by(50) {
            s.measure(t.start + ms(at));
            if let Some(Notice::Bitrate(kbps)) = s.next_notice() {
                lowered.get_or_insert((at, kbps));
            }
        }
        assert_eq!(lowered, Some((500, 4800)));
    }

    #[test]
    fn sound_waits_for_video_and_is_paced() {
        let (t, mut b) = (Test::new(), bitrate());
        let mut s = t.sending(&mut b);
        let block = [[5; 2]; FRAME_SAMPLES];
        s.sound(&block, t.start, &t.line, t.start);
        assert_eq!(s.next_datagram(t.start), None);
        t.video(&mut s, &keyframe(), 0);
        t.write_all(&mut s, 0);
        s.sound(&block.repeat(10), t.start, &t.line, t.start);
        let mut sent = |at| {
            let now = t.start + ms(at);
            let datagrams: Vec<_> = std::iter::from_fn(|| s.next_datagram(now)).collect();
            (datagrams, s.datagram_deadline())
        };
        let (first, deadline) = sent(0);
        assert!(matches!(first[0], Datagram::Sync(_)));
        assert_eq!((first.len(), deadline), (1 + 12, Some(t.start + ms(5))));
        assert_eq!(sent(4).0.len(), 0);
        assert_eq!(sent(5).0.len(), 12);
        assert_eq!((sent(10).0.len(), sent(10).1), (1 + 2 + 3 * 8 - 24, None));
    }

    #[test]
    fn sound_is_cut_into_blocks() {
        let start = Instant::now();
        let mut b = Blocks::default();
        let mut pts = |samples: usize, at| {
            let blocks = b.push(&vec![[1; 2]; samples], start + ms(at));
            assert!(blocks.iter().all(|(_, _, d)| d.len() == FRAME_BYTES));
            let times = blocks.iter().map(|(pts, at, _)| (*pts, *at - start));
            times.collect::<Vec<_>>()
        };
        let block = |pts, from| (pts, ms(from) + samples_to_duration(pts));
        assert_eq!(pts(351, 1000), []);
        assert_eq!(pts(1, 1008), [block(0, 1000)]);
        assert_eq!(pts(800, 1010), [block(352, 1000), block(704, 1000)]);
        assert_eq!(pts(352, 3000), [block(88_200, 1000)]);
        assert_eq!(pts(352, 500), [block(0, 500)]);
    }
}
