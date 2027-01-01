use std::fmt::Debug;
use std::ops::RangeInclusive;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio_util::sync::{CancellationToken, DropGuard};
use underplay_storage::{Memory, Storage};

use crate::engine::connect::{self as pairings, Connector, Progress};
use crate::engine::{Engine, BITRATES_KBPS};
use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Receiver;
use crate::session::{channel, Parts, Session, Sound, Video};
use crate::system::random::SystemRandom;
use crate::types::Code;

const VOLUMES_DB: RangeInclusive<f64> = -30.0..=0.0;
const DELAYS: RangeInclusive<Duration> = Duration::from_millis(50)..=Duration::from_secs(2);

/// Session options. Values outside the limits are changed to the nearest possible one.
#[derive(Clone)]
pub struct Options {
    /// Sender name shown by the receiver.
    pub name: String,
    /// Keeps the keys of paired receivers, including a private key, as `pairings`.
    ///
    /// Default: [`Memory`], so the receiver may ask for a code or permission in every process. Use
    /// [`Directory::for_app`](crate::Directory::for_app) with the name of the application to save them.
    pub storage: Arc<dyn Storage>,
    /// Enables [`Sound::send`].
    pub sound: bool,
    /// Receiver volume at the start, from -30 to 0 dB. `None` changes it only if the
    /// receiver does not report a usable one.
    pub volume_db: Option<f64>,
    /// Time from capture until the receiver plays it, from 50 ms to 2 s. `None` uses what is known to
    /// work: 170 ms, or 300 ms on LG TVs.
    ///
    /// Less makes gaps in the sound more likely, more helps on a bad network.
    pub delay: Option<Duration>,
    /// Initial and maximum video bitrate, from 500 to 25000.
    pub bitrate_kbps: u32,
    /// Time to keep reconnecting after a lost connection. Zero ends the session.
    pub reconnect_for: Duration,
    /// Cancels a [`Connecting`], or ends the session like dropping [`Session`].
    pub cancel: CancellationToken,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            name: "Underplay".into(),
            storage: Arc::new(Memory::default()),
            sound: true,
            volume_db: None,
            delay: None,
            bitrate_kbps: 6000,
            reconnect_for: Duration::from_secs(60),
            cancel: CancellationToken::new(),
        }
    }
}

/// Step of [`connect`].
#[non_exhaustive]
pub enum Step {
    /// The receiver accepted the connection but has not answered for 1.5 s.
    ///
    /// Usually it is waiting for the user to accept the session. macOS rejects it after 15 s.
    AwaitingApproval,
    /// The receiver requires a code. It waits until [`Answer::send`] is used.
    Code(Code, Answer),
    /// The code was wrong. [`Step::Code`] follows when the receiver takes another one.
    WrongCode,
    /// The receiver is ready for video. Last step.
    Connected(Session, Video, Sound),
    /// Last step. [`ErrorKind::NotAccepted`], [`ErrorKind::WrongCode`] and
    /// [`ErrorKind::Unreachable`] can be retried.
    Failed(Error),
}

/// Answer to [`Step::Code`]. Dropping it cancels the connection attempt.
pub struct Answer(oneshot::Sender<Option<String>>);

impl Answer {
    /// Sends the code that the user entered.
    pub fn send(self, code: impl Into<String>) {
        let _ = self.0.send(Some(code.into()));
    }
}

/// Returns the names of the paired receivers in `storage`, which is [`Options::storage`].
///
/// # Errors
///
/// If the saved pairings cannot be read.
pub fn paired(storage: &dyn Storage) -> Result<Vec<String>> {
    pairings::paired(storage)
}

/// Removes all pairings from `storage`, which is [`Options::storage`]. Every receiver asks again.
///
/// A session that uses `storage` in the meantime can save its pairing again.
///
/// # Errors
///
/// If the saved pairings cannot be removed.
pub fn forget(storage: &dyn Storage) -> Result<()> {
    pairings::forget(storage)
}

/// Connection attempt. Returns each [`Step`] when it happens.
///
/// Dropping it cancels the attempt, as does [`Options::cancel`]. Both work during every step.
pub struct Connecting {
    progress: mpsc::Receiver<Progress>,
    attempt: Option<Attempt>,
}

struct Attempt {
    parts: Parts,
    sound: bool,
    thread: JoinHandle<()>,
    guard: DropGuard,
}

impl Iterator for Connecting {
    type Item = Step;

    fn next(&mut self) -> Option<Step> {
        self.attempt.as_ref()?;
        let result = match self.progress.recv() {
            Ok(Progress::AwaitingApproval) => return Some(Step::AwaitingApproval),
            Ok(Progress::Code(code, answer)) => return Some(Step::Code(code, Answer(answer))),
            Ok(Progress::WrongCode) => return Some(Step::WrongCode),
            Ok(Progress::Done(result)) => result,
            Err(_) => Err(Error::new(ErrorKind::Other, "connection thread panicked")),
        };
        let attempt = self.attempt.take()?;
        Some(match result {
            Err(error) => Step::Failed(error),
            Ok(format) => {
                attempt.guard.disarm();
                let thread = Some(attempt.thread);
                let (session, video, sound) = attempt.parts.open(format, attempt.sound, thread);
                Step::Connected(session, video, sound)
            }
        })
    }
}

fn limited<T: PartialOrd + Copy + Debug>(option: &str, wanted: T, limits: RangeInclusive<T>) -> T {
    let (least, most) = limits.into_inner();
    let used = match wanted {
        _ if wanted < least => least,
        _ if wanted > most => most,
        _ => return wanted,
    };
    warn!("{option} cannot be {wanted:?}, using {used:?}");
    used
}

/// Connects to a receiver, pairing first if required.
///
/// Returns at once. The connection attempt runs in the background.
///
/// # Errors
///
/// If the saved pairings cannot be read. All other errors are a [`Step::Failed`].
pub fn connect(receiver: &Receiver, options: Options) -> Result<Connecting> {
    let connector = Connector::new(
        receiver.target.clone(),
        options.name,
        options.sound,
        options
            .volume_db
            .map(|v| limited("volume_db", v, VOLUMES_DB)),
        options.delay.map(|delay| limited("delay", delay, DELAYS)),
        options.storage,
        Box::new(SystemRandom),
    )?;
    let (parts, front, inbox) = channel(&options.cancel);
    let guard = front.cancel.clone().drop_guard();
    let engine = Engine {
        connector,
        bitrate_kbps: limited("bitrate_kbps", options.bitrate_kbps, BITRATES_KBPS),
        reconnect_for: options.reconnect_for,
        inbox,
        front,
    };
    let (steps, progress) = mpsc::channel();
    let thread = engine.start(steps)?;
    Ok(Connecting {
        progress,
        attempt: Some(Attempt {
            parts,
            sound: options.sound,
            thread,
            guard,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_stay_within_their_limits() {
        for (wanted, used) in [(0, 500), (6000, 6000), (90_000, 25_000)] {
            assert_eq!(limited("bitrate_kbps", wanted, BITRATES_KBPS), used);
        }
        for (wanted, used) in [(1, 50), (170, 170), (9000, 2000)] {
            let (wanted, used) = (Duration::from_millis(wanted), Duration::from_millis(used));
            assert_eq!(limited("delay", wanted, DELAYS), used);
        }
        assert_eq!(limited("volume_db", 3.0, VOLUMES_DB), 0.0);
    }
}
