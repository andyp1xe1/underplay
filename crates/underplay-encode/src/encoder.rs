use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::frame::{Fit, Frame, Picture};
use crate::schedule::Schedule;
use crate::{platform, Error, Gpu, GpuPicture, Result};

/// Encoder settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Output width, at least 64. Rounded down to an even number. Hardware encoders can need more.
    pub width: u32,
    /// Output height, like `width`.
    pub height: u32,
    /// Maximum frame rate. Of pictures that come faster, the newest is shown.
    pub fps: u32,
    /// Initial bitrate.
    pub bitrate_kbps: u32,
    /// Maximum keyframe interval.
    pub keyframe_every: Duration,
    /// How pictures of another shape are fitted. Changed by [`Control::set_fit`].
    pub fit: Fit,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            width: 1920,
            height: 1080,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: Duration::from_millis(500),
            fit: Fit::Whole,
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

pub(crate) type Output = mpsc::Sender<(Vec<u8>, Duration)>;

pub(crate) trait Backend {
    fn name(&self) -> &str;
    fn encode(&mut self, picture: &Picture, fit: Fit, time: Duration, keyframe: bool)
        -> Result<()>;
    fn set_bitrate(&mut self, kbps: u32) -> Result<()>;
    fn gpu(&self) -> Option<Gpu>;
}

pub(crate) type Open = fn(&Settings, Option<&Gpu>, Output) -> Result<Box<dyn Backend>>;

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
    let (output, encoded) = mpsc::channel();
    let mut encoder = start(output)?;
    let black = Picture::black(settings.width, settings.height);
    for i in 0..3 {
        encoder.encode(&black, Fit::Whole, Duration::from_millis(33 * i), i == 0)?;
    }
    match encoded.recv_timeout(limit) {
        Ok((h264, _)) if h264.starts_with(&[0, 0, 0, 1]) || h264.starts_with(&[0, 0, 1]) => Ok(()),
        Ok(_) => Err(Error::Failed("output is not Annex B H.264".into())),
        Err(_) => {
            encoder.encode(&black, Fit::Whole, Duration::from_millis(100), false)?;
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
    fit: Fit,
    stop: bool,
    failed: Option<Error>,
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
    gpu: Option<Gpu>,
    screen: (u32, u32),
    start: Instant,
}

/// Starts the first hardware encoder that works.
pub fn start(options: Options) -> Result<(Encoder, Control, Encoded)> {
    let fps = options.fps.max(1);
    let settings = Settings {
        width: options.width.max(64) & !1,
        height: options.height.max(64) & !1,
        fps,
        bitrate_kbps: options.bitrate_kbps,
        keyframe_every: ((fps as f64 * options.keyframe_every.as_secs_f64()) as u32).max(1),
    };
    if options.width < settings.width || options.height < settings.height || options.fps == 0 {
        warn!("{options:?} is not possible, using {settings:?}");
    }
    let (encoder, control, encoded) = start_with(settings, platform::open)?;
    control.set_fit(options.fit);
    Ok((encoder, control, encoded))
}

#[allow(clippy::disallowed_methods)]
fn start_with(settings: Settings, open: Open) -> Result<(Encoder, Control, Encoded)> {
    let start = Instant::now();
    let (output, encoded) = mpsc::channel();
    let screen = (settings.width, settings.height);
    let shared = Arc::new(Shared::default());
    let (opened, result) = mpsc::channel();
    let for_worker = shared.clone();
    let run = move || match open(&settings, None, output.clone()) {
        Ok(backend) => {
            let gpu = backend.gpu();
            let schedule = Schedule::new(settings.fps);
            let _ = opened.send(Ok((backend.name().to_owned(), gpu.clone())));
            let worker = Worker {
                shared: for_worker,
                settings,
                open,
                output,
                backend,
                gpu,
                schedule,
            };
            worker.run();
        }
        Err(e) => {
            let _ = opened.send(Err(e));
        }
    };
    let worker = std::thread::Builder::new()
        .name("underplay-encode".into())
        .spawn(run)
        .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
    let (name, gpu) = result
        .recv()
        .unwrap_or_else(|_| Err(Error::Failed("the encoder thread ended".into())))?;
    info!("encoding {}x{} with {name}", screen.0, screen.1);
    let control = Control(shared.clone());
    let encoder = Encoder {
        shared,
        worker: Some(worker),
        name,
        gpu,
        screen,
        start,
    };
    let encoded = Encoded {
        frames: encoded,
        start,
    };
    Ok((encoder, control, encoded))
}

impl Encoder {
    /// Copies a frame captured at `time` and encodes it in the background.
    ///
    /// Scales it to the output size, with black borders if needed. Skips frames if the
    /// encoder is busy and repeats the last one every 200 ms if no new one arrives.
    pub fn push(&mut self, frame: &Frame<'_>, time: Instant) -> Result<()> {
        let screen = self.screen;
        let fit = lock(&self.shared.next).fit;
        self.encode(time, || frame.to_picture(screen, fit))
    }

    /// Encodes a picture in the background without copying it, captured at [`GpuPicture::time`].
    ///
    /// Like [`Encoder::push`], and drops the picture when a newer one has replaced it.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] if the picture was not made for [`Encoder::gpu`].
    pub fn push_gpu(&mut self, picture: GpuPicture) -> Result<()> {
        let gpu = self.gpu()?;
        if !platform::reads(&gpu, &picture) {
            let message = "the picture was not made for this encoder";
            return Err(Error::InvalidInput(message.into()));
        }
        self.encode(picture.time, || Picture::gpu(picture))
    }

    /// Returns what the source of the pictures for [`Encoder::push_gpu`] needs to know.
    ///
    /// # Errors
    ///
    /// [`Error::NoGpuInput`] if the encoder does not read graphics memory.
    pub fn gpu(&self) -> Result<Gpu> {
        self.gpu.clone().ok_or(Error::NoGpuInput)
    }

    fn encode(&mut self, time: Instant, picture: impl FnOnce() -> Result<Picture>) -> Result<()> {
        if let Some(e) = &lock(&self.shared.next).failed {
            return Err(e.clone());
        }
        let time = time.saturating_duration_since(self.start);
        let picture = picture()?;
        self.shared
            .change(|slot| slot.picture = Some((picture, time)));
        Ok(())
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

    /// Changes how pictures are fitted. A [`Frame`] that was pushed before is not changed.
    pub fn set_fit(&self, fit: Fit) {
        self.0.change(|slot| {
            slot.keyframe |= slot.fit != fit;
            slot.fit = fit;
        });
    }

    /// Changes the bitrate.
    pub fn set_bitrate(&self, kbps: u32) {
        self.0.change(|slot| slot.bitrate = Some(kbps));
    }
}

/// Encoded frames of an [`Encoder`], in Annex B format, with their capture times.
///
/// Waits for the next frame. Ends when the encoder is dropped or fails.
pub struct Encoded {
    frames: mpsc::Receiver<(Vec<u8>, Duration)>,
    start: Instant,
}

impl Iterator for Encoded {
    type Item = (Vec<u8>, Instant);

    fn next(&mut self) -> Option<(Vec<u8>, Instant)> {
        let (h264, time) = self.frames.recv().ok()?;
        Some((h264, self.start + time))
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
    fit: Fit,
    keyframe: bool,
    bitrate: Option<u32>,
}

struct Worker {
    shared: Arc<Shared>,
    settings: Settings,
    open: Open,
    output: Output,
    backend: Box<dyn Backend>,
    gpu: Option<Gpu>,
    schedule: Schedule<Picture>,
}

impl Worker {
    #[allow(clippy::disallowed_methods)]
    fn run(mut self) {
        while let Some(work) = self.wait() {
            if let Err(e) = self.step(work, Instant::now()) {
                error!("{e}");
                lock(&self.shared.next).failed = Some(e);
                return;
            }
        }
    }

    #[allow(clippy::disallowed_methods)]
    fn wait(&self) -> Option<Work> {
        let changed = &self.shared.changed;
        let mut slot = lock(&self.shared.next);
        loop {
            let now = Instant::now();
            let until = match slot.picture {
                Some(_) => Some(self.schedule.ready().unwrap_or(now)),
                None => self.schedule.deadline(),
            };
            let is_due = until.is_some_and(|until| now >= until);
            if slot.stop {
                return None;
            }
            if is_due || slot.keyframe || slot.bitrate.is_some() {
                return Some(Work {
                    picture: slot.picture.take_if(|_| is_due),
                    fit: slot.fit,
                    keyframe: std::mem::take(&mut slot.keyframe),
                    bitrate: slot.bitrate.take(),
                });
            }
            slot = match until {
                None => changed.wait(slot).unwrap_or_else(|e| e.into_inner()),
                Some(until) => {
                    let waited = changed.wait_timeout(slot, until - now);
                    waited.unwrap_or_else(|e| e.into_inner()).0
                }
            };
        }
    }

    fn step(&mut self, work: Work, now: Instant) -> Result<()> {
        if work.keyframe {
            self.schedule.request_keyframe();
        }
        if let Some(kbps) = work.bitrate {
            self.settings.bitrate_kbps = kbps;
            if let Err(e) = self.backend.set_bitrate(kbps) {
                self.restart(&e)?;
            }
        }
        let Some(due) = self.schedule.next(work.picture, now) else {
            return Ok(());
        };
        match self
            .backend
            .encode(due.picture, work.fit, due.time, due.keyframe)
        {
            Ok(()) => self.schedule.keyframe_encoded(),
            Err(e) => self.restart(&e)?,
        }
        Ok(())
    }

    fn restart(&mut self, why: &Error) -> Result<()> {
        warn!("{}: {why}; restarting", self.backend.name());
        self.backend = (self.open)(&self.settings, self.gpu.as_ref(), self.output.clone())?;
        self.schedule.request_keyframe();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Format;

    const MAX_LAG: usize = 2;

    struct Sent {
        encoded: mpsc::Receiver<(Vec<u8>, Duration)>,
        frames: Vec<(Vec<u8>, Duration)>,
    }

    impl Sent {
        fn new() -> (Output, Sent) {
            let (output, encoded) = mpsc::channel();
            let frames = Vec::new();
            (output, Sent { encoded, frames })
        }

        fn wait_for(&mut self, frames: usize) {
            while self.frames.len() < frames {
                let next = self.encoded.recv_timeout(Duration::from_secs(5));
                self.frames.push(next.unwrap());
            }
        }

        fn data(&mut self) -> Vec<Vec<u8>> {
            self.frames.extend(self.encoded.try_iter());
            self.frames.iter().map(|s| s.0.clone()).collect()
        }
    }

    struct FakeBackend(Output, u8);

    impl Backend for FakeBackend {
        fn name(&self) -> &str {
            "fake"
        }
        fn encode(&mut self, p: &Picture, _: Fit, time: Duration, keyframe: bool) -> Result<()> {
            let Picture::Memory(p) = p else {
                return Err(Error::NoGpuInput);
            };
            let shade = p.data.as_ref()[0];
            if shade == 66 {
                return Err(Error::Failed("broken".into()));
            }
            let frame = vec![keyframe as u8, shade, self.1];
            self.0.send((frame, time)).unwrap();
            Ok(())
        }
        fn set_bitrate(&mut self, kbps: u32) -> Result<()> {
            if kbps == 6600 {
                return Err(Error::Failed("refused".into()));
            }
            self.1 = (kbps / 100) as u8;
            Ok(())
        }
        fn gpu(&self) -> Option<Gpu> {
            None
        }
    }

    fn fake(settings: &Settings, _: Option<&Gpu>, output: Output) -> Result<Box<dyn Backend>> {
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

    fn worker() -> (Sent, Worker) {
        let (output, sent) = Sent::new();
        let worker = Worker {
            shared: Arc::default(),
            settings: settings(),
            open: fake,
            backend: fake(&settings(), None, output.clone()).unwrap(),
            gpu: None,
            output,
            schedule: Schedule::new(settings().fps),
        };
        (sent, worker)
    }

    fn picture(shade: u8, ms: u64) -> Option<(Picture, Duration)> {
        let data = [shade; 16 * 16 * 4];
        let picture = Frame::new(&data, 16, 16, Format::Bgra).to_picture((64, 64), Fit::Whole);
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
        let (mut sent, mut w) = worker();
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
        fn encode(&mut self, _: &Picture, _: Fit, time: Duration, _: bool) -> Result<()> {
            match &self.0 {
                Some(e) if time >= Duration::from_millis(100) => Err(e.clone()),
                _ => Ok(()),
            }
        }
        fn set_bitrate(&mut self, _: u32) -> Result<()> {
            Ok(())
        }
        fn gpu(&self) -> Option<Gpu> {
            None
        }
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
        let not_h264 = prove(&|output| fake(&settings(), None, output));
        assert_eq!(not_h264, Err(failed("output is not Annex B H.264")));
        let h264 = prove(&|output| {
            let frame = vec![0, 0, 0, 1, 0x67];
            output.send((frame, Duration::ZERO)).unwrap();
            Ok(Box::new(Silent(None)))
        });
        assert_eq!(h264, Ok(()));
    }

    #[test]
    fn restarts_with_a_keyframe_after_a_failure() {
        let (mut sent, mut w) = worker();
        for shade in [1, 66, 2, 3] {
            w.step(new(shade, 0), Instant::now()).unwrap();
        }
        assert_eq!(sent.data(), [[1, 1, 60], [1, 2, 60], [0, 3, 60]]);
    }

    #[test]
    fn restarts_if_the_bitrate_cannot_be_changed() {
        let (mut sent, mut w) = worker();
        w.step(new(1, 0), Instant::now()).unwrap();
        w.step(new(2, 33), Instant::now()).unwrap();
        let change = Work {
            bitrate: Some(6600),
            ..new(3, 66)
        };
        w.step(change, Instant::now()).unwrap();
        assert_eq!(sent.data(), [[1, 1, 60], [0, 2, 60], [1, 3, 66]]);
    }

    #[test]
    fn stops_when_the_encoder_cannot_restart() {
        let (_, mut w) = worker();
        w.open = |_, _, _| Err(Error::NoEncoder("gone".into()));
        let result = w.step(new(66, 0), Instant::now());
        assert_eq!(result, Err(Error::NoEncoder("gone".into())));
    }

    fn shown_last(pictures: [(u8, u64); 2]) -> u8 {
        let (mut encoder, _control, encoded) = start_with(settings(), fake).unwrap();
        let start = Instant::now();
        for (shade, ms) in pictures {
            let data = [shade; 16 * 16 * 4];
            let frame = Frame::new(&data, 16, 16, Format::Bgra);
            let time = start + Duration::from_millis(ms);
            encoder.push(&frame, time).unwrap();
            std::thread::sleep(Duration::from_millis(8));
        }
        let last = encoded.take(4).last().unwrap();
        last.0[1]
    }

    #[test]
    fn shows_the_last_of_two_quick_pictures() {
        assert_eq!(shown_last([(1, 0), (2, 8)]), 2);
    }

    #[test]
    fn shows_a_new_picture_with_an_older_time() {
        assert_eq!(shown_last([(1, 500), (2, 100)]), 2);
    }

    #[test]
    fn keeps_to_the_maximum_frame_rate() {
        let (mut encoder, _control, encoded) = start_with(settings(), fake).unwrap();
        let data = [1; 16 * 16 * 4];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            let frame = Frame::new(&data, 16, 16, Format::Bgra);
            encoder.push(&frame, Instant::now()).unwrap();
            std::thread::sleep(Duration::from_millis(3));
        }
        drop(encoder);
        let count = encoded.count();
        assert!((10..=20).contains(&count), "{count}");
    }

    #[test]
    fn its_thread_wakes_for_frames_changes_and_repeats() {
        let (mut e, control, mut encoded) = start_with(settings(), fake).unwrap();
        assert_eq!(e.name(), "fake");
        let data = [1; 16 * 16 * 4];
        let time = Instant::now();
        e.push(&Frame::new(&data, 16, 16, Format::Bgra), time)
            .unwrap();
        assert_eq!(encoded.next(), Some((vec![1, 1, 60], time)));
        control.request_keyframe();
        assert_eq!(encoded.next().unwrap().0, [1, 1, 60]);
        let repeated = encoded.next().unwrap();
        assert_eq!(repeated.0, [0, 1, 60]);
        assert!(repeated.1 >= time + Duration::from_millis(200));
        drop(e);
        assert_eq!(encoded.next(), None);
    }

    #[test]
    #[ignore]
    fn encodes_on_real_hardware() {
        let _hardware = crate::hardware();
        let (output, mut sent) = Sent::new();
        let settings = Settings {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: 4000,
            keyframe_every: 300,
        };
        let mut e = platform::open(&settings, None, output).unwrap();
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
                .to_picture((1280, 720), Fit::Whole)
                .unwrap();
            e.encode(
                &p,
                Fit::Whole,
                Duration::from_millis(33 * i),
                i == 0 || i == 45,
            )
            .unwrap();
            sent.wait_for((i as usize).saturating_sub(MAX_LAG));
        }
        sent.wait_for(60);
        drop(e);
        let got = sent.frames;
        if let Some(file) = std::env::var_os("UNDERPLAY_DUMP") {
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
        let _hardware = crate::hardware();
        let (output, mut sent) = Sent::new();
        let settings = Settings {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: 300,
        };
        let mut e = platform::open(&settings, None, output).unwrap();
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
                frame.to_picture((1280, 720), Fit::Whole).unwrap()
            })
            .collect();
        for i in 0..120 {
            if i == 40 {
                e.set_bitrate(1500).unwrap();
            }
            let time = Duration::from_millis(33 * i as u64);
            e.encode(&noise[i % 4], Fit::Whole, time, i == 0).unwrap();
            sent.wait_for(i.saturating_sub(MAX_LAG));
        }
        sent.wait_for(120);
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
