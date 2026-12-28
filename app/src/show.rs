use std::sync::mpsc::{self, Receiver as Queue, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use cordless_encode::{start, Encoded, Encoder};
use cordless_send::{
    connect, CancellationToken, Code, Connecting, ErrorKind, Event, Receiver, Session, StopReason,
    Video,
};
use cordless_source::{
    self as source, Gpu, OpenScreen, Pictures, Screen, ScreenOptions, Sound, Speaker,
};
use cordless_storage::{Directory, Storage};

type Result<T> = std::result::Result<T, Problem>;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Waiting,
    Code(Code),
    Choosing,
    Showing,
    Interrupted,
    Ended(Option<Problem>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem(pub String);

pub struct Show {
    cancel: CancellationToken,
    codes: Option<Sender<String>>,
    thread: Option<JoinHandle<()>>,
}

impl Show {
    #[allow(clippy::disallowed_methods)]
    pub fn start(receiver: Receiver, what: What, step: impl Fn(Step) + Send + 'static) -> Show {
        let cancel = CancellationToken::new();
        let (codes, entered) = mpsc::channel();
        let cancelled = cancel.clone();
        let thread = std::thread::spawn(move || {
            let result = run(&receiver, what, &cancelled, entered, &step);
            let is_cancelled = cancelled.is_cancelled();
            step(Step::Ended(result.err().filter(|_| !is_cancelled)));
        });
        Show {
            cancel,
            codes: Some(codes),
            thread: Some(thread),
        }
    }

    pub fn enter(&self, code: String) {
        if let Some(codes) = &self.codes {
            let _ = codes.send(code);
        }
    }

    pub fn stop(&mut self) {
        self.codes = None;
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

fn wait(
    steps: Connecting,
    entered: &Queue<String>,
    step: &impl Fn(Step),
) -> Result<(Session, Video, cordless_send::Sound)> {
    for next in steps {
        match next {
            cordless_send::Step::AwaitingApproval => step(Step::Waiting),
            cordless_send::Step::Code(code, answer) => {
                step(Step::Code(code));
                if let Ok(code) = entered.recv() {
                    answer.send(code);
                }
            }
            cordless_send::Step::Connected(session, video, sound) => {
                return Ok((session, video, sound));
            }
            cordless_send::Step::Failed(error) => return Err(error.into()),
            _ => {}
        }
    }
    Err(Problem("The connection ended".into()))
}

fn run(
    receiver: &Receiver,
    what: What,
    cancel: &CancellationToken,
    entered: Queue<String>,
    step: &(impl Fn(Step) + Send),
) -> Result<()> {
    let options = cordless_send::Options {
        bitrate_kbps: BITRATE_KBPS,
        cancel: cancel.clone(),
        ..Default::default()
    };
    let steps = connect(receiver, options)?;
    let (session, video, tv_sound) = wait(steps, &entered, step)?;
    let format = video.format();
    let (width, height) = (format.width.min(MAX_WIDTH), format.height.min(MAX_HEIGHT));
    let fps = format.max_fps.min(MAX_FPS);
    let (encoder, control, encoded) = start(cordless_encode::Options {
        width,
        height,
        fps,
        bitrate_kbps: format.bitrate_kbps,
        keyframe_every: format.keyframe_every,
    })?;
    step(Step::Choosing);
    let kind = match what {
        What::SecondScreen => Screen::Virtual { width, height },
        What::ThisScreen => Screen::Existing,
        What::Window => Screen::Window,
    };
    let (screen, pictures) = open_screen(kind, fps, encoder.gpu()?, cancel)?;
    let name = receiver.name();
    let speaker = match what {
        What::SecondScreen => Speaker::Virtual(&name),
        What::ThisScreen | What::Window => Speaker::Existing,
    };
    let (speaker, sound) = source::speaker(speaker)?;
    step(Step::Showing);

    std::thread::scope(|threads| {
        threads.spawn(|| {
            let _end = cancel.clone().drop_guard();
            encode(pictures, encoder);
        });
        threads.spawn(|| send(encoded, video));
        threads.spawn(|| play(sound, tv_sound));
        let mut result = Ok(());
        while let Some(event) = session.next_event(Duration::MAX) {
            match event {
                Event::Live => step(Step::Showing),
                Event::Reconnecting => step(Step::Interrupted),
                Event::Keyframe => control.request_keyframe(),
                Event::Bitrate { kbps } => control.set_bitrate(kbps),
                Event::Stopped(reason) => {
                    result = ended(reason);
                    break;
                }
                _ => {}
            }
        }
        drop((screen, speaker));
        result
    })
}

fn ended(reason: StopReason) -> Result<()> {
    match reason {
        StopReason::Lost(_) => Err(Problem("The connection was lost".into())),
        _ => Ok(()),
    }
}

fn open_screen(
    kind: Screen,
    fps: u32,
    gpu: Gpu,
    cancel: &CancellationToken,
) -> Result<(OpenScreen, Pictures)> {
    let is_virtual = matches!(kind, Screen::Virtual { .. });
    let storage = Directory::for_app("cordless").filter(|_| is_virtual);
    let saved = storage
        .as_ref()
        .and_then(|s| s.load("screen").ok().flatten());
    let options = ScreenOptions {
        fps,
        remembered: saved.and_then(|saved| String::from_utf8(saved).ok()),
        cancel: cancel.clone(),
        ..ScreenOptions::new(gpu)
    };
    let (screen, pictures) = source::screen(kind, options)?;
    if let (Some(storage), Some(permission)) = (storage, screen.remembered()) {
        let _ = storage.save("screen", permission.as_bytes());
    }
    Ok((screen, pictures))
}

fn encode(pictures: Pictures, mut encoder: Encoder) {
    for picture in pictures {
        if encoder.push_gpu(picture).is_err() {
            return;
        }
    }
}

fn send(encoded: Encoded, mut video: Video) {
    for (h264, time) in encoded {
        if video.send(&h264, time).is_err() {
            return;
        }
    }
}

fn play(sound: Sound, mut tv: cordless_send::Sound) {
    for (samples, time) in sound {
        if tv.send(&samples, time).is_err() {
            return;
        }
    }
}

impl From<cordless_send::Error> for Problem {
    fn from(e: cordless_send::Error) -> Problem {
        Problem(match e.kind() {
            ErrorKind::NotAccepted => "Not accepted. Try again".into(),
            ErrorKind::WrongCode => "Wrong code. Try again".into(),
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

    const LIMIT: Duration = Duration::from_secs(20);

    fn steps(address: &str) -> (Show, Queue<Step>) {
        let (output, steps) = mpsc::channel();
        let receiver = Receiver::at(address).expect("a valid address");
        let step = move |step| drop(output.send(step));
        (Show::start(receiver, What::SecondScreen, step), steps)
    }

    #[test]
    fn says_that_a_receiver_does_not_answer() {
        let (_show, steps) = steps("127.0.0.1:1");
        let last = steps.into_iter().last();
        let problem = Problem("Does not answer".into());
        assert_eq!(last, Some(Step::Ended(Some(problem))));
    }

    #[test]
    fn a_stopped_show_ends_without_a_problem() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let address = silent.local_addr().expect("an address").to_string();
        let (mut show, steps) = steps(&address);
        show.stop();
        let ended = std::iter::from_fn(|| steps.recv_timeout(LIMIT).ok());
        assert_eq!(ended.last(), Some(Step::Ended(None)));
    }

    #[test]
    fn dropping_a_show_waits_for_its_end() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let address = silent.local_addr().expect("an address").to_string();
        let (show, steps) = steps(&address);
        drop(show);
        assert_eq!(steps.try_iter().last(), Some(Step::Ended(None)));
    }
}
