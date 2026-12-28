//! The part that is the same everywhere: takes the app's pictures, keeps
//! the stream steady, and does what the session asks for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cordless_send::{Request, Session};

use crate::frame::{Frame, Picture};
use crate::{platform, Error, Result};

/// A still picture is sent again after this. Receivers need a steady stream.
const REPEAT_AFTER: Duration = Duration::from_millis(200);
/// How often the session's requests are looked at while nothing happens.
const TICK: Duration = Duration::from_millis(20);

/// Optional settings.
#[derive(Debug, Clone)]
pub struct Options {
    /// Pictures that arrive faster than this are skipped.
    pub max_fps: u32,
    /// The largest picture to send, even when the receiver takes more.
    pub max_size: (u32, u32),
}

impl Default for Options {
    fn default() -> Options {
        Options {
            max_fps: 30,
            max_size: (1920, 1080),
        }
    }
}

/// What an encoder is set up with. Pictures of any size, but always about
/// this shape, are scaled to `width` x `height`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Pictures from one keyframe to the next, at most.
    pub keyframe_every: u32,
}

/// Where encoded pictures go: H.264 with start codes, and its time.
pub(crate) type Output = Arc<dyn Fn(&[u8], Duration) + Send + Sync>;

/// A hardware encoder.
pub(crate) trait Backend: Send {
    fn name(&self) -> &str;
    /// Encodes one picture. The result reaches the [`Output`] a little later.
    fn encode(&mut self, picture: &Picture, time: Duration, keyframe: bool) -> Result<()>;
    fn set_bitrate(&mut self, kbps: u32);
}

pub(crate) type Open = fn(&Settings, Output) -> Result<Box<dyn Backend>>;

/// Where the pictures go and the requests come from: a session, or a test.
pub(crate) trait Target: Send + Sync + 'static {
    fn send(&self, h264: &[u8], time: Duration);
    fn request(&self) -> Option<Request>;
}

impl Target for Session {
    fn send(&self, h264: &[u8], time: Duration) {
        if let Err(e) = self.send_h264(h264, time) {
            debug!("not sent: {e}");
        }
    }
    fn request(&self) -> Option<Request> {
        self.next_request(Duration::ZERO)
    }
}

#[derive(Default)]
struct Shared {
    next: Mutex<Slot>,
    arrived: Condvar,
    stop: AtomicBool,
}

#[derive(Default)]
struct Slot {
    /// The newest picture nobody has encoded yet.
    picture: Option<(Picture, Duration)>,
    /// When the last accepted picture was made.
    last: Option<Duration>,
    failed: Option<Error>,
}

/// A running encoder. Dropping it stops encoding; the session goes on.
pub struct Encoder {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    name: String,
    min_gap: Duration,
    screen: (u32, u32),
}

/// Starts encoding for `session`. Tries every hardware encoder until one
/// really produces video, which takes a moment.
pub fn start(session: &Arc<Session>, options: Options) -> Result<Encoder> {
    let format = session.video_format();
    let fps = options.max_fps.clamp(1, format.max_fps.max(1));
    let settings = Settings {
        // Encoders need even sizes.
        width: format.width.min(options.max_size.0).max(64) & !1,
        height: format.height.min(options.max_size.1).max(64) & !1,
        fps,
        bitrate_kbps: format.bitrate_kbps,
        keyframe_every: ((fps as f64 * format.keyframe_every.as_secs_f64()) as u32).max(1),
    };
    start_with(session.clone(), settings, platform::open)
}

fn start_with(target: Arc<dyn Target>, settings: Settings, open: Open) -> Result<Encoder> {
    let min_gap = Duration::from_secs(1) * 4 / (settings.fps * 5);
    let output: Output = {
        let target = target.clone();
        Arc::new(move |h264, time| target.send(h264, time))
    };
    let backend = open(&settings, output.clone())?;
    let name = backend.name().to_owned();
    info!(
        "encoding {}x{} with {name}",
        settings.width, settings.height
    );
    let screen = (settings.width, settings.height);
    let shared = Arc::new(Shared::default());
    let worker = Worker {
        shared: shared.clone(),
        target,
        settings,
        open,
        output,
        backend,
    };
    let worker = std::thread::Builder::new()
        .name("cordless-encode".into())
        .spawn(move || worker.run())
        .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
    Ok(Encoder {
        shared,
        worker: Some(worker),
        name,
        min_gap,
        screen,
    })
}

impl Encoder {
    /// Hands over the next picture, made at `time` on the same clock as the
    /// session's sound. Copies it and returns at once. When encoding is
    /// behind, only the newest picture is kept. A picture that stands still
    /// does not have to be pushed again.
    pub fn push(&self, frame: &Frame<'_>, time: Duration) -> Result<()> {
        {
            let mut slot = lock(&self.shared.next);
            if let Some(e) = &slot.failed {
                return Err(e.clone());
            }
            if slot.last.is_some_and(|t| time < t + self.min_gap) {
                return Ok(());
            }
            slot.last = Some(time);
        }
        let picture = frame.to_picture(self.screen)?;
        lock(&self.shared.next).picture = Some((picture, time));
        self.shared.arrived.notify_one();
        Ok(())
    }

    /// The encoder in use, for logs.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.arrived.notify_one();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Worker {
    shared: Arc<Shared>,
    target: Arc<dyn Target>,
    settings: Settings,
    open: Open,
    output: Output,
    backend: Box<dyn Backend>,
}

/// The picture on screen: when it was last sent, on both clocks.
struct Current {
    picture: Picture,
    time: Duration,
    at: Instant,
}

impl Worker {
    fn run(mut self) {
        let mut current: Option<Current> = None;
        let mut keyframe = true;
        while !self.shared.stop.load(Ordering::Acquire) {
            let new = {
                let slot = lock(&self.shared.next);
                self.shared
                    .arrived
                    .wait_timeout_while(slot, TICK, |s| {
                        s.picture.is_none() && !self.shared.stop.load(Ordering::Acquire)
                    })
                    .unwrap_or_else(|e| e.into_inner())
                    .0
                    .picture
                    .take()
            };
            while let Some(request) = self.target.request() {
                match request {
                    Request::Keyframe => keyframe = true,
                    Request::Bitrate { kbps } => {
                        self.settings.bitrate_kbps = kbps;
                        self.backend.set_bitrate(kbps);
                    }
                    _ => {}
                }
            }
            let now = Instant::now();
            let due = match (new, current.take()) {
                (Some((picture, time)), old) => Current {
                    picture,
                    // A repeated picture may have run ahead of the app.
                    time: old.map_or(time, |o| time.max(o.time + Duration::from_millis(1))),
                    at: now,
                },
                (None, Some(old)) if keyframe || now - old.at >= REPEAT_AFTER => Current {
                    time: old.time + (now - old.at).max(Duration::from_millis(1)),
                    at: now,
                    ..old
                },
                (None, old) => {
                    current = old;
                    continue;
                }
            };
            match self.backend.encode(&due.picture, due.time, keyframe) {
                Ok(()) => keyframe = false,
                Err(e) => {
                    warn!("{}: {e}; starting it again", self.backend.name());
                    match (self.open)(&self.settings, self.output.clone()) {
                        Ok(b) => self.backend = b,
                        Err(again) => {
                            error!("{again}");
                            lock(&self.shared.next).failed = Some(Error::Failed(e.to_string()));
                            return;
                        }
                    }
                    keyframe = true;
                }
            }
            current = Some(due);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Format;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeTarget {
        sent: Mutex<Vec<(Vec<u8>, Duration)>>,
        requests: Mutex<VecDeque<Request>>,
    }

    impl Target for FakeTarget {
        fn send(&self, h264: &[u8], time: Duration) {
            lock(&self.sent).push((h264.to_vec(), time));
        }
        fn request(&self) -> Option<Request> {
            lock(&self.requests).pop_front()
        }
    }

    /// "Encodes" to: keyframe, first byte of the picture, bitrate / 100.
    /// A picture of 66s breaks it.
    struct FakeBackend(Output, u8);

    impl Backend for FakeBackend {
        fn name(&self) -> &str {
            "fake"
        }
        fn encode(&mut self, p: &Picture, time: Duration, keyframe: bool) -> Result<()> {
            if p.data[0] == 66 {
                return Err(Error::Failed("broken".into()));
            }
            (self.0)(&[keyframe as u8, p.data[0], self.1], time);
            Ok(())
        }
        fn set_bitrate(&mut self, kbps: u32) {
            self.1 = (kbps / 100) as u8;
        }
    }

    fn fake(settings: &Settings, output: Output) -> Result<Box<dyn Backend>> {
        Ok(Box::new(FakeBackend(
            output,
            (settings.bitrate_kbps / 100) as u8,
        )))
    }

    fn started() -> (Arc<FakeTarget>, Encoder) {
        let target = Arc::new(FakeTarget::default());
        let settings = Settings {
            width: 64,
            height: 64,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: 15,
        };
        let encoder = start_with(target.clone(), settings, fake).unwrap();
        (target, encoder)
    }

    fn push(e: &Encoder, shade: u8, ms: u64) {
        let data = [shade; 16 * 16 * 4];
        e.push(
            &Frame::new(&data, 16, 16, Format::Bgra),
            Duration::from_millis(ms),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(40));
    }

    #[test]
    fn a_still_picture_keeps_the_stream_going() {
        let (target, e) = started();
        push(&e, 1, 1000);
        std::thread::sleep(Duration::from_millis(600));
        let sent = lock(&target.sent).clone();
        assert!((3..=5).contains(&sent.len()), "{sent:?}");
        assert_eq!(
            (&sent[0].0[..], sent[0].1),
            (&[1, 1, 60][..], Duration::from_millis(1000))
        );
        assert!(sent[1..].iter().all(|(d, _)| d == &[0, 1, 60]));
        // Repeats keep pace with real time.
        let gap = sent[1].1 - sent[0].1;
        assert!((190..300).contains(&gap.as_millis()), "{gap:?}");
        drop(e);
        // The next picture never goes back in time.
        let times: Vec<_> = lock(&target.sent).iter().map(|s| s.1).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn does_what_the_session_asks_even_when_still() {
        let (target, e) = started();
        push(&e, 1, 0);
        lock(&target.requests).extend([Request::Bitrate { kbps: 3000 }, Request::Keyframe]);
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(lock(&target.sent)[1].0, [1, 1, 30]);
        drop(e);
    }

    #[test]
    fn too_many_pictures_are_skipped() {
        let (target, e) = started();
        push(&e, 1, 0);
        push(&e, 2, 10);
        push(&e, 3, 33);
        let shades: Vec<u8> = lock(&target.sent).iter().map(|s| s.0[1]).collect();
        assert_eq!(shades, [1, 3]);
    }

    #[test]
    fn starts_again_after_a_failure_with_a_keyframe() {
        let (target, e) = started();
        push(&e, 1, 0);
        push(&e, 66, 50);
        push(&e, 2, 100);
        let sent = lock(&target.sent).clone();
        assert_eq!(sent.last().unwrap().0, [1, 2, 60]);
        assert_eq!(e.name(), "fake");
    }
}
