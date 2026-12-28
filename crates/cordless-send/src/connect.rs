//! Connecting: pairing when needed, and asking the person for what the
//! receiver wants, never for something it did not ask for.

use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::time::Duration;

use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Receiver;
use crate::session::{Connector, Session};
use crate::sound::SoundFormat;
use crate::tvpipe::airplay::credentials::Store;
use crate::tvpipe::airplay::pair::{self, Target};
use crate::tvpipe::airplay::pairing::PinKind;
use crate::tvpipe::airplay::{legacy_pair, options::MirrorOptions, sink};
use crate::tvpipe::error::{Error as InnerError, ErrorKind as InnerKind, Result as InnerResult};
use crate::tvpipe::storage::Storage;
use crate::tvpipe::types::Sink;

/// A receiver that has not answered for this long is probably asking
/// someone to accept. Without that, setup takes well under a second.
const APPROVAL_AFTER: Duration = Duration::from_millis(1500);
/// Receivers refuse a new pairing for a second after a failed one.
const PAIRING_BACK_OFF: Duration = Duration::from_millis(1200);

/// Optional settings of a session.
#[derive(Debug, Clone)]
pub struct Options {
    /// The name the receiver shows for this computer.
    pub name: String,
    /// Where pairings are remembered. `None` forgets them, so receivers
    /// with a PIN ask for it every time.
    pub pairings: Option<PathBuf>,
    /// The sound the app will send; `None` for a session without sound.
    pub sound: Option<SoundFormat>,
    /// The bitrate to start with, and the highest one asked for.
    pub bitrate_kbps: u32,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            name: "Cordless".into(),
            pairings: default_pairings(),
            sound: Some(SoundFormat::default()),
            bitrate_kbps: 6000,
        }
    }
}

/// `cordless` in the user's configuration folder.
fn default_pairings() -> Option<PathBuf> {
    let var = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    };
    base.map(|b| b.join("cordless"))
}

/// What the receiver wants typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The PIN it is showing on its screen right now.
    Pin,
    /// The password set on it. Nothing is shown on its screen.
    Password,
}

/// What the person has to do while connecting. Called on the thread that
/// called [`connect`].
pub trait Prompts {
    /// The receiver has not answered yet, most likely because it is asking
    /// someone to accept. Show "If the TV or Mac asks, choose Accept". Slow
    /// receivers can cause this too, so do not claim that it is asking.
    fn awaiting_approval(&mut self);

    /// The receiver wants a code. `None` cancels.
    fn enter_code(&mut self, code: Code) -> Option<String>;
}

enum Step {
    /// The receiver took a connection: from here on it is thinking.
    Reached,
    Code(Code, SyncSender<Option<String>>),
    Done(InnerResult<Box<dyn Sink>>),
}

/// Connects to `receiver`, pairing first when it wants that. Blocks until
/// the receiver is ready for video, which can take as long as the person
/// needs.
pub fn connect(
    receiver: &Receiver,
    options: Options,
    prompts: &mut dyn Prompts,
) -> Result<Session> {
    let storage = match &options.pairings {
        Some(dir) => Storage::dir(dir),
        None => Storage::memory(),
    };
    let mirror = MirrorOptions {
        audio: options.sound.is_some(),
        name: options.name.clone(),
        ..MirrorOptions::default()
    };
    let target = receiver.target.clone();

    let (steps, inbox) = mpsc::channel();
    let work = {
        let (target, mirror, storage) = (target.clone(), mirror.clone(), storage.clone());
        move || {
            let reached = steps.clone();
            pair::ON_OPEN.with(|f| {
                *f.borrow_mut() = Some(Box::new(move || {
                    let _ = reached.send(Step::Reached);
                }))
            });
            let ask = |code| {
                let (answer, wait) = mpsc::sync_channel(1);
                let _ = steps.send(Step::Code(code, answer));
                wait.recv().ok().flatten()
            };
            let result = establish(&target, &mirror, &storage, ask);
            let _ = steps.send(Step::Done(result));
        }
    };
    std::thread::Builder::new()
        .name("cordless-connect".into())
        .spawn(work)
        .map_err(|e| Error::new(ErrorKind::Other, format!("cannot start a thread: {e}")))?;

    let sink = attend(&inbox, prompts)?;
    let again: Connector = Box::new(move || {
        let sink = sink::connect_mirror(&target, &mirror, &storage)?;
        Ok(Box::new(sink) as Box<dyn Sink>)
    });
    Session::start(sink, again, options)
}

/// Shows the person what `inbox` asks for until connecting is over.
fn attend(inbox: &mpsc::Receiver<Step>, prompts: &mut dyn Prompts) -> Result<Box<dyn Sink>> {
    // Some while a silent receiver would mean that it is asking someone.
    let mut patience: Option<Duration> = None;
    let mut cancelled = false;
    loop {
        let step = match patience {
            Some(d) => inbox.recv_timeout(d),
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match step {
            Ok(Step::Reached) => patience = Some(APPROVAL_AFTER),
            Ok(Step::Code(code, answer)) => {
                let text = prompts.enter_code(code).filter(|t| !t.trim().is_empty());
                cancelled = text.is_none();
                let _ = answer.send(text);
                patience = None;
            }
            Ok(Step::Done(Ok(sink))) => return Ok(sink),
            Ok(Step::Done(Err(_))) if cancelled => {
                return Err(Error::new(ErrorKind::Cancelled, "no code was entered"))
            }
            Ok(Step::Done(Err(e))) => return Err(e.into()),
            Err(RecvTimeoutError::Timeout) => {
                prompts.awaiting_approval();
                patience = None;
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::new(
                    ErrorKind::Other,
                    "connecting failed unexpectedly",
                ))
            }
        }
    }
}

fn establish(
    target: &Target,
    mirror: &MirrorOptions,
    storage: &Storage,
    mut ask: impl FnMut(Code) -> Option<String>,
) -> InnerResult<Box<dyn Sink>> {
    let mut store = Store::open(storage)?;
    let known = legacy_pair::has_hap_pairing(target, &store);
    if !known {
        legacy_pair::refused_unpaired(target)?;
    }
    // It says that it wants a PIN: trying without one first would only make
    // it refuse the pairing that follows.
    let wants_pin = !known && target.txt().is_some_and(|t| t.pin_required());
    if !wants_pin {
        match sink::connect_mirror(target, mirror, storage) {
            Ok(sink) => return Ok(Box::new(sink)),
            Err(e) if e.code() != Some("pairing-required") => return Err(e),
            Err(e) => debug!("pairing needed: {e}"),
        }
        std::thread::sleep(PAIRING_BACK_OFF);
        store = Store::open(storage)?;
    }
    pair::pair_with(target, &mut store, None, |kind| {
        let code = if kind == PinKind::Password {
            Code::Password
        } else {
            Code::Pin
        };
        ask(code).ok_or_else(|| InnerError::new(InnerKind::Closed, "no code was entered"))
    })?;
    Ok(Box::new(sink::connect_mirror(target, mirror, storage)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Person {
        seen: Vec<String>,
        answer: Option<String>,
    }

    impl Prompts for Person {
        fn awaiting_approval(&mut self) {
            self.seen.push("accept".into());
        }
        fn enter_code(&mut self, code: Code) -> Option<String> {
            self.seen.push(format!("{code:?}"));
            self.answer.clone()
        }
    }

    fn failed() -> Step {
        Step::Done(Err(InnerError::timeout("test over")))
    }

    fn run(
        person: &mut Person,
        script: impl FnOnce(mpsc::Sender<Step>) + Send + 'static,
    ) -> ErrorKind {
        let (tx, rx) = mpsc::channel();
        let t = std::thread::spawn(move || script(tx));
        let kind = attend(&rx, person).err().expect("the script fails").kind();
        t.join().unwrap();
        kind
    }

    #[test]
    fn a_quick_receiver_asks_for_nothing() {
        let mut p = Person::default();
        run(&mut p, |tx| {
            tx.send(Step::Reached).unwrap();
            tx.send(failed()).unwrap();
        });
        assert!(p.seen.is_empty());
    }

    #[test]
    fn an_unreachable_receiver_is_not_an_approval() {
        let mut p = Person::default();
        run(&mut p, |tx| {
            std::thread::sleep(APPROVAL_AFTER + Duration::from_millis(300));
            tx.send(failed()).unwrap();
        });
        assert!(p.seen.is_empty());
    }

    #[test]
    fn a_silent_receiver_is_an_approval_once() {
        let mut p = Person::default();
        run(&mut p, |tx| {
            tx.send(Step::Reached).unwrap();
            std::thread::sleep(APPROVAL_AFTER * 2 + Duration::from_millis(300));
            tx.send(failed()).unwrap();
        });
        assert_eq!(p.seen, ["accept"]);
    }

    #[test]
    fn a_code_is_asked_for_only_when_wanted_and_can_be_cancelled() {
        let mut p = Person {
            answer: Some("1234".into()),
            ..Person::default()
        };
        run(&mut p, |tx| {
            tx.send(Step::Reached).unwrap();
            let (a, b) = mpsc::sync_channel(1);
            tx.send(Step::Code(Code::Pin, a)).unwrap();
            assert_eq!(b.recv().unwrap().as_deref(), Some("1234"));
            tx.send(failed()).unwrap();
        });
        assert_eq!(p.seen, ["Pin"]);

        let mut p = Person::default();
        let kind = run(&mut p, |tx| {
            let (a, b) = mpsc::sync_channel(1);
            tx.send(Step::Code(Code::Password, a)).unwrap();
            assert_eq!(b.recv().unwrap(), None);
            tx.send(failed()).unwrap();
        });
        assert_eq!(
            (kind, p.seen),
            (ErrorKind::Cancelled, vec!["Password".to_string()])
        );
    }
}
