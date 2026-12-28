use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cordless_send::{Request, Session};

use crate::frame::{Frame, Picture};
use crate::schedule::{RateLimit, Schedule};
use crate::{platform, Error, Result};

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
    failed: Option<Error>,
}

/// Running encoder. Dropping it stops encoding and leaves the session open.
pub struct Encoder {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    name: String,
    rate: Mutex<RateLimit>,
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

#[allow(clippy::disallowed_methods)]
fn start_with(target: Arc<dyn Target>, settings: Settings, open: Open) -> Result<Encoder> {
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
    let rate = Mutex::new(RateLimit::new(settings.fps));
    let shared = Arc::new(Shared::default());
    let worker = Worker {
        shared: shared.clone(),
        target,
        settings,
        open,
        output,
        backend,
        schedule: Schedule::new(),
    };
    let worker = std::thread::Builder::new()
        .name("cordless-encode".into())
        .spawn(move || worker.run())
        .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
    Ok(Encoder {
        shared,
        worker: Some(worker),
        name,
        rate,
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
        if let Some(e) = &lock(&self.shared.next).failed {
            return Err(e.clone());
        }
        if !lock(&self.rate).accept(time) {
            return Ok(());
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
    schedule: Schedule<Picture>,
}

impl Worker {
    #[allow(clippy::disallowed_methods)]
    fn run(mut self) {
        while !self.shared.stop.load(Ordering::Acquire) {
            let new = self.wait();
            if let Err(e) = self.step(new, Instant::now()) {
                error!("{e}");
                lock(&self.shared.next).failed = Some(e);
                return;
            }
        }
    }

    fn wait(&self) -> Option<(Picture, Duration)> {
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
    }

    fn step(&mut self, new: Option<(Picture, Duration)>, now: Instant) -> Result<()> {
        while let Some(request) = self.target.request() {
            match request {
                Request::Keyframe => self.schedule.request_keyframe(),
                Request::Bitrate { kbps } => {
                    self.settings.bitrate_kbps = kbps;
                    self.backend.set_bitrate(kbps);
                }
                _ => {}
            }
        }
        let Some(due) = self.schedule.next(new, now) else {
            return Ok(());
        };
        match self.backend.encode(due.picture, due.time, due.keyframe) {
            Ok(()) => self.schedule.keyframe_encoded(),
            Err(e) => {
                warn!("{}: {e}; restarting", self.backend.name());
                self.backend = (self.open)(&self.settings, self.output.clone())?;
                self.schedule.request_keyframe();
            }
        }
        Ok(())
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

    fn settings() -> Settings {
        Settings {
            width: 64,
            height: 64,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: 15,
        }
    }

    fn worker() -> (Arc<FakeTarget>, Worker) {
        let target = Arc::new(FakeTarget::default());
        let output: Output = {
            let target = target.clone();
            Arc::new(move |h264, time| target.send(h264, time))
        };
        let worker = Worker {
            shared: Arc::default(),
            target: target.clone(),
            settings: settings(),
            open: fake,
            backend: fake(&settings(), output.clone()).unwrap(),
            output,
            schedule: Schedule::new(),
        };
        (target, worker)
    }

    fn picture(shade: u8, ms: u64) -> Option<(Picture, Duration)> {
        let data = [shade; 16 * 16 * 4];
        let picture = Frame::new(&data, 16, 16, Format::Bgra).to_picture((64, 64));
        Some((picture.unwrap(), Duration::from_millis(ms)))
    }

    fn sent(target: &FakeTarget) -> Vec<Vec<u8>> {
        lock(&target.sent).iter().map(|s| s.0.clone()).collect()
    }

    #[test]
    fn applies_requests_without_new_frames() {
        let (target, mut w) = worker();
        let now = Instant::now();
        w.step(picture(1, 0), now).unwrap();
        w.step(None, now).unwrap();
        lock(&target.requests).extend([Request::Bitrate { kbps: 3000 }, Request::Keyframe]);
        w.step(None, now).unwrap();
        assert_eq!(sent(&target), [[1, 1, 60], [1, 1, 30]]);
    }

    #[test]
    fn restarts_with_a_keyframe_after_a_failure() {
        let (target, mut w) = worker();
        let now = Instant::now();
        for shade in [1, 66, 2, 3] {
            w.step(picture(shade, 0), now).unwrap();
        }
        assert_eq!(sent(&target), [[1, 1, 60], [1, 2, 60], [0, 3, 60]]);
    }

    #[test]
    fn stops_when_the_encoder_cannot_restart() {
        let (_, mut w) = worker();
        w.open = |_, _| Err(Error::NoEncoder("gone".into()));
        let result = w.step(picture(66, 0), Instant::now());
        assert_eq!(result, Err(Error::NoEncoder("gone".into())));
    }

    #[test]
    fn encodes_pushed_frames_on_its_thread() {
        let (tx, rx) = std::sync::mpsc::channel();
        struct Channel(Mutex<std::sync::mpsc::Sender<Duration>>);
        impl Target for Channel {
            fn send(&self, _: &[u8], time: Duration) {
                let _ = lock(&self.0).send(time);
            }
            fn request(&self) -> Option<Request> {
                None
            }
        }
        let target = Arc::new(Channel(Mutex::new(tx)));
        let e = start_with(target, settings(), fake).unwrap();
        assert_eq!(e.name(), "fake");
        let data = [1; 16 * 16 * 4];
        let time = Duration::from_millis(7);
        e.push(&Frame::new(&data, 16, 16, Format::Bgra), time)
            .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(time));
    }
}
