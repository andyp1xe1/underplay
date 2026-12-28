use std::sync::mpsc::{self, Receiver as Queue, Sender};
use std::thread::{spawn, JoinHandle};
use std::time::Duration;

use cordless_encode::{start, Control, Encoded, Encoder};
use cordless_send::{
    connect, Answer, CancellationToken, Code, Connecting, ErrorKind, Event, Receiver, Session,
    StopReason, Video, VideoFormat,
};
use cordless_source::{
    self as source, Gpu, OpenScreen, OpenSpeaker, Pictures, Screen, ScreenOptions, Sound, Speaker,
};
use cordless_storage::{Directory, Storage};

type Result<T> = std::result::Result<T, Problem>;
type TvSound = cordless_send::Sound;

const MAX_WIDTH: u32 = 1920;
const MAX_HEIGHT: u32 = 1080;
const MAX_FPS: u32 = 60;
const BITRATE_KBPS: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    SecondScreen,
    ThisScreen,
    Window,
}

pub enum Step {
    Waiting,
    Code(Code, Answer),
    Choosing,
    Showing(What),
    Interrupted,
    Ended(Option<Problem>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem(pub String);

enum Signal {
    Show(What),
    Opened(u32, Result<(OpenScreen, Pictures)>),
    PicturesEnded(u32),
    Session(Event),
}

pub struct Show {
    cancel: CancellationToken,
    signals: Sender<Signal>,
    thread: Option<JoinHandle<()>>,
}

impl Show {
    #[allow(clippy::disallowed_methods)]
    pub fn start(receiver: Receiver, what: What, step: impl Fn(Step) + Send + 'static) -> Show {
        let cancel = CancellationToken::new();
        let (signals, received) = mpsc::channel();
        let _ = signals.send(Signal::Show(what));
        let (cancelled, sender) = (cancel.clone(), signals.clone());
        let thread = spawn(move || {
            let result = run(&receiver, &cancelled, sender, received, &step);
            let is_cancelled = cancelled.is_cancelled();
            step(Step::Ended(result.err().filter(|_| !is_cancelled)));
        });
        Show {
            cancel,
            signals,
            thread: Some(thread),
        }
    }

    pub fn change(&self, what: What) {
        let _ = self.signals.send(Signal::Show(what));
    }

    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

impl Drop for Show {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    receiver: &Receiver,
    cancel: &CancellationToken,
    sender: Sender<Signal>,
    signals: Queue<Signal>,
    step: &impl Fn(Step),
) -> Result<()> {
    let options = cordless_send::Options {
        bitrate_kbps: BITRATE_KBPS,
        cancel: cancel.clone(),
        ..Default::default()
    };
    let (session, video, sound) = wait(connect(receiver, options)?, step)?;
    let output = Output::of(video.format());
    let (encoder, control, encoded) = start(output.encoder_options(video.format()))?;
    let source = Source {
        name: receiver.name(),
        output,
        gpu: encoder.gpu()?,
        cancel: cancel.clone(),
        sender: sender.clone(),
    };
    let sending = start_thread(move || send(encoded, video));
    let watching = start_thread(move || watch(&session, &control, &sender));
    let stage = Stage {
        source,
        current: None,
        idle: Some((encoder, sound)),
        opening: None,
        opened: 0,
    };
    let result = stage.run(signals, step);
    cancel.cancel();
    for thread in [sending, watching] {
        let _ = thread.join();
    }
    result
}

#[allow(clippy::disallowed_methods)]
fn start_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    spawn(work)
}

fn wait(steps: Connecting, step: &impl Fn(Step)) -> Result<(Session, Video, TvSound)> {
    for next in steps {
        match next {
            cordless_send::Step::AwaitingApproval => step(Step::Waiting),
            cordless_send::Step::Code(code, answer) => step(Step::Code(code, answer)),
            cordless_send::Step::Connected(session, video, sound) => {
                return Ok((session, video, sound));
            }
            cordless_send::Step::Failed(error) => return Err(error.into()),
            _ => {}
        }
    }
    Err(Problem("The connection ended".into()))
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

#[derive(Clone, Copy)]
struct Output {
    width: u32,
    height: u32,
    fps: u32,
}

impl Output {
    fn of(format: VideoFormat) -> Output {
        Output {
            width: format.width.min(MAX_WIDTH),
            height: format.height.min(MAX_HEIGHT),
            fps: format.max_fps.min(MAX_FPS),
        }
    }

    fn encoder_options(self, format: VideoFormat) -> cordless_encode::Options {
        cordless_encode::Options {
            width: self.width,
            height: self.height,
            fps: self.fps,
            bitrate_kbps: format.bitrate_kbps,
            keyframe_every: format.keyframe_every,
        }
    }
}

struct Source {
    name: String,
    output: Output,
    gpu: Gpu,
    cancel: CancellationToken,
    sender: Sender<Signal>,
}

struct Opening {
    id: u32,
    what: What,
    cancel: CancellationToken,
}

struct Live {
    id: u32,
    what: What,
    screen: OpenScreen,
    speaker: OpenSpeaker,
    pictures: JoinHandle<Encoder>,
    sound: JoinHandle<TvSound>,
}

struct Stage {
    source: Source,
    current: Option<Live>,
    idle: Option<(Encoder, TvSound)>,
    opening: Option<Opening>,
    opened: u32,
}

impl Stage {
    fn run(mut self, signals: Queue<Signal>, step: &impl Fn(Step)) -> Result<()> {
        for signal in signals {
            match signal {
                Signal::Show(what) => self.open(what, step),
                Signal::Opened(id, result) => {
                    let opening = self.opening.take_if(|opening| opening.id == id);
                    if let Some(opening) = opening {
                        self.opened(opening, result, step)?;
                    }
                }
                Signal::PicturesEnded(id) => {
                    if self.current.as_ref().is_some_and(|live| live.id == id) {
                        return Ok(());
                    }
                }
                Signal::Session(Event::Reconnecting) => step(Step::Interrupted),
                Signal::Session(Event::Stopped(reason)) => return ended(reason),
                Signal::Session(_) => {
                    if let Some(live) = &self.current {
                        step(Step::Showing(live.what));
                    }
                }
            }
        }
        Ok(())
    }

    fn open(&mut self, what: What, step: &impl Fn(Step)) {
        if let Some(opening) = self.opening.take() {
            opening.cancel.cancel();
        }
        if self.current.as_ref().is_some_and(|live| live.what == what) {
            return step(Step::Showing(what));
        }
        self.opened += 1;
        let (id, cancel) = (self.opened, self.source.cancel.child_token());
        let Output { width, height, fps } = self.source.output;
        let kind = match what {
            What::SecondScreen => Screen::Virtual { width, height },
            What::ThisScreen => Screen::Existing,
            What::Window => Screen::Window,
        };
        self.opening = Some(Opening {
            id,
            what,
            cancel: cancel.clone(),
        });
        step(Step::Choosing);
        let (gpu, sender) = (self.source.gpu.clone(), self.source.sender.clone());
        start_thread(move || {
            let result = open_screen(kind, fps, gpu, cancel);
            let _ = sender.send(Signal::Opened(id, result));
        });
    }

    fn opened(
        &mut self,
        Opening { id, what, .. }: Opening,
        result: Result<(OpenScreen, Pictures)>,
        step: &impl Fn(Step),
    ) -> Result<()> {
        let (screen, pictures) = match (result, &self.current) {
            (Ok(opened), _) => opened,
            (Err(problem), None) => return Err(problem),
            (Err(_), Some(live)) => {
                step(Step::Showing(live.what));
                return Ok(());
            }
        };
        if let Some(live) = self.current.take() {
            self.idle = live.end();
        }
        let lost = || Problem("The encoder stopped".into());
        let (encoder, tv) = self.idle.take().ok_or_else(lost)?;
        let speaker = match what {
            What::SecondScreen => Speaker::Virtual(&self.source.name),
            What::ThisScreen | What::Window => Speaker::Existing,
        };
        let (speaker, sound) = source::speaker(speaker)?;
        let sender = self.source.sender.clone();
        self.current = Some(Live {
            id,
            what,
            screen,
            speaker,
            pictures: start_thread(move || {
                let encoder = encode(pictures, encoder);
                let _ = sender.send(Signal::PicturesEnded(id));
                encoder
            }),
            sound: start_thread(move || play(sound, tv)),
        });
        step(Step::Showing(what));
        Ok(())
    }
}

impl Live {
    fn end(self) -> Option<(Encoder, TvSound)> {
        drop((self.screen, self.speaker));
        let encoder = self.pictures.join().ok()?;
        Some((encoder, self.sound.join().ok()?))
    }
}

fn ended(reason: StopReason) -> Result<()> {
    match reason {
        StopReason::EndedByReceiver => Err(Problem("Ended on the TV".into())),
        StopReason::Lost(_) => Err(Problem("The connection was lost".into())),
        _ => Ok(()),
    }
}

fn open_screen(
    kind: Screen,
    fps: u32,
    gpu: Gpu,
    cancel: CancellationToken,
) -> Result<(OpenScreen, Pictures)> {
    let is_virtual = matches!(kind, Screen::Virtual { .. });
    let storage = Directory::for_app("cordless").filter(|_| is_virtual);
    let saved = storage
        .as_ref()
        .and_then(|s| s.load("screen").ok().flatten());
    let options = ScreenOptions {
        fps,
        remembered: saved.and_then(|saved| String::from_utf8(saved).ok()),
        cancel,
        ..ScreenOptions::new(gpu)
    };
    let (screen, pictures) = source::screen(kind, options)?;
    if let (Some(storage), Some(permission)) = (storage, screen.remembered()) {
        let _ = storage.save("screen", permission.as_bytes());
    }
    Ok((screen, pictures))
}

fn encode(pictures: Pictures, mut encoder: Encoder) -> Encoder {
    for picture in pictures {
        if encoder.push_gpu(picture).is_err() {
            break;
        }
    }
    encoder
}

fn send(encoded: Encoded, mut video: Video) {
    for (h264, time) in encoded {
        if video.send(&h264, time).is_err() {
            return;
        }
    }
}

fn play(sound: Sound, mut tv: TvSound) -> TvSound {
    for (samples, time) in sound {
        if tv.send(&samples, time).is_err() {
            break;
        }
    }
    tv
}

impl From<cordless_send::Error> for Problem {
    fn from(e: cordless_send::Error) -> Problem {
        Problem(match e.kind() {
            ErrorKind::NotAccepted => "Not accepted".into(),
            ErrorKind::WrongCode => "Wrong code".into(),
            ErrorKind::Unreachable | ErrorKind::NotFound => "Does not answer".into(),
            ErrorKind::NotAllowed => "Does not allow this computer".into(),
            ErrorKind::HomeMembersOnly => "Allows only members of its Apple Home".into(),
            ErrorKind::OwnerOnly => "Allows only its own user".into(),
            _ => e.to_string(),
        })
    }
}

impl From<cordless_encode::Error> for Problem {
    fn from(e: cordless_encode::Error) -> Problem {
        Problem(e.to_string())
    }
}

impl From<source::Error> for Problem {
    fn from(e: source::Error) -> Problem {
        Problem(match e {
            source::Error::Cancelled => "Nothing was chosen".into(),
            e => e.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(address: &str) -> (Show, Queue<Step>) {
        let (output, steps) = mpsc::channel();
        let receiver = Receiver::at(address).expect("a valid address");
        let step = move |step| drop(output.send(step));
        (Show::start(receiver, What::SecondScreen, step), steps)
    }

    fn silent() -> (std::net::TcpListener, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let address = listener.local_addr().expect("an address").to_string();
        (listener, address)
    }

    #[test]
    fn says_that_a_receiver_does_not_answer() {
        let (_show, steps) = steps("127.0.0.1:1");
        let Some(Step::Ended(Some(problem))) = steps.into_iter().last() else {
            panic!("no problem");
        };
        assert_eq!(problem, Problem("Does not answer".into()));
    }

    #[test]
    fn a_stopped_show_ends_without_a_problem() {
        let (_listener, address) = silent();
        let (show, steps) = steps(&address);
        show.stop();
        assert!(matches!(steps.iter().last(), Some(Step::Ended(None))));
    }

    #[test]
    fn dropping_a_show_waits_for_its_end() {
        let (_listener, address) = silent();
        let (show, steps) = steps(&address);
        drop(show);
        assert!(matches!(steps.try_iter().last(), Some(Step::Ended(None))));
    }
}
