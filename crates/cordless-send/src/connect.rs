use std::sync::{mpsc, Arc};
use std::time::Duration;

use cordless_storage::{Directory, Memory, Storage};
use tokio_util::sync::CancellationToken;

use crate::engine::connect::{Connector, Step};
use crate::engine::Engine;
use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Receiver;
use crate::session::{channel, Session, Sound, Video};
use crate::system::random::SystemRandom;
use crate::types::Code;

/// Session options.
#[derive(Clone)]
pub struct Options {
    /// Sender name shown by the receiver.
    pub name: String,
    /// Keeps the keys of paired receivers, including a private key, as `pairings`.
    ///
    /// Default: [`Directory::for_app("cordless")`](cordless_storage::Directory::for_app).
    pub storage: Arc<dyn Storage>,
    /// Enables [`Sound::send`].
    pub sound: bool,
    /// Receiver volume at the start, from -30 to 0 dB. `None` changes it only if the
    /// receiver does not report a usable one.
    pub volume_db: Option<f64>,
    /// Initial and maximum video bitrate.
    pub bitrate_kbps: u32,
    /// Time to keep reconnecting after a lost connection. Zero ends the session.
    pub reconnect_for: Duration,
    /// Cancels [`connect`], or ends the session like dropping [`Session`].
    pub cancel: CancellationToken,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            name: "Cordless".into(),
            storage: match Directory::for_app("cordless") {
                Some(directory) => Arc::new(directory),
                None => Arc::new(Memory::default()),
            },
            sound: true,
            volume_db: None,
            bitrate_kbps: 6000,
            reconnect_for: Duration::from_secs(60),
            cancel: CancellationToken::new(),
        }
    }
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
) -> Result<(Session, Video, Sound)> {
    let connector = Connector::new(
        receiver.target.clone(),
        options.name,
        options.sound,
        options.volume_db.map(|v| v.clamp(-30.0, 0.0)),
        options.storage,
        Box::new(SystemRandom),
    )?;
    let (parts, front, inbox) = channel(&options.cancel);
    let engine = Engine {
        connector,
        bitrate_kbps: options.bitrate_kbps,
        reconnect_for: options.reconnect_for,
        inbox,
        front,
    };
    let (steps, inbox) = mpsc::channel();
    let thread = engine.start(steps)?;
    for step in inbox {
        match step {
            Step::AwaitingApproval => prompts.awaiting_approval(),
            Step::Code(code, answer) => {
                let _ = answer.send(prompts.enter_code(code));
            }
            Step::Done(format) => {
                return Ok(parts.open(format?, options.sound, Some(thread)));
            }
        }
    }
    Err(Error::new(ErrorKind::Other, "connection thread panicked"))
}
