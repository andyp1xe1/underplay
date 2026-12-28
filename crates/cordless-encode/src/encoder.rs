use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::frame::{Frame, Picture};
use crate::schedule::{RateLimit, Schedule};
use crate::{platform, Error, Result};

/// Encoder settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Output width. Rounded down to an even number.
    pub width: u32,
    /// Output height. Rounded down to an even number.
    pub height: u32,
    /// Frames above this rate are dropped.
    pub fps: u32,
    /// Initial bitrate.
    pub bitrate_kbps: u32,
    /// Maximum keyframe interval.
    pub keyframe_every: Duration,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            width: 1920,
            height: 1080,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: Duration::from_millis(500),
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

pub(crate) trait Backend {
    fn name(&self) -> &str;
    fn encode(&mut self, picture: &Picture, time: Duration, keyframe: bool) -> Result<()>;
    fn set_bitrate(&mut self, kbps: u32);
}

pub(crate) type Open = fn(&Settings, Output) -> Result<Box<dyn Backend>>;

// Drivers can list encoders that fail when used, so each is tested first.
const PROOF_TIME: Duration = Duration::from_secs(3);

#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
pub(crate) fn prove(
    settings: &Settings,
    start: impl FnOnce(Output) -> Result<Box<dyn Backend>>,
) -> Result<()> {
    prove_within(PROOF_TIME, settings, start)
}

fn prove_within(
    limit: Duration,
    settings: &Settings,
    start: impl FnOnce(Output) -> Result<Box<dyn Backend>>,
) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut encoder = start(Arc::new(move |h264: &[u8], _| {
        let _ = tx.send(h264.starts_with(&[0, 0, 0, 1]) || h264.starts_with(&[0, 0, 1]));
    }))?;
    let black = Picture::black(settings.width, settings.height);
    for i in 0..3 {
        encoder.encode(&black, Duration::from_millis(33 * i), i == 0)?;
    }
    match rx.recv_timeout(limit) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::Failed("output is not Annex B H.264".into())),
        Err(_) => {
            encoder.encode(&black, Duration::from_millis(100), false)?;
            Err(Error::Failed("no output".into()))
        }
    }
}

#[derive(Default)]
struct Shared {
    next: Mutex<Slot>,
    changed: Condvar,
}

#[derive(Default)]
struct Slot {
    picture: Option<(Picture, Duration)>,
    keyframe: bool,
    bitrate: Option<u32>,
    stop: bool,
    failed: Option<Error>,
}

impl Slot {
    fn is_empty(&self) -> bool {
        self.picture.is_none() && !self.keyframe && self.bitrate.is_none() && !self.stop
    }
}

impl Shared {
    fn change(&self, change: impl FnOnce(&mut Slot)) {
        change(&mut lock(&self.next));
        self.changed.notify_one();
    }
}

/// Running encoder. Dropping it stops encoding.
pub struct Encoder {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    name: String,
    rate: RateLimit,
    screen: (u32, u32),
}

/// Starts the first hardware encoder that works.
///
/// `output` receives each encoded frame in Annex B format with its capture time. It is called
/// on other threads.
pub fn start(
    options: Options,
    output: impl Fn(&[u8], Duration) + Send + Sync + 'static,
) -> Result<Encoder> {
    let fps = options.fps.max(1);
    let settings = Settings {
        width: options.width.max(64) & !1,
        height: options.height.max(64) & !1,
        fps,
        bitrate_kbps: options.bitrate_kbps,
        keyframe_every: ((fps as f64 * options.keyframe_every.as_secs_f64()) as u32).max(1),
    };
    start_with(settings, Arc::new(output), platform::open)
}

#[allow(clippy::disallowed_methods)]
fn start_with(settings: Settings, output: Output, open: Open) -> Result<Encoder> {
    let screen = (settings.width, settings.height);
    let rate = RateLimit::new(settings.fps);
    let shared = Arc::new(Shared::default());
    let (opened, result) = mpsc::channel();
    let for_worker = shared.clone();
    let run = move || match open(&settings, output.clone()) {
        Ok(backend) => {
            let _ = opened.send(Ok(backend.name().to_owned()));
            let worker = Worker {
                shared: for_worker,
                settings,
                open,
                output,
                backend,
                schedule: Schedule::new(),
            };
            worker.run();
        }
        Err(e) => {
            let _ = opened.send(Err(e));
        }
    };
    let worker = std::thread::Builder::new()
        .name("cordless-encode".into())
        .spawn(run)
        .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
    let name = result
        .recv()
        .unwrap_or_else(|_| Err(Error::Failed("the encoder thread ended".into())))?;
    info!("encoding {}x{} with {name}", screen.0, screen.1);
    Ok(Encoder {
        shared,
        worker: Some(worker),
        name,
        rate,
        screen,
    })
}

impl Encoder {
    /// Copies a frame captured at `time` and encodes it in the background.
    ///
    /// Scales it to the output size, with black borders if needed. Skips frames if the
    /// encoder is busy and repeats the last one every 200 ms if no new one arrives.
    pub fn push(&mut self, frame: &Frame<'_>, time: Duration) -> Result<()> {
        if let Some(e) = &lock(&self.shared.next).failed {
            return Err(e.clone());
        }
        if !self.rate.accept(time) {
            return Ok(());
        }
        let picture = frame.to_picture(self.screen)?;
        self.shared
            .change(|slot| slot.picture = Some((picture, time)));
        Ok(())
    }

    /// Returns a handle that can be moved to other threads.
    pub fn control(&self) -> Control {
        Control(self.shared.clone())
    }

    /// Name of the encoder in use, e.g. `vah264enc`.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Changes a running [`Encoder`].
#[derive(Clone)]
pub struct Control(Arc<Shared>);

impl Control {
    /// Makes the next frame a keyframe. Repeats the last frame if there is no new one.
    pub fn request_keyframe(&self) {
        self.0.change(|slot| slot.keyframe = true);
    }

    /// Changes the bitrate.
    pub fn set_bitrate(&self, kbps: u32) {
        self.0.change(|slot| slot.bitrate = Some(kbps));
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.shared.change(|slot| slot.stop = true);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Work {
    picture: Option<(Picture, Duration)>,
    keyframe: bool,
    bitrate: Option<u32>,
}

struct Worker {
    shared: Arc<Shared>,
    settings: Settings,
    open: Open,
    output: Output,
    backend: Box<dyn Backend>,
    schedule: Schedule<Picture>,
}

impl Worker {
    #[allow(clippy::disallowed_methods)]
    fn run(mut self) {
        while let Some(work) = self.wait(Instant::now()) {
            if let Err(e) = self.step(work, Instant::now()) {
                error!("{e}");
                lock(&self.shared.next).failed = Some(e);
                return;
            }
        }
    }

    fn wait(&self, now: Instant) -> Option<Work> {
        let slot = lock(&self.shared.next);
        let changed = &self.shared.changed;
        let mut slot = match self.schedule.deadline() {
            None => changed
                .wait_while(slot, |s| s.is_empty())
                .unwrap_or_else(|e| e.into_inner()),
            Some(at) => {
                let limit = at.saturating_duration_since(now);
                changed
                    .wait_timeout_while(slot, limit, |s| s.is_empty())
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
        };
        let work = Work {
            picture: slot.picture.take(),
            keyframe: std::mem::take(&mut slot.keyframe),
            bitrate: slot.bitrate.take(),
        };
        (!slot.stop).then_some(work)
    }

    fn step(&mut self, work: Work, now: Instant) -> Result<()> {
        if work.keyframe {
            self.schedule.request_keyframe();
        }
        if let Some(kbps) = work.bitrate {
            self.settings.bitrate_kbps = kbps;
            self.backend.set_bitrate(kbps);
        }
        let Some(due) = self.schedule.next(work.picture, now) else {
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

    const MAX_LAG: usize = 2;

    #[derive(Default)]
    struct Sent {
        frames: Mutex<Vec<(Vec<u8>, Duration)>>,
        arrived: Condvar,
    }

    impl Sent {
        fn output(self: &Arc<Self>) -> Output {
            let sent = self.clone();
            Arc::new(move |h264, time| {
                lock(&sent.frames).push((h264.to_vec(), time));
                sent.arrived.notify_all();
            })
        }

        fn wait_for(&self, frames: usize) -> MutexGuard<'_, Vec<(Vec<u8>, Duration)>> {
            let limit = Duration::from_secs(5);
            let (sent, timeout) = self
                .arrived
                .wait_timeout_while(lock(&self.frames), limit, |s| s.len() < frames)
                .unwrap();
            assert!(!timeout.timed_out(), "{} of {frames} frames", sent.len());
            sent
        }

        fn data(&self) -> Vec<Vec<u8>> {
            lock(&self.frames).iter().map(|s| s.0.clone()).collect()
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

    fn worker() -> (Arc<Sent>, Worker) {
        let sent = Arc::new(Sent::default());
        let output = sent.output();
        let worker = Worker {
            shared: Arc::default(),
            settings: settings(),
            open: fake,
            backend: fake(&settings(), output.clone()).unwrap(),
            output,
            schedule: Schedule::new(),
        };
        (sent, worker)
    }

    fn picture(shade: u8, ms: u64) -> Option<(Picture, Duration)> {
        let data = [shade; 16 * 16 * 4];
        let picture = Frame::new(&data, 16, 16, Format::Bgra).to_picture((64, 64));
        Some((picture.unwrap(), Duration::from_millis(ms)))
    }

    fn new(shade: u8, ms: u64) -> Work {
        Work {
            picture: picture(shade, ms),
            ..Work::default()
        }
    }

    #[test]
    fn applies_changes_without_new_frames() {
        let (sent, mut w) = worker();
        let now = Instant::now();
        w.step(new(1, 0), now).unwrap();
        w.step(Work::default(), now).unwrap();
        let changes = Work {
            keyframe: true,
            bitrate: Some(3000),
            ..Work::default()
        };
        w.step(changes, now).unwrap();
        assert_eq!(sent.data(), [[1, 1, 60], [1, 1, 30]]);
    }

    struct Silent(Option<Error>);

    impl Backend for Silent {
        fn name(&self) -> &str {
            "silent"
        }
        fn encode(&mut self, _: &Picture, time: Duration, _: bool) -> Result<()> {
            match &self.0 {
                Some(e) if time >= Duration::from_millis(100) => Err(e.clone()),
                _ => Ok(()),
            }
        }
        fn set_bitrate(&mut self, _: u32) {}
    }

    #[test]
    fn proves_only_encoders_that_answer_with_h264() {
        let prove = |start: &dyn Fn(Output) -> Result<Box<dyn Backend>>| {
            prove_within(Duration::from_millis(5), &settings(), start)
        };
        let failed = |why: &str| Error::Failed(why.into());
        let silent = |e: Option<Error>| prove(&|_| Ok(Box::new(Silent(e.clone()))));
        assert_eq!(silent(None), Err(failed("no output")));
        assert_eq!(silent(Some(failed("gone"))), Err(failed("gone")));
        let not_h264 = prove(&|output| fake(&settings(), output));
        assert_eq!(not_h264, Err(failed("output is not Annex B H.264")));
        let h264 = prove(&|output| {
            output(&[0, 0, 0, 1, 0x67], Duration::ZERO);
            Ok(Box::new(Silent(None)))
        });
        assert_eq!(h264, Ok(()));
    }

    #[test]
    fn restarts_with_a_keyframe_after_a_failure() {
        let (sent, mut w) = worker();
        for shade in [1, 66, 2, 3] {
            w.step(new(shade, 0), Instant::now()).unwrap();
        }
        assert_eq!(sent.data(), [[1, 1, 60], [1, 2, 60], [0, 3, 60]]);
    }

    #[test]
    fn stops_when_the_encoder_cannot_restart() {
        let (_, mut w) = worker();
        w.open = |_, _| Err(Error::NoEncoder("gone".into()));
        let result = w.step(new(66, 0), Instant::now());
        assert_eq!(result, Err(Error::NoEncoder("gone".into())));
    }

    #[test]
    fn its_thread_wakes_for_frames_changes_and_repeats() {
        let sent = Arc::new(Sent::default());
        let mut e = start_with(settings(), sent.output(), fake).unwrap();
        assert_eq!(e.name(), "fake");
        let data = [1; 16 * 16 * 4];
        let time = Duration::from_millis(7);
        e.push(&Frame::new(&data, 16, 16, Format::Bgra), time)
            .unwrap();
        assert_eq!(*sent.wait_for(1), [(vec![1, 1, 60], time)]);
        e.control().request_keyframe();
        assert_eq!(sent.wait_for(2)[1].0, [1, 1, 60]);
        let repeated = sent.wait_for(3)[2].clone();
        assert_eq!(repeated.0, [0, 1, 60]);
        assert!(repeated.1 >= Duration::from_millis(200));
    }

    #[test]
    #[ignore]
    fn encodes_on_real_hardware() {
        let sent = Arc::new(Sent::default());
        let settings = Settings {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: 4000,
            keyframe_every: 300,
        };
        let mut e = platform::open(&settings, sent.output()).unwrap();
        println!("{}", e.name());
        for i in 0..60u64 {
            let (w, h) = if i < 30 { (800, 600) } else { (1920, 1080) };
            let red_and_blue: Vec<u8> = (0..w * h)
                .flat_map(|n| {
                    if n % w < w / 2 {
                        [0, 0, 200, 0]
                    } else {
                        [200, 0, 0, 0]
                    }
                })
                .collect();
            let p = Frame::new(&red_and_blue, w, h, Format::Bgra)
                .to_picture((1280, 720))
                .unwrap();
            e.encode(&p, Duration::from_millis(33 * i), i == 0 || i == 45)
                .unwrap();
            drop(sent.wait_for((i as usize).saturating_sub(MAX_LAG)));
        }
        drop(sent.wait_for(60));
        drop(e);
        let got = lock(&sent.frames);
        if let Some(file) = std::env::var_os("CORDLESS_DUMP") {
            let video: Vec<u8> = got.iter().flat_map(|g| g.0.clone()).collect();
            std::fs::write(file, video).unwrap();
        }
        let types = |d: &[u8]| -> Vec<u8> {
            d.windows(4)
                .filter(|w| w[..3] == [0, 0, 1])
                .map(|w| w[3] & 0x1f)
                .collect()
        };
        assert_eq!(got.len(), 60);
        assert!(got
            .iter()
            .enumerate()
            .all(|(i, g)| g.1.as_millis() as u64 == 33 * i as u64));
        let keys: Vec<usize> = (0..60).filter(|&i| types(&got[i].0).contains(&5)).collect();
        assert!(keys.contains(&0) && keys.contains(&45), "{keys:?}");
        for k in keys {
            let t = types(&got[k].0);
            assert!(t.contains(&7) && t.contains(&8), "no SPS or PPS: {t:?}");
        }
    }

    #[test]
    #[ignore]
    fn changes_the_bitrate_on_real_hardware() {
        let sent = Arc::new(Sent::default());
        let settings = Settings {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: 300,
        };
        let mut e = platform::open(&settings, sent.output()).unwrap();
        let mut seed = 1u32;
        let noise: Vec<Picture> = (0..4)
            .map(|_| {
                let pixels: Vec<u8> = (0..320 * 180)
                    .flat_map(|_| {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        ((seed >> 8) & 0x3f3f3f).to_le_bytes()
                    })
                    .collect();
                let frame = Frame::new(&pixels, 320, 180, Format::Bgra);
                frame.to_picture((1280, 720)).unwrap()
            })
            .collect();
        for i in 0..120 {
            if i == 40 {
                e.set_bitrate(1500);
            }
            let time = Duration::from_millis(33 * i as u64);
            e.encode(&noise[i % 4], time, i == 0).unwrap();
            drop(sent.wait_for(i.saturating_sub(MAX_LAG)));
        }
        drop(sent.wait_for(120));
        drop(e);
        let got: Vec<usize> = sent.data().iter().map(Vec::len).collect();
        assert_eq!(got.len(), 120);
        let average = |frames: std::ops::Range<usize>| {
            got[frames.clone()].iter().sum::<usize>() / frames.len()
        };
        let (before, after) = (average(10..40), average(80..120));
        println!("{before} bytes per frame, then {after}");
        assert!(after * 2 < before);
    }
}
