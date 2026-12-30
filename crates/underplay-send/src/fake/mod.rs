// The receiver is adapted from tvpipe (Apache-2.0), commit 22111c0: `airplay/fake_mirror.rs`,
// `airplay/pairing/fake.rs`, `airplay/legacy_pair.rs`.

pub(crate) mod legacy;
pub(crate) mod network;
pub(crate) mod pairing;
pub(crate) mod receiver;
mod recording;

use std::future::{pending, Future};
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use tokio::task::LocalSet;
use tokio::time::sleep;

pub use self::recording::{Picture, Received, Recording};

use self::receiver::{Behaviour, Display, FakeReceiver};
use crate::airplay::discovery::Advertisement;
use crate::engine::network::SystemNetwork;
use crate::engine::{runtime, target::Target};
use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Receiver;

/// Code of [`Fake::AsksForCode`].
pub const CODE: &str = "1234";

const ENDS_AFTER: Duration = Duration::from_secs(10);
const LOSES_CONNECTION_EVERY: Duration = Duration::from_secs(12);
const RETURNS_AFTER: Duration = Duration::from_secs(4);
const LEAVES_AFTER: Duration = Duration::from_secs(5);
const LEAVES_FOR: Duration = Duration::from_secs(75);
const DECLINES_AFTER: Duration = Duration::from_secs(3);
const REFUSED: u16 = 403;

/// Behaviour of a simulated receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Fake {
    /// Accepts every session at once.
    Accepts,
    /// Asks for [`CODE`] each time.
    AsksForCode,
    /// Declines after 3 s.
    Declines,
    /// Ends the session after 10 s.
    Ends,
    /// Loses the connection every 12 s and is reachable again after 4 s.
    LosesConnection,
    /// Loses the connection after 5 s and is not reachable for 75 s.
    Leaves,
    /// Never answers.
    DoesNotAnswer,
}

impl Fake {
    /// Every behaviour.
    pub const ALL: [Fake; 7] = [
        Fake::Accepts,
        Fake::AsksForCode,
        Fake::Declines,
        Fake::Ends,
        Fake::LosesConnection,
        Fake::Leaves,
        Fake::DoesNotAnswer,
    ];

    fn name(self) -> &'static str {
        match self {
            Fake::Accepts => "Fake TV",
            Fake::AsksForCode => "Fake TV with code 1234",
            Fake::Declines => "Fake TV that declines",
            Fake::Ends => "Fake TV that ends",
            Fake::LosesConnection => "Fake TV that drops",
            Fake::Leaves => "Fake TV that leaves",
            Fake::DoesNotAnswer => "Fake TV that is silent",
        }
    }

    fn behaviour(self) -> Behaviour {
        let mut behaviour = Behaviour {
            forgets: true,
            ..accepts()
        };
        let number = self as u8 + 1;
        behaviour.pairing.id = format!("AA:BB:CC:00:01:{number:02X}").into_bytes();
        behaviour.pairing.seed = [number; 32];
        match self {
            Fake::Accepts | Fake::LosesConnection | Fake::Leaves => {}
            Fake::AsksForCode => {
                behaviour.pairing.allow_transient = false;
                behaviour.pairing.pin = CODE.into();
            }
            Fake::Declines => {
                behaviour.answer_after = DECLINES_AFTER;
                behaviour.refuse_session_setup = Some(REFUSED);
            }
            Fake::Ends => behaviour.ends_after = Some(ENDS_AFTER),
            Fake::DoesNotAnswer => behaviour.hang_session_setup = true,
        }
        behaviour
    }

    /// Starts a simulated receiver, which runs until the process ends.
    pub fn start(self) -> Result<Receiver> {
        start(self.name(), self.behaviour(), move |fake| self.act(fake))
    }

    async fn act(self, fake: FakeReceiver) {
        let absence = match self {
            Fake::LosesConnection => Some((LOSES_CONNECTION_EVERY, RETURNS_AFTER)),
            Fake::Leaves => Some((LEAVES_AFTER, LEAVES_FOR)),
            _ => None,
        };
        loop {
            fake.video_arrives().await;
            fake.peers().pairings.clear();
            if let Some((after, time)) = absence {
                sleep(after).await;
                fake.set_refusing(true);
                fake.vanish();
                sleep(time).await;
                fake.set_refusing(false);
            }
        }
    }
}

/// Starts a simulated receiver that accepts, and records its first session.
///
/// It listens on `address` of this computer, and is not announced on the network.
pub fn record(address: IpAddr) -> Result<(Receiver, Recording)> {
    let (output, received) = mpsc::channel();
    let behaviour = Behaviour {
        address,
        ..accepts()
    };
    let receiver = start(Fake::Accepts.name(), behaviour, |fake| async move {
        fake.session_ends().await;
        let _ = output.send(Received::new(&std::mem::take(&mut *fake.rec())));
        pending().await
    })?;
    Ok((receiver, Recording { received }))
}

fn accepts() -> Behaviour {
    Behaviour {
        nack_after: None,
        display: Display {
            size: (1920, 1080),
            ..Display::default()
        },
        ..Behaviour::default()
    }
}

fn start<F: Future<Output = ()>>(
    name: &str,
    behaviour: Behaviour,
    act: impl FnOnce(FakeReceiver) -> F + Send + 'static,
) -> Result<Receiver> {
    let id = String::from_utf8_lossy(&behaviour.pairing.id).into_owned();
    let runtime = runtime()?;
    let (output, started) = mpsc::channel();
    let thread = std::thread::Builder::new().name("underplay-fake".into());
    thread.spawn(move || {
        LocalSet::new().block_on(&runtime, async {
            let fake = FakeReceiver::start(Rc::new(SystemNetwork), behaviour);
            let _ = output.send(fake.addr);
            act(fake).await;
        });
    })?;
    let failed = |_| Error::new(ErrorKind::Other, "the simulated receiver did not start");
    let addr = started.recv().map_err(failed)?;
    let advertised = Advertisement {
        name: name.into(),
        addr,
        model: Some("AppleTV11,1".into()),
        device_id: Some(id),
        public_key: None,
        features: None,
        status: 0,
        home_only: false,
        owner_only: false,
    };
    Ok(Receiver {
        target: Target {
            addr,
            advertised: Some(advertised),
        },
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use underplay_storage::Memory;

    use super::*;
    use crate::testing::h264::keyframe;
    use crate::{connect, forget, paired, Options, Step};

    fn steps(fake: Fake, codes: &[&str]) -> (Vec<&'static str>, Step) {
        steps_with(Arc::new(Memory::default()), fake, codes)
    }

    fn steps_with(storage: Arc<Memory>, fake: Fake, codes: &[&str]) -> (Vec<&'static str>, Step) {
        steps_of(&fake.start().unwrap(), storage, codes)
    }

    fn steps_of(
        receiver: &Receiver,
        storage: Arc<Memory>,
        codes: &[&str],
    ) -> (Vec<&'static str>, Step) {
        let options = Options {
            storage,
            ..Options::default()
        };
        let mut codes = codes.iter();
        let mut asked = Vec::new();
        let mut last = None;
        for step in connect(receiver, options).unwrap() {
            match step {
                Step::Code(_, answer) => {
                    asked.push("code");
                    answer.send(*codes.next().unwrap());
                }
                Step::WrongCode => asked.push("wrong"),
                step => last = Some(step),
            }
        }
        (asked, last.unwrap())
    }

    #[test]
    fn accepts() {
        let (asked, last) = steps(Fake::Accepts, &[]);
        assert!(asked.is_empty() && matches!(last, Step::Connected(..)));
    }

    #[test]
    fn asks_for_the_code_until_it_is_right() {
        let (asked, last) = steps(Fake::AsksForCode, &["0000", CODE]);
        assert_eq!(asked, ["code", "wrong", "code"]);
        assert!(matches!(last, Step::Connected(..)));
    }

    #[test]
    fn are_different_receivers() {
        let storage = Arc::new(Memory::default());
        steps_with(storage.clone(), Fake::AsksForCode, &[CODE]);
        let (asked, _) = steps_with(storage, Fake::Accepts, &[]);
        assert!(asked.is_empty());
    }

    #[test]
    fn asks_again_when_forgotten() {
        let storage = Arc::new(Memory::default());
        let receiver = Fake::AsksForCode.start().unwrap();
        let asked = || steps_of(&receiver, storage.clone(), &[CODE]).0;
        assert_eq!(paired(&*storage).unwrap(), Vec::<String>::new());
        assert_eq!(asked(), ["code"]);
        assert_eq!(paired(&*storage).unwrap().len(), 1);
        assert!(asked().is_empty());
        forget(&*storage).unwrap();
        assert_eq!(paired(&*storage).unwrap(), Vec::<String>::new());
        assert_eq!(asked(), ["code"]);
    }

    #[test]
    fn declines() {
        let (_, last) = steps(Fake::Declines, &[]);
        assert!(matches!(last, Step::Failed(e) if e.kind() == ErrorKind::NotAccepted));
    }

    #[test]
    fn records_a_session() {
        let (receiver, recording) = record(network::LOCALHOST).unwrap();
        let options = Options {
            storage: Arc::new(Memory::default()),
            ..Options::default()
        };
        let last = connect(&receiver, options).unwrap().last();
        let Some(Step::Connected(session, mut video, _sound)) = last else {
            panic!("not connected");
        };
        let _ = video.send(&keyframe(), Instant::now()).unwrap();
        std::thread::sleep(Duration::from_secs(1));
        session.stop();
        let received = recording.wait();
        assert_eq!(received.pictures.len(), 1);
        assert!(received.video.starts_with(&[0, 0, 0, 1]));
    }
}
