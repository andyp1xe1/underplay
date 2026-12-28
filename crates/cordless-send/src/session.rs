//! A running session: takes the app's H.264 and sound, watches the
//! receiver and the network, and reconnects when the receiver is lost.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::connect::Options;
use crate::error::{Error, ErrorKind, Result};
use crate::sound::{Converter, SoundFormat, FRAME, RATE};
use crate::tvpipe::error::Result as InnerResult;
use crate::tvpipe::media::abr::Abr;
use crate::tvpipe::media::h264::{
    annexb_nals, annexb_to_avcc, nal_unit_type, parse_sps, AvcConfig,
};
use crate::tvpipe::types::{
    AudioCodec, AudioFamily, AudioInfo, EncodedFrame, Sink, SinkStatus, TrackKind, VideoCodec,
    VideoInfo, VIDEO_CLOCK_RATE,
};
use crate::tvpipe::util::{ratio::Ratio, timer};

/// Makes a new connection after the receiver was lost.
pub(crate) type Connector = Box<dyn FnMut() -> InnerResult<Box<dyn Sink>> + Send>;

/// Pictures and pieces of sound waiting for the worker.
const QUEUE: usize = 64;
/// How often the receiver and the network are looked at.
const TICK: Duration = Duration::from_millis(100);
/// How long a lost receiver is looked for, and how often.
const RECONNECT_FOR: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
const RECONNECT_EVERY: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 2000 });
/// An ignored request for a keyframe is repeated after this.
const ASK_AGAIN: Duration = Duration::from_secs(1);
/// Messages kept for an app that does not read them.
const MAX_MESSAGES: usize = 256;

/// What the receiver takes. Encode at this size or smaller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub max_fps: u32,
    /// The bitrate to start with. [`Request::Bitrate`] adjusts it.
    pub bitrate_kbps: u32,
    /// Send a keyframe at least this often.
    pub keyframe_every: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The receiver has the first picture.
    Live,
    /// The receiver was lost and is being looked for. Keep sending.
    Reconnecting,
    /// The session is over.
    Stopped(StopReason),
}

/// What a session wants from whoever encodes its video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Request {
    /// Make the next picture a keyframe. Pictures before it are dropped.
    Keyframe,
    /// Encode at this bitrate from now on: the network got worse or better.
    Bitrate { kbps: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopReason {
    /// The app stopped it.
    Requested,
    /// Someone ended it on the receiver, or something else took it over.
    EndedByReceiver,
    /// The receiver was lost and did not come back. Says why.
    Lost(String),
}

/// What happened to a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Queued,
    /// Skipped: waiting for a keyframe, or the network is behind.
    Dropped,
}

enum Item {
    Video(Picture),
    Sound(Vec<i16>, Duration),
}

struct Picture {
    /// NAL units with 4-byte lengths.
    data: Arc<[u8]>,
    pts: u64,
    keyframe: bool,
    /// SPS and PPS, when it carries both.
    config: Option<(Vec<u8>, Vec<u8>)>,
}

/// Messages for someone who may not be reading.
struct Mailbox<T> {
    messages: Mutex<VecDeque<T>>,
    arrived: Condvar,
}

impl<T> Default for Mailbox<T> {
    fn default() -> Mailbox<T> {
        Mailbox {
            messages: Mutex::default(),
            arrived: Condvar::new(),
        }
    }
}

impl<T> Mailbox<T> {
    fn put(&self, message: T) {
        let mut messages = lock(&self.messages);
        if messages.len() == MAX_MESSAGES {
            messages.pop_front();
        }
        messages.push_back(message);
        self.arrived.notify_all();
    }

    fn take(&self, wait: Duration) -> Option<T> {
        let messages = lock(&self.messages);
        self.arrived
            .wait_timeout_while(messages, wait, |m| m.is_empty())
            .unwrap_or_else(|e| e.into_inner())
            .0
            .pop_front()
    }
}

#[derive(Default)]
struct Shared {
    events: Mailbox<Event>,
    requests: Mailbox<Request>,
    stop: AtomicBool,
    ended: AtomicBool,
    gate: Mutex<Gate>,
}

/// Decides which pictures get through.
struct Gate {
    needs_keyframe: bool,
    asked: Option<Instant>,
    last_time: Option<Duration>,
}

impl Default for Gate {
    fn default() -> Gate {
        Gate {
            needs_keyframe: true,
            asked: None,
            last_time: None,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn need_keyframe(&self, gate: &mut Gate) {
        gate.needs_keyframe = true;
        if gate.asked.is_none_or(|t| t.elapsed() >= ASK_AGAIN) {
            gate.asked = Some(Instant::now());
            self.requests.put(Request::Keyframe);
        }
    }
}

/// A connected receiver. All methods can be called from any thread, and
/// sending never waits for the network. Dropping it ends the session.
pub struct Session {
    shared: Arc<Shared>,
    queue: SyncSender<Item>,
    worker: Mutex<Option<JoinHandle<()>>>,
    format: VideoFormat,
    sound: Option<SoundFormat>,
}

impl Session {
    pub(crate) fn start(
        sink: Box<dyn Sink>,
        connector: Connector,
        options: Options,
    ) -> Result<Session> {
        if let Some(s) = options.sound.filter(|s| !s.is_valid()) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("cannot use sound as {s:?}"),
            ));
        }
        timer::raise_resolution();
        let caps = sink.capabilities();
        let max = caps.max_bitrate_kbps.unwrap_or(u32::MAX);
        let format = VideoFormat {
            width: caps.max_width,
            height: caps.max_height,
            max_fps: (caps.max_fps.num / caps.max_fps.den.max(1)).max(1),
            bitrate_kbps: options.bitrate_kbps.clamp(500, max.max(500)),
            keyframe_every: Duration::from_millis(caps.max_key_interval_ms.unwrap_or(1000) as u64),
        };
        let shared = Arc::new(Shared::default());
        let (queue, inbox) = mpsc::sync_channel(QUEUE);
        let worker = Worker {
            shared: shared.clone(),
            sink,
            connector,
            started: false,
            abr: Abr::new(format.bitrate_kbps, Instant::now()),
            sound: options.sound.map(Converter::new),
            sound_format: options.sound,
            fps: format.max_fps,
        };
        let worker = std::thread::Builder::new()
            .name("cordless-send".into())
            .spawn(move || worker.run(inbox))
            .map_err(|e| Error::new(ErrorKind::Other, format!("cannot start a thread: {e}")))?;
        Ok(Session {
            shared,
            queue,
            worker: Mutex::new(Some(worker)),
            format,
            sound: options.sound,
        })
    }

    pub fn video_format(&self) -> VideoFormat {
        self.format
    }

    /// Sends one encoded picture: H.264 with start codes (Annex B), without
    /// B-frames, and with SPS and PPS in every keyframe. `time` counts from
    /// any start, on the same clock as [`Session::send_sound`], and always
    /// goes up. It has to keep pace with real time: use when the picture was
    /// made, not a count of pictures from a source with a clock of its own.
    ///
    /// Receivers need a steady stream: when the picture stands still, keep
    /// sending it, at least five times a second.
    pub fn send_h264(&self, picture: &[u8], time: Duration) -> Result<Sent> {
        self.check_open()?;
        let picture = Picture::parse(picture, time)?;
        let mut gate = lock(&self.shared.gate);
        if gate.last_time.is_some_and(|t| time <= t) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "a picture's time must be later than the one before (are there B-frames?)",
            ));
        }
        gate.last_time = Some(time);
        let keyframe = picture.keyframe && picture.config.is_some();
        if gate.needs_keyframe && !keyframe {
            self.shared.need_keyframe(&mut gate);
            return Ok(Sent::Dropped);
        }
        match self.queue.try_send(Item::Video(picture)) {
            Ok(()) => {
                if keyframe {
                    gate.needs_keyframe = false;
                    gate.asked = None;
                }
                Ok(Sent::Queued)
            }
            Err(TrySendError::Full(_)) => {
                self.shared.need_keyframe(&mut gate);
                Ok(Sent::Dropped)
            }
            Err(TrySendError::Disconnected(_)) => Err(ended()),
        }
    }

    /// Sends sound in the format given in [`Options::sound`]. `time` is
    /// when its first sample plays. Sound before the first picture is
    /// dropped.
    pub fn send_sound(&self, samples: &[i16], time: Duration) -> Result<()> {
        self.check_open()?;
        let Some(format) = self.sound else {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "this session has no sound",
            ));
        };
        if samples.len() % format.channels as usize != 0 {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "sound must hold whole samples",
            ));
        }
        // A full queue means that the session is stuck or reconnecting.
        let _ = self.queue.try_send(Item::Sound(samples.to_vec(), time));
        Ok(())
    }

    /// The next event, waiting up to `wait` for one.
    pub fn next_event(&self, wait: Duration) -> Option<Event> {
        self.shared.events.take(wait)
    }

    /// The next thing the encoder has to do, waiting up to `wait` for it.
    /// `cordless-encode` reads these; without it, the app does.
    pub fn next_request(&self, wait: Duration) -> Option<Request> {
        self.shared.requests.take(wait)
    }

    /// Ends the session, tells the receiver and waits until that is done.
    /// Also happens on drop.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(w) = lock(&self.worker).take() {
            let _ = w.join();
        }
    }

    fn check_open(&self) -> Result<()> {
        if self.shared.ended.load(Ordering::Acquire) {
            return Err(ended());
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn ended() -> Error {
    Error::new(ErrorKind::Ended, "the session has ended")
}

impl Picture {
    fn parse(data: &[u8], time: Duration) -> Result<Picture> {
        let bad = |why: &str| Err(Error::new(ErrorKind::InvalidInput, why));
        if !(data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])) {
            return bad("H.264 must start with a start code (Annex B)");
        }
        let (mut sps, mut pps, mut keyframe, mut has_picture) = (None, None, false, false);
        for nal in annexb_nals(data) {
            match nal_unit_type(nal) {
                Some(5) => (keyframe, has_picture) = (true, true),
                Some(1..=4) => has_picture = true,
                Some(7) if sps.is_none() => sps = Some(nal.to_vec()),
                Some(8) if pps.is_none() => pps = Some(nal.to_vec()),
                _ => {}
            }
        }
        if !has_picture {
            return bad("this H.264 data holds no picture");
        }
        Ok(Picture {
            data: annexb_to_avcc(data).into(),
            pts: (time.as_nanos() * VIDEO_CLOCK_RATE as u128 / 1_000_000_000) as u64,
            keyframe,
            config: sps.zip(pps),
        })
    }
}

struct Worker {
    shared: Arc<Shared>,
    sink: Box<dyn Sink>,
    connector: Connector,
    started: bool,
    abr: Abr,
    sound: Option<Converter>,
    sound_format: Option<SoundFormat>,
    fps: u32,
}

impl Worker {
    fn run(mut self, inbox: mpsc::Receiver<Item>) {
        let reason = loop {
            match self.serve(&inbox) {
                Ok(reason) => break reason,
                Err(e) => {
                    warn!("lost the receiver: {e}");
                    self.shared.events.put(Event::Reconnecting);
                    if let Err(reason) = self.reconnect(&inbox) {
                        break reason;
                    }
                }
            }
        };
        self.shared.ended.store(true, Ordering::Release);
        if let Err(e) = self.sink.stop() {
            debug!("ending the session: {e}");
        }
        self.shared.events.put(Event::Stopped(reason));
    }

    fn stopping(&self) -> bool {
        self.shared.stop.load(Ordering::Acquire)
    }

    /// Sends until the session ends (`Ok`) or the receiver is lost.
    fn serve(&mut self, inbox: &mpsc::Receiver<Item>) -> InnerResult<StopReason> {
        let mut next_look = Instant::now() + TICK;
        loop {
            if self.stopping() {
                return Ok(StopReason::Requested);
            }
            let status =
                match inbox.recv_timeout(next_look.saturating_duration_since(Instant::now())) {
                    Ok(Item::Video(p)) => self.video(p)?,
                    Ok(Item::Sound(pcm, time)) => self.sound(&pcm, time)?,
                    Err(RecvTimeoutError::Timeout) => SinkStatus::Accepted,
                    Err(RecvTimeoutError::Disconnected) => return Ok(StopReason::Requested),
                };
            if status == SinkStatus::Finished {
                return Ok(StopReason::EndedByReceiver);
            }
            if Instant::now() >= next_look {
                next_look = Instant::now() + TICK;
                if self.sink.check()? == SinkStatus::Finished {
                    return Ok(StopReason::EndedByReceiver);
                }
                self.look_at_network();
            }
        }
    }

    fn video(&mut self, p: Picture) -> InnerResult<SinkStatus> {
        if !self.started {
            let Some((sps, pps)) = p.config.filter(|_| p.keyframe) else {
                return Ok(SinkStatus::Dropped);
            };
            let size = parse_sps(&sps)?;
            let video = VideoInfo {
                codec: VideoCodec::H264,
                width: size.width,
                height: size.height,
                fps: Ratio::integer(self.fps),
                avcc: AvcConfig::from_parameter_sets(vec![sps], vec![pps])?.to_bytes()?,
            };
            let sound = self.sound.is_some().then(|| AudioInfo {
                codec: AudioCodec::PcmS16le,
                sample_rate: RATE,
                channels: 2,
                frame_samples: FRAME as u32,
                config: Vec::new(),
            });
            self.sink.start(&video, sound.as_ref())?;
        }
        let status = self.sink.push(&EncodedFrame {
            track: TrackKind::Video,
            pts: p.pts,
            keyframe: p.keyframe,
            data: p.data,
        })?;
        if !self.started && status == SinkStatus::Accepted {
            self.started = true;
            self.shared.events.put(Event::Live);
        }
        if self.started && self.sink.wants_keyframe() {
            self.shared.need_keyframe(&mut lock(&self.shared.gate));
        }
        Ok(status)
    }

    fn sound(&mut self, pcm: &[i16], time: Duration) -> InnerResult<SinkStatus> {
        let Some(converter) = self.sound.as_mut().filter(|_| self.started) else {
            return Ok(SinkStatus::Dropped);
        };
        for f in converter.push(pcm, time) {
            let status = self.sink.push(&EncodedFrame {
                track: TrackKind::Audio(AudioFamily::AirPlay),
                pts: f.pts,
                keyframe: true,
                data: f.data.into(),
            })?;
            if status == SinkStatus::Finished {
                return Ok(status);
            }
        }
        Ok(SinkStatus::Accepted)
    }

    fn look_at_network(&mut self) {
        if !self.started {
            return;
        }
        if let Some(change) = self.abr.update(Instant::now(), &[self.sink.backlog()]) {
            info!("bitrate {} kbit/s ({:?})", change.kbps, change.cause);
            self.shared
                .requests
                .put(Request::Bitrate { kbps: change.kbps });
        }
    }

    /// Looks for the lost receiver. What the app sends meanwhile is dropped.
    fn reconnect(&mut self, inbox: &mpsc::Receiver<Item>) -> std::result::Result<(), StopReason> {
        let _ = self.sink.stop();
        let give_up = Instant::now() + RECONNECT_FOR;
        loop {
            if self.stopping() {
                return Err(StopReason::Requested);
            }
            let error = match (self.connector)() {
                Ok(sink) => {
                    while inbox.try_recv().is_ok() {}
                    self.sink = sink;
                    self.started = false;
                    self.sound = self.sound_format.map(Converter::new);
                    let mut gate = lock(&self.shared.gate);
                    gate.asked = None;
                    self.shared.need_keyframe(&mut gate);
                    return Ok(());
                }
                Err(e) => e.to_string(),
            };
            debug!("reconnecting: {error}");
            let next = Instant::now() + RECONNECT_EVERY;
            if next >= give_up {
                return Err(StopReason::Lost(error));
            }
            while !self.stopping() && Instant::now() < next {
                let _ = inbox.recv_timeout(TICK);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tvpipe::error::Error as InnerError;
    use crate::tvpipe::types::{Backlog, Capabilities};

    /// SPS and PPS of a 1280x720 stream, then an IDR picture.
    fn keyframe() -> Vec<u8> {
        let mut d = vec![0, 0, 0, 1];
        d.extend(
            crate::tvpipe::util::hex::decode("2742001f898a300a00b74d40434041e10084d0").unwrap(),
        );
        d.extend([
            0, 0, 0, 1, 0x68, 0xcb, 0x8c, 0xb2, 0, 0, 1, 0x65, 0x88, 1, 2,
        ]);
        d
    }
    const PICTURE: [u8; 7] = [0, 0, 0, 1, 0x41, 0x9a, 3];

    /// What a pretend receiver got, and how it behaves.
    #[derive(Default)]
    struct Log {
        size: Option<(u32, u32)>,
        video: Vec<(u64, bool)>,
        sound: usize,
        stopped: usize,
        lost: bool,
        finished: bool,
        delay: Duration,
    }

    struct FakeSink(Arc<Mutex<Log>>, Capabilities);

    impl FakeSink {
        fn boxed(log: &Arc<Mutex<Log>>) -> Box<dyn Sink> {
            Box::new(FakeSink(
                log.clone(),
                Capabilities {
                    max_width: 1920,
                    max_height: 1080,
                    max_fps: Ratio::integer(60),
                    video_codecs: vec![VideoCodec::H264],
                    audio_formats: Vec::new(),
                    audio_family: AudioFamily::AirPlay,
                    max_bitrate_kbps: Some(25_000),
                    max_pixels_per_second: None,
                    min_latency_ms: None,
                    preferred_latency_ms: None,
                    display_aspect: None,
                    max_key_interval_ms: Some(500),
                },
            ))
        }
    }

    impl Sink for FakeSink {
        fn name(&self) -> &str {
            "fake"
        }
        fn capabilities(&self) -> &Capabilities {
            &self.1
        }
        fn start(&mut self, v: &VideoInfo, _: Option<&AudioInfo>) -> InnerResult<()> {
            lock(&self.0).size = Some((v.width, v.height));
            Ok(())
        }
        fn push(&mut self, f: &EncodedFrame) -> InnerResult<SinkStatus> {
            let status = self.check()?;
            let mut log = lock(&self.0);
            match f.track {
                TrackKind::Video => log.video.push((f.pts, f.keyframe)),
                _ => log.sound += 1,
            }
            Ok(status)
        }
        fn check(&self) -> InnerResult<SinkStatus> {
            let log = lock(&self.0);
            match (log.lost, log.finished) {
                (true, _) => Err(InnerError::timeout("gone")),
                (_, true) => Ok(SinkStatus::Finished),
                _ => Ok(SinkStatus::Accepted),
            }
        }
        fn wants_keyframe(&self) -> bool {
            false
        }
        fn backlog(&self) -> Option<Backlog> {
            Some(Backlog {
                delay: lock(&self.0).delay,
                limit: Duration::from_millis(100),
                dropped: 0,
            })
        }
        fn stop(&mut self) -> InnerResult<()> {
            lock(&self.0).stopped += 1;
            Ok(())
        }
    }

    fn session(log: &Arc<Mutex<Log>>, again: Option<Arc<Mutex<Log>>>) -> Session {
        let connector: Connector = Box::new(move || match &again {
            Some(log) => Ok(FakeSink::boxed(log)),
            None => Err(InnerError::timeout("still gone")),
        });
        let options = Options {
            pairings: None,
            ..Options::default()
        };
        Session::start(FakeSink::boxed(log), connector, options).unwrap()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn wait_for(s: &Session, want: Event) {
        for _ in 0..20 {
            match s.next_event(ms(1500)) {
                Some(e) if e == want => return,
                Some(_) => {}
                None => break,
            }
        }
        panic!("no {want:?}");
    }

    fn wait_for_request(s: &Session, want: Request) {
        assert_eq!(s.next_request(ms(1500)), Some(want));
    }

    #[test]
    fn starts_at_a_keyframe_and_sends_in_order() {
        let log = Arc::default();
        let s = session(&log, None);
        let f = s.video_format();
        assert_eq!(
            (f.width, f.height, f.max_fps, f.bitrate_kbps),
            (1920, 1080, 60, 6000)
        );
        assert_eq!(s.send_h264(&PICTURE, ms(1)).unwrap(), Sent::Dropped);
        wait_for_request(&s, Request::Keyframe);
        assert_eq!(s.send_h264(&keyframe(), ms(100)).unwrap(), Sent::Queued);
        assert_eq!(s.send_h264(&PICTURE, ms(200)).unwrap(), Sent::Queued);
        wait_for(&s, Event::Live);
        s.send_sound(&[0; 960 * 2 * 2], ms(100)).unwrap();
        std::thread::sleep(ms(150));
        {
            let log = lock(&log);
            assert_eq!(log.size, Some((1280, 720)));
            assert_eq!(log.video, [(9000, true), (18_000, false)]);
            assert!(log.sound >= 4, "{}", log.sound);
        }
        s.stop();
        assert_eq!(lock(&log).stopped, 1);
    }

    #[test]
    fn refuses_what_it_cannot_send() {
        let s = session(&Arc::default(), None);
        let kind = |r: Result<Sent>| r.unwrap_err().kind();
        assert_eq!(
            kind(s.send_h264(&[1, 2, 3], ms(1))),
            ErrorKind::InvalidInput
        );
        assert_eq!(kind(s.send_h264(&[], ms(1))), ErrorKind::InvalidInput);
        assert_eq!(
            kind(s.send_h264(&[0, 0, 0, 1, 0x67, 1], ms(1))),
            ErrorKind::InvalidInput
        );
        s.send_h264(&keyframe(), ms(10)).unwrap();
        assert_eq!(kind(s.send_h264(&PICTURE, ms(10))), ErrorKind::InvalidInput);
        assert!(s.send_sound(&[0; 3], ms(1)).is_err());
    }

    #[test]
    fn a_receiver_that_ends_it_stops_the_session() {
        let log: Arc<Mutex<Log>> = Arc::default();
        let s = session(&log, None);
        s.send_h264(&keyframe(), ms(1)).unwrap();
        wait_for(&s, Event::Live);
        lock(&log).finished = true;
        // Noticed without another picture.
        wait_for(&s, Event::Stopped(StopReason::EndedByReceiver));
        let e = s.send_h264(&keyframe(), ms(2)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Ended);
    }

    #[test]
    fn reconnects_and_starts_again_at_a_keyframe() {
        let (first, second): (Arc<Mutex<Log>>, Arc<Mutex<Log>>) = Default::default();
        let s = session(&first, Some(second.clone()));
        s.send_h264(&keyframe(), ms(1)).unwrap();
        wait_for(&s, Event::Live);
        lock(&first).lost = true;
        wait_for(&s, Event::Reconnecting);
        wait_for_request(&s, Request::Keyframe);
        assert_eq!(s.send_h264(&PICTURE, ms(2)).unwrap(), Sent::Dropped);
        s.send_h264(&keyframe(), ms(3)).unwrap();
        wait_for(&s, Event::Live);
        assert_eq!(lock(&second).video, [(270, true)]);
        assert_eq!(lock(&first).stopped, 1);
    }

    #[test]
    fn gives_up_on_a_receiver_that_stays_lost() {
        let log: Arc<Mutex<Log>> = Arc::default();
        let s = session(&log, None);
        lock(&log).lost = true;
        wait_for(&s, Event::Stopped(StopReason::Lost("still gone".into())));
    }

    #[test]
    fn asks_for_a_lower_bitrate_when_the_network_is_behind() {
        let log: Arc<Mutex<Log>> = Arc::default();
        let s = session(&log, None);
        s.send_h264(&keyframe(), ms(1)).unwrap();
        wait_for(&s, Event::Live);
        lock(&log).delay = ms(60);
        wait_for_request(&s, Request::Bitrate { kbps: 4800 });
    }
}
