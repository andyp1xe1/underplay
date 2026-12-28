use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cordless_send::{Request, Session};

use crate::frame::{Frame, Picture};
use crate::{platform, Error, Result};

// Receivers expect a continuous stream.
const REPEAT_AFTER: Duration = Duration::from_millis(200);
const TICK: Duration = Duration::from_millis(20);

/// Encoder options.
#[derive(Debug, Clone)]
pub struct Options {
    /// Frames above this rate are dropped.
    pub max_fps: u32,
    /// Maximum output size. The receiver's limit also applies.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub keyframe_every: u32,
}

pub(crate) type Output = Arc<dyn Fn(&[u8], Duration) + Send + Sync>;

pub(crate) trait Backend: Send {
    fn name(&self) -> &str;
    fn encode(&mut self, picture: &Picture, time: Duration, keyframe: bool) -> Result<()>;
    fn set_bitrate(&mut self, kbps: u32);
}

pub(crate) type Open = fn(&Settings, Output) -> Result<Box<dyn Backend>>;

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
    picture: Option<(Picture, Duration)>,
    last: Option<Duration>,
    failed: Option<Error>,
}

/// Running encoder. Dropping it stops encoding and leaves the session open.
pub struct Encoder {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    name: String,
    min_gap: Duration,
    screen: (u32, u32),
}

/// Starts a hardware encoder for `session`.
///
/// Test-encodes with each available encoder and uses the first that works.
/// Consumes [`Session::next_request`].
pub fn start(session: &Arc<Session>, options: Options) -> Result<Encoder> {
    let format = session.video_format();
    let fps = options.max_fps.clamp(1, format.max_fps.max(1));
    let settings = Settings {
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
    /// Submits a frame captured at `time`, on the same clock as
    /// [`Session::send_sound`]. Copies the frame and does not wait for encoding.
    ///
    /// - The frame is scaled to the output size and letterboxed if needed.
    /// - Only the latest frame is kept if the encoder is busy.
    /// - The last frame is repeated every 200 ms if no new one arrives.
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

    /// Name of the encoder in use, e.g. `vah264enc`.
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
                    warn!("{}: {e}; restarting", self.backend.name());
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
    fn repeats_the_last_frame() {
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
        let gap = sent[1].1 - sent[0].1;
        assert!((190..300).contains(&gap.as_millis()), "{gap:?}");
        drop(e);
        let times: Vec<_> = lock(&target.sent).iter().map(|s| s.1).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn handles_requests_without_new_frames() {
        let (target, e) = started();
        push(&e, 1, 0);
        lock(&target.requests).extend([Request::Bitrate { kbps: 3000 }, Request::Keyframe]);
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(lock(&target.sent)[1].0, [1, 1, 30]);
        drop(e);
    }

    #[test]
    fn limits_the_frame_rate() {
        let (target, e) = started();
        push(&e, 1, 0);
        push(&e, 2, 10);
        push(&e, 3, 33);
        let shades: Vec<u8> = lock(&target.sent).iter().map(|s| s.0[1]).collect();
        assert_eq!(shades, [1, 3]);
    }

    #[test]
    fn restarts_with_a_keyframe_after_a_failure() {
        let (target, e) = started();
        push(&e, 1, 0);
        push(&e, 66, 50);
        push(&e, 2, 100);
        let sent = lock(&target.sent).clone();
        assert_eq!(sent.last().unwrap().0, [1, 2, 60]);
        assert_eq!(e.name(), "fake");
    }
}
