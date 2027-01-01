use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver as Queue, Sender};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use underplay_encode::{start, Control, Encoded, Encoder, Fit, Format, Frame, Gpu};
use underplay_send::{
    connect, CancellationToken, Event, Memory, Receiver, Session, StopReason, Storage, Video,
};
use underplay_source::{self as source, OpenScreen, OpenSpeaker, Pictures, ScreenOptions, Sound};

use crate::app::{App, Heard};
use crate::plan::{Action, Finish, Plan};
use crate::{End, Error, Kind, Result, Source, Speaker, Step};

const PERMISSION: &str = "screen";
// The speaker is not heard for this long after sound of the application.
const APP_SOUND_LASTS: Duration = Duration::from_millis(500);

/// Options of [`show()`]. The defaults suit almost every receiver and source.
#[derive(Clone)]
pub struct Options {
    /// Name of this computer, shown by the receiver.
    pub name: String,
    /// Keeps the keys of paired receivers as `pairings`, including a private key, and the desktop's
    /// permission for a virtual screen as `screen`.
    ///
    /// Default: [`Memory`], so the receiver and the desktop may ask again in every process. Use
    /// [`Directory::for_app`](crate::Directory::for_app) with the name of the application to save them.
    pub storage: Arc<dyn Storage>,
    /// How a source of another shape than the receiver is fitted. Changed by [`Tv::set_fit`].
    pub fit: Fit,
    /// Shows the mouse pointer. In GNOME, a window's pointer follows only when the window changes.
    /// Changed by [`Tv::set_pointer`].
    pub pointer: bool,
    /// Where the sound comes from. Changed by [`Tv::set_speaker`].
    pub speaker: Speaker,
    /// Time from capture until the receiver plays it, from 50 ms to 2 s. `None` uses what is known to
    /// work. More helps on a bad network, less makes gaps in the sound more likely.
    pub delay: Option<Duration>,
    /// How long a lost connection is tried again.
    pub reconnect_for: Duration,
    /// Initial and maximum video bitrate.
    pub bitrate_kbps: u32,
    /// Maximum width and height of the video in pixels. It is not larger than the receiver's screen.
    pub max_size: (u32, u32),
    /// Maximum frame rate of the video, up to 60.
    pub max_fps: u32,
    /// Ends the show, like dropping [`Tv`].
    pub cancel: CancellationToken,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            name: "Underplay".into(),
            storage: Arc::new(Memory::default()),
            fit: Fit::Whole,
            pointer: true,
            speaker: Speaker::default(),
            delay: None,
            reconnect_for: Duration::from_secs(60),
            bitrate_kbps: 10_000,
            max_size: (1920, 1080),
            max_fps: 60,
            cancel: CancellationToken::new(),
        }
    }
}

enum Signal {
    Change(Source),
    Fit(Fit),
    Speaker(Speaker),
    Pointer(bool),
    Opened(u32, source::Result<Capture>),
    PicturesEnded(u32, Option<Error>),
    Session(Event),
}

/// Show on a receiver. Dropping it ends the show and waits until the receiver is told.
pub struct Tv {
    signals: Sender<Signal>,
    size: Arc<OnceLock<(u32, u32)>>,
    stopped: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl Tv {
    /// Shows something else, without connecting again. The same kind lets the user choose again.
    ///
    /// If the user has to choose, the old source is shown until then. A virtual screen ends before,
    /// so that it cannot be chosen, and returns if the user refuses. Can be used at any time, also
    /// while the receiver is being connected.
    pub fn change(&self, source: Source) {
        let _ = self.signals.send(Signal::Change(source));
    }

    /// Changes how the source is fitted.
    pub fn set_fit(&self, fit: Fit) {
        let _ = self.signals.send(Signal::Fit(fit));
    }

    /// Changes where the sound comes from. If the new speaker cannot be opened, the old one stays and
    /// [`Step::Problem`] follows.
    pub fn set_speaker(&self, speaker: Speaker) {
        let _ = self.signals.send(Signal::Speaker(speaker));
    }

    /// Shows or hides the mouse pointer. Unless [`supported`](crate::supported) includes
    /// [`Capability::LivePointer`](crate::Capability::LivePointer), this applies to the next source.
    pub fn set_pointer(&self, is_shown: bool) {
        let _ = self.signals.send(Signal::Pointer(is_shown));
    }

    /// Returns the size of the video in pixels. `None` until the receiver is connected.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.size.get().copied()
    }

    /// Ends the show without waiting. [`Step::Ended`] follows.
    pub fn stop(&self) {
        self.stopped.cancel();
    }
}

impl Drop for Tv {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Steps of a show, each when it happens. The last one is [`Step::Ended`].
pub struct Steps(Queue<Step>);

impl Iterator for Steps {
    type Item = Step;

    fn next(&mut self) -> Option<Step> {
        self.0.recv().ok()
    }
}

/// Connects to a receiver and shows `source` on it.
///
/// Returns at once. The receiver becomes a speaker of this computer with its name, unless
/// [`Options::speaker`] is changed.
///
/// # Errors
///
/// If the saved pairings cannot be read. All other errors are a [`Step::Ended`].
pub fn show(receiver: &Receiver, source: Source, options: Options) -> Result<(Tv, Steps)> {
    let stopped = options.cancel.child_token();
    let ended = stopped.child_token();
    let steps = connect(
        receiver,
        underplay_send::Options {
            name: options.name,
            storage: options.storage.clone(),
            delay: options.delay,
            reconnect_for: options.reconnect_for,
            bitrate_kbps: options.bitrate_kbps,
            cancel: ended.clone(),
            ..Default::default()
        },
    )?;
    let (signals, received) = mpsc::channel();
    let (output, shown) = mpsc::channel();
    let size = Arc::new(OnceLock::new());
    let run = Run {
        name: receiver.name(),
        storage: options.storage,
        fit: options.fit,
        pointer: options.pointer,
        speaker: options.speaker,
        max_size: options.max_size,
        max_fps: options.max_fps,
        size: size.clone(),
        stopped: stopped.clone(),
        ended,
        signals: signals.clone(),
        output,
    };
    let thread = spawn(move || run.all(steps, received, source));
    let tv = Tv {
        signals,
        size,
        stopped,
        thread: Some(thread),
    };
    Ok((tv, Steps(shown)))
}

#[allow(clippy::disallowed_methods)]
fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    std::thread::spawn(work)
}

#[allow(clippy::disallowed_methods)]
fn now() -> Instant {
    Instant::now()
}

struct Run {
    name: String,
    storage: Arc<dyn Storage>,
    fit: Fit,
    pointer: bool,
    speaker: Speaker,
    max_size: (u32, u32),
    max_fps: u32,
    size: Arc<OnceLock<(u32, u32)>>,
    stopped: CancellationToken,
    ended: CancellationToken,
    signals: Sender<Signal>,
    output: Sender<Step>,
}

impl Run {
    fn step(&self, step: Step) {
        let _ = self.output.send(step);
    }

    fn all(self, steps: underplay_send::Connecting, signals: Queue<Signal>, source: Source) {
        let output = self.output.clone();
        let (stopped, ended) = (self.stopped.clone(), self.ended.clone());
        let end = self.connected(steps, signals, source);
        ended.cancel();
        let _ = output.send(Step::Ended(match end {
            _ if stopped.is_cancelled() => End::Stopped,
            Err(error) => End::Failed(error),
            Ok(end) => end,
        }));
    }

    fn connected(
        self,
        steps: underplay_send::Connecting,
        signals: Queue<Signal>,
        source: Source,
    ) -> Result<End> {
        for step in steps {
            match step {
                underplay_send::Step::AwaitingApproval => self.step(Step::AwaitingApproval),
                underplay_send::Step::Code(code, answer) => self.step(Step::Code(code, answer)),
                underplay_send::Step::WrongCode => self.step(Step::WrongCode),
                underplay_send::Step::Failed(error) => return Err(error.into()),
                underplay_send::Step::Connected(session, video, sound) => {
                    return self.stream(session, video, sound, signals, source);
                }
                _ => {}
            }
        }
        Ok(End::Stopped)
    }

    fn stream(
        mut self,
        session: Session,
        video: Video,
        sound: underplay_send::Sound,
        signals: Queue<Signal>,
        mut source: Source,
    ) -> Result<End> {
        while let Ok(signal) = signals.try_recv() {
            match signal {
                Signal::Change(newer) => source = newer,
                Signal::Fit(fit) => self.fit = fit,
                Signal::Speaker(speaker) => self.speaker = speaker,
                Signal::Pointer(pointer) => self.pointer = pointer,
                _ => {}
            }
        }
        let format = video.format();
        let size = within((format.width, format.height), self.max_size);
        let fps = format.max_fps.min(self.max_fps.max(1));
        let (encoder, control, encoded) = start(underplay_encode::Options {
            width: size.0,
            height: size.1,
            fps,
            bitrate_kbps: format.bitrate_kbps,
            keyframe_every: format.keyframe_every,
            fit: self.fit,
        })?;
        let _ = self.size.set(size);
        let gpu = encoder.gpu()?;
        let (heard, sounds) = mpsc::channel();
        let ended = self.ended.clone();
        let events = self.signals.clone();
        let settings = control.clone();
        let threads = [
            spawn(move || send(encoded, video)),
            spawn(move || play(sounds, sound)),
            spawn(move || watch(&session, &control, &events)),
        ];
        let speaker = self.speaker;
        let mut stage = Stage {
            run: self,
            gpu,
            size,
            fps,
            heard,
            control: settings,
            plan: Plan::default(),
            encoder: Some(encoder),
            opening: None,
            opened: None,
            refusal: None,
            app: None,
            live: None,
            speaker: None,
        };
        stage.set_speaker(speaker);
        let end = match stage.change(source) {
            Ok(Some(end)) => Ok(end),
            Ok(None) => stage.run(signals),
            Err(error) => Err(error),
        };
        ended.cancel();
        drop(stage);
        for thread in threads {
            let _ = thread.join();
        }
        end
    }

    fn open_speaker(&self, speaker: Speaker) -> source::Result<(OpenSpeaker, Sound)> {
        source::speaker(match speaker {
            Speaker::Virtual => source::Speaker::Virtual(&self.name),
            Speaker::Existing => source::Speaker::Existing,
        })
    }
}

fn send(encoded: Encoded, mut video: Video) {
    for (h264, time) in encoded {
        if video.send(&h264, time).is_err() {
            return;
        }
    }
}

fn listen(sound: Sound, from: Instant, heard: &Sender<Heard>) {
    for pcm in sound.filter(|(_, time)| *time >= from) {
        if heard.send(Heard::Speaker(pcm)).is_err() {
            return;
        }
    }
}

fn play(sounds: Queue<Heard>, mut tv: underplay_send::Sound) {
    let mut app_until = None;
    for sound in sounds {
        let (samples, time) = match sound {
            Heard::App((samples, time)) => {
                app_until = Some(time + APP_SOUND_LASTS);
                (samples, time)
            }
            Heard::Speaker((_, time)) if app_until.is_some_and(|until| time < until) => continue,
            Heard::Speaker(pcm) => pcm,
        };
        if tv.send(&samples, time).is_err() {
            return;
        }
    }
}

fn watch(session: &Session, control: &Control, signals: &Sender<Signal>) {
    while let Some(event) = session.next_event(Duration::MAX) {
        match event {
            Event::Keyframe => control.request_keyframe(),
            Event::Bitrate { kbps } => control.set_bitrate(kbps),
            event => {
                let is_last = matches!(event, Event::Stopped(_));
                let _ = signals.send(Signal::Session(event));
                if is_last {
                    return;
                }
            }
        }
    }
}

type Capture = (OpenScreen, Pictures);

enum Live {
    Capture(OpenScreen, JoinHandle<Encoder>),
    App(App),
}

impl Live {
    fn end(self) -> Option<Encoder> {
        match self {
            Live::App(app) => app.disconnect(),
            Live::Capture(screen, pictures) => {
                drop(screen);
                pictures.join().ok()
            }
        }
    }
}

struct Opening {
    cancel: Option<CancellationToken>,
    thread: Option<JoinHandle<()>>,
}

impl Opening {
    fn finish(mut self) {
        self.cancel = None;
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct ActiveSpeaker {
    kind: Speaker,
    open: Option<OpenSpeaker>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for ActiveSpeaker {
    fn drop(&mut self) {
        drop(self.open.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Stage {
    run: Run,
    gpu: Gpu,
    size: (u32, u32),
    fps: u32,
    heard: Sender<Heard>,
    control: Control,
    plan: Plan,
    encoder: Option<Encoder>,
    opening: Option<Opening>,
    opened: Option<Capture>,
    refusal: Option<source::Error>,
    app: Option<App>,
    live: Option<Live>,
    speaker: Option<ActiveSpeaker>,
}

impl Stage {
    fn set_speaker(&mut self, speaker: Speaker) {
        if self
            .speaker
            .as_ref()
            .is_some_and(|open| open.kind == speaker)
        {
            return;
        }
        match self.run.open_speaker(speaker) {
            Ok((open, sound)) => {
                self.speaker = None;
                let (from, heard) = (now(), self.heard.clone());
                let thread = spawn(move || listen(sound, from, &heard));
                self.speaker = Some(ActiveSpeaker {
                    kind: speaker,
                    open: Some(open),
                    thread: Some(thread),
                });
                self.run.step(Step::Speaker(Some(speaker)));
            }
            Err(error) => {
                self.run.step(Step::Problem(Error::Speaker(error)));
                let active = self.speaker.as_ref().map(|open| open.kind);
                self.run.step(Step::Speaker(active));
            }
        }
    }

    fn set_pointer(&mut self, is_shown: bool) {
        self.run.pointer = is_shown;
        if let Some(Live::Capture(screen, _)) = &self.live {
            screen.set_pointer(is_shown);
        }
    }

    fn change(&mut self, source: Source) -> Result<Option<End>> {
        let kind = source.kind();
        if let Source::App(app) = source {
            self.app = Some(app);
        }
        let actions = self.plan.change(kind);
        self.perform(actions)
    }

    fn run(&mut self, signals: Queue<Signal>) -> Result<End> {
        for signal in signals {
            let actions = match signal {
                Signal::Change(source) => {
                    if let Some(end) = self.change(source)? {
                        return Ok(end);
                    }
                    continue;
                }
                Signal::Fit(fit) => {
                    self.control.set_fit(fit);
                    continue;
                }
                Signal::Speaker(speaker) => {
                    self.set_speaker(speaker);
                    continue;
                }
                Signal::Pointer(is_shown) => {
                    self.set_pointer(is_shown);
                    continue;
                }
                Signal::Opened(id, result) => {
                    let succeeded = result.is_ok();
                    match result {
                        Ok(capture) => self.opened = Some(capture),
                        Err(error) => self.refusal = Some(error),
                    }
                    self.plan.opened(id, succeeded)
                }
                Signal::PicturesEnded(id, error) => match (self.plan.pictures_ended(id), error) {
                    (actions, Some(error)) if !actions.is_empty() => return Err(error),
                    (actions, _) => actions,
                },
                Signal::Session(Event::Reconnecting) => {
                    self.plan.connection_lost();
                    self.run.step(Step::Interrupted);
                    continue;
                }
                Signal::Session(Event::Stopped(reason)) => {
                    return match reason {
                        StopReason::EndedByReceiver => Ok(End::ByReceiver),
                        StopReason::Lost(why) => Err(Error::Lost(why)),
                        _ => Ok(End::Stopped),
                    };
                }
                Signal::Session(Event::Live) => self.plan.connected(),
                Signal::Session(_) => continue,
            };
            if let Some(end) = self.perform(actions)? {
                return Ok(end);
            }
        }
        Ok(End::Stopped)
    }

    fn perform(&mut self, actions: Vec<Action>) -> Result<Option<End>> {
        let mut actions = VecDeque::from(actions);
        while let Some(action) = actions.pop_front() {
            match action {
                Action::CancelOpening => self.opening = None,
                Action::Open(id, kind) => {
                    self.run.step(Step::Opening(kind));
                    match kind.screen(self.size) {
                        Some(screen) => self.open(id, screen),
                        None => actions.extend(self.plan.opened(id, true)),
                    }
                }
                Action::EndCurrent => {
                    if let Some(live) = self.live.take() {
                        self.encoder = live.end();
                    }
                }
                Action::ShowBlack => {
                    if let Some(encoder) = &mut self.encoder {
                        let black = [0; 64 * 36 * 4];
                        encoder.push(&Frame::new(&black, 64, 36, Format::Bgra), now())?;
                    }
                }
                Action::Start(id, kind) => self.start(id, kind)?,
                Action::Discard => {
                    self.opened = None;
                    self.refusal = None;
                }
                Action::Report(kind) => {
                    if let Some(error) = self.refusal.take().filter(is_problem) {
                        self.run.step(Step::Problem(Error::Screen(error)));
                    }
                    self.run.step(Step::Showing(kind));
                }
                Action::Finish(Finish::ByDesktop) => return Ok(Some(End::ByDesktop)),
                Action::Finish(Finish::Refused) => {
                    return match self.refusal.take().filter(is_problem) {
                        Some(error) => Err(Error::Screen(error)),
                        None => Ok(Some(End::Refused)),
                    };
                }
            }
        }
        Ok(None)
    }

    fn open(&mut self, id: u32, screen: source::Screen) {
        let cancel = self.run.ended.child_token();
        let is_virtual = matches!(screen, source::Screen::Virtual { .. });
        let storage = self.run.storage.clone();
        let signals = self.run.signals.clone();
        let mut options = ScreenOptions {
            fps: self.fps,
            pointer: self.run.pointer,
            cancel: cancel.clone(),
            ..ScreenOptions::new(self.gpu.clone())
        };
        let thread = spawn(move || {
            if is_virtual {
                let saved = storage.load(PERMISSION).ok().flatten();
                options.remembered = saved.and_then(|saved| String::from_utf8(saved).ok());
            }
            let result = source::screen(screen, options);
            let permission = result.as_ref().ok().and_then(|open| open.0.remembered());
            if let Some(permission) = permission.filter(|_| is_virtual) {
                if let Err(e) = storage.save(PERMISSION, permission.as_bytes()) {
                    warn!("cannot save the permission: {e}");
                }
            }
            let _ = signals.send(Signal::Opened(id, result));
        });
        self.opening = Some(Opening {
            cancel: Some(cancel),
            thread: Some(thread),
        });
    }

    fn start(&mut self, id: u32, kind: Kind) -> Result<()> {
        if let Some(opening) = self.opening.take() {
            opening.finish();
        }
        let failed = || underplay_encode::Error::Failed("the encoder ended".into());
        let mut encoder = self.encoder.take().ok_or_else(failed)?;
        if kind == Kind::App {
            let app = self.app.take().ok_or(Error::NotShown)?;
            app.connect(encoder, self.heard.clone(), now())?;
            self.live = Some(Live::App(app));
            return Ok(());
        }
        let (screen, pictures) = self.opened.take().ok_or(Error::NotShown)?;
        screen.set_pointer(self.run.pointer);
        let signals = self.run.signals.clone();
        let pictures = spawn(move || {
            let result = pictures.into_iter().try_for_each(|p| encoder.push_gpu(p));
            let _ = signals.send(Signal::PicturesEnded(id, result.err().map(Error::from)));
            encoder
        });
        self.live = Some(Live::Capture(screen, pictures));
        Ok(())
    }
}

fn within((width, height): (u32, u32), most: (u32, u32)) -> (u32, u32) {
    let (width, height) = (width.max(1), height.max(1));
    let across = f64::from(most.0) / f64::from(width);
    let down = f64::from(most.1) / f64::from(height);
    let scale = across.min(down).min(1.0);
    let even = |side: u32| ((f64::from(side) * scale / 2.0).round() as u32).max(1) * 2;
    (even(width), even(height))
}

fn is_problem(error: &source::Error) -> bool {
    !matches!(error, source::Error::Cancelled)
}

#[cfg(test)]
mod tests {
    use underplay_send::{fake::Fake, ErrorKind};

    use super::*;
    use crate::from_app;

    fn show_app(fake: Fake, stops: bool) -> End {
        let black = [0; 64 * 36 * 4];
        let (app, _video, _sound) = from_app(&Frame::new(&black, 64, 36, Format::Bgra));
        let options = Options {
            storage: Arc::new(Memory::default()),
            reconnect_for: Duration::from_secs(3),
            ..Options::default()
        };
        let (tv, steps) = show(&fake.start().unwrap(), Source::App(app), options).unwrap();
        for step in steps {
            match step {
                Step::Showing(_) if stops => tv.stop(),
                Step::Ended(end) => return end,
                _ => {}
            }
        }
        unreachable!("the last step is `Ended`")
    }

    #[test]
    #[ignore = "needs an encoder"]
    fn tells_who_ended_it() {
        assert!(matches!(show_app(Fake::Accepts, true), End::Stopped));
        assert!(matches!(show_app(Fake::Ends, false), End::ByReceiver));
        let end = show_app(Fake::Leaves, false);
        assert!(matches!(end, End::Failed(Error::Lost(_))));
        let end = show_app(Fake::Declines, false);
        let refused = |e: &underplay_send::Error| e.kind() == ErrorKind::NotAccepted;
        assert!(matches!(end, End::Failed(Error::Send(e)) if refused(&e)));
    }

    #[test]
    #[ignore = "needs an encoder and a speaker"]
    fn the_speaker_changes_during_the_show() {
        let black = [0; 64 * 36 * 4];
        let (app, _video, _sound) = from_app(&Frame::new(&black, 64, 36, Format::Bgra));
        let options = Options {
            storage: Arc::new(Memory::default()),
            ..Options::default()
        };
        let receiver = Fake::Accepts.start().unwrap();
        let (tv, steps) = show(&receiver, Source::App(app), options).unwrap();
        for step in steps {
            match step {
                Step::Showing(_) => {
                    for speaker in [Speaker::Existing, Speaker::Existing, Speaker::Virtual] {
                        tv.set_speaker(speaker);
                    }
                    tv.set_pointer(false);
                    let _ = tv
                        .signals
                        .send(Signal::Session(Event::Stopped(StopReason::EndedByReceiver)));
                }
                Step::Problem(error) => panic!("{error}"),
                Step::Ended(end) => return assert_eq!(end, End::ByReceiver),
                _ => {}
            }
        }
    }

    #[test]
    fn a_finished_opening_does_not_end_its_pictures() {
        for finishes in [true, false] {
            let cancel = CancellationToken::new();
            let opening = Opening {
                cancel: Some(cancel.clone()),
                thread: None,
            };
            if finishes {
                opening.finish();
            } else {
                drop(opening);
            }
            assert_eq!(cancel.is_cancelled(), !finishes);
        }
    }

    #[test]
    fn keeps_the_shape_of_the_receiver() {
        let limited = |size| within(size, Options::default().max_size);
        assert_eq!(limited((1920, 1080)), (1920, 1080));
        assert_eq!(limited((3840, 2160)), (1920, 1080));
        assert_eq!(limited((1280, 720)), (1280, 720));
        assert_eq!(limited((3024, 1964)), (1662, 1080));
        assert_eq!(limited((1080, 1920)), (608, 1080));
    }
}
