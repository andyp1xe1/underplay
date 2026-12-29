use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use tokio::task::LocalSet;
use tokio::time::sleep;

use crate::airplay::discovery::Advertisement;
use crate::engine::network::SystemNetwork;
use crate::engine::{runtime, target::Target};
use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Receiver;
use crate::testing::receiver::{Behaviour, Display, FakeReceiver};

/// Code of [`Fake::AsksForCode`].
pub const CODE: &str = "1234";

const ENDS_AFTER: Duration = Duration::from_secs(10);
const LOSES_CONNECTION_EVERY: Duration = Duration::from_secs(12);
const RETURNS_AFTER: Duration = Duration::from_secs(4);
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
    /// Never answers.
    DoesNotAnswer,
}

impl Fake {
    /// Every behaviour.
    pub const ALL: [Fake; 6] = [
        Fake::Accepts,
        Fake::AsksForCode,
        Fake::Declines,
        Fake::Ends,
        Fake::LosesConnection,
        Fake::DoesNotAnswer,
    ];

    fn name(self) -> &'static str {
        match self {
            Fake::Accepts => "Fake TV",
            Fake::AsksForCode => "Fake TV with code 1234",
            Fake::Declines => "Fake TV that declines",
            Fake::Ends => "Fake TV that ends",
            Fake::LosesConnection => "Fake TV that drops",
            Fake::DoesNotAnswer => "Fake TV that is silent",
        }
    }

    fn behaviour(self) -> Behaviour {
        let mut behaviour = Behaviour {
            nack_after: None,
            forgets: true,
            display: Display {
                size: (1920, 1080),
                ..Display::default()
            },
            ..Behaviour::default()
        };
        match self {
            Fake::Accepts | Fake::LosesConnection => {}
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
    #[allow(clippy::disallowed_methods)]
    pub fn start(self) -> Result<Receiver> {
        let runtime = runtime()?;
        let (output, started) = mpsc::channel();
        let thread = std::thread::Builder::new().name("cordless-fake".into());
        thread.spawn(move || {
            LocalSet::new().block_on(&runtime, async {
                let fake = FakeReceiver::start(Rc::new(SystemNetwork), self.behaviour());
                let _ = output.send(fake.addr);
                self.act(&fake).await;
            });
        })?;
        let failed = |_| Error::new(ErrorKind::Other, "the simulated receiver did not start");
        let addr = started.recv().map_err(failed)?;
        let advertised = Advertisement {
            name: self.name().into(),
            addr,
            model: Some("AppleTV11,1".into()),
            device_id: None,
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

    async fn act(self, fake: &FakeReceiver) {
        loop {
            fake.video_arrives().await;
            fake.peers().pairings.clear();
            if self == Fake::LosesConnection {
                sleep(LOSES_CONNECTION_EVERY).await;
                fake.set_refusing(true);
                fake.vanish();
                sleep(RETURNS_AFTER).await;
                fake.set_refusing(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cordless_storage::Memory;

    use super::*;
    use crate::{connect, Options, Step};

    fn last_step(fake: Fake, code: &str) -> (bool, Step) {
        let options = Options {
            storage: Arc::new(Memory::default()),
            ..Options::default()
        };
        let mut was_asked = false;
        let mut last = None;
        for step in connect(&fake.start().unwrap(), options).unwrap() {
            match step {
                Step::Code(_, answer) => {
                    was_asked = true;
                    answer.send(code);
                }
                step => last = Some(step),
            }
        }
        (was_asked, last.unwrap())
    }

    #[test]
    fn accepts() {
        let last = last_step(Fake::Accepts, "");
        assert!(matches!(last, (false, Step::Connected(..))));
    }

    #[test]
    fn asks_for_the_code() {
        let last = last_step(Fake::AsksForCode, CODE);
        assert!(matches!(last, (true, Step::Connected(..))));
        let (_, last) = last_step(Fake::AsksForCode, "0000");
        assert!(matches!(last, Step::Failed(e) if e.kind() == ErrorKind::WrongCode));
    }

    #[test]
    fn declines() {
        let (_, last) = last_step(Fake::Declines, "");
        assert!(matches!(last, Step::Failed(e) if e.kind() == ErrorKind::NotAccepted));
    }
}
