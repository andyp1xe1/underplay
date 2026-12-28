use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use crate::engine::connect::{Connector, Step, RETRY};
use crate::engine::{Engine, LIMITS};
use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Receiver;
use crate::session::Session;
use crate::sound::SoundFormat;
use crate::system::config_dir;
use crate::system::random::SystemRandom;
use crate::system::storage::Storage;

const QUEUE: usize = 64;

/// Session options.
#[derive(Debug, Clone)]
pub struct Options {
    /// Sender name reported to the receiver.
    pub name: String,
    /// Directory for pairing credentials. `None` keeps them in memory only.
    ///
    /// Default: `cordless` in the user's configuration directory.
    pub pairings: Option<PathBuf>,
    /// Format passed to [`Session::send_sound`]. `None` disables audio.
    pub sound: Option<SoundFormat>,
    /// Initial and maximum video bitrate.
    pub bitrate_kbps: u32,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            name: "Cordless".into(),
            pairings: config_dir().map(|d| d.join("cordless")),
            sound: Some(SoundFormat::default()),
            bitrate_kbps: 6000,
        }
    }
}

/// Credential requested by a receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// PIN currently shown on the receiver.
    Pin,
    /// Configured AirPlay password.
    Password,
}

/// User interaction during [`connect`]. Called on the thread that called it.
pub trait Prompts {
    /// The receiver accepted the connection but has not answered for 1.5 s.
    ///
    /// Usually it is waiting for the user to accept the session. macOS rejects
    /// it after 15 s.
    fn awaiting_approval(&mut self);

    /// Returns the requested code, or `None` to cancel.
    fn enter_code(&mut self, code: Code) -> Option<String>;
}

/// Connects to a receiver, pairing first if required.
///
/// Blocks until the receiver is ready for video.
///
/// # Errors
///
/// See [`ErrorKind`]. [`ErrorKind::NotAccepted`], [`ErrorKind::WrongCode`] and
/// [`ErrorKind::Unreachable`] can be retried.
pub fn connect(
    receiver: &Receiver,
    options: Options,
    prompts: &mut dyn Prompts,
) -> Result<Session> {
    if let Some(s) = options.sound.filter(|s| !s.is_valid()) {
        let message = format!("unsupported sound format: {s:?}");
        return Err(Error::new(ErrorKind::InvalidInput, message));
    }
    let connector = Connector {
        target: receiver.target.clone(),
        name: options.name,
        sound: options.sound.is_some(),
        storage: match options.pairings {
            Some(directory) => Storage::Directory(directory),
            None => Storage::Memory(Arc::default()),
        },
        random: Box::new(SystemRandom),
        retry: RETRY,
    };
    let (queue, inbox) = tokio::sync::mpsc::channel(QUEUE);
    let engine = Engine {
        connector,
        sound: options.sound,
        bitrate_kbps: options.bitrate_kbps,
        inbox,
        front: Arc::default(),
        limits: LIMITS,
    };
    run(engine, queue, prompts)
}

pub(crate) fn run(
    engine: Engine,
    queue: tokio::sync::mpsc::Sender<crate::engine::media::Item>,
    prompts: &mut dyn Prompts,
) -> Result<Session> {
    let (front, sound) = (engine.front.clone(), engine.sound);
    let (steps, inbox) = mpsc::channel();
    let thread = engine.start(steps)?;
    for step in inbox {
        match step {
            Step::AwaitingApproval => prompts.awaiting_approval(),
            Step::Code(code, answer) => {
                let text = prompts.enter_code(code).filter(|t| !t.trim().is_empty());
                let _ = answer.send(text);
            }
            Step::Done(result) => {
                return Ok(Session::new(front, queue, thread, result?, sound));
            }
        }
    }
    Err(Error::new(ErrorKind::Other, "connection thread panicked"))
}
