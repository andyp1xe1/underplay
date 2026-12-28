use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::{sleep, timeout};

use super::control::{Approval, Control};
use super::pairing;
use super::setup::{Live, Offer, SetupError};
use crate::airplay::discovery::Advertisement;
use crate::airplay::features::Features;
use crate::airplay::pairing::{Identity, Peer};
use crate::airplay::pairings::{Pairing, Pairings};
use crate::connect::Code;
use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Target;
use crate::session::VideoFormat;
use crate::system::random::Random;
use crate::system::storage::Storage;

// Receivers answer kTLVError_Backoff for 1 s after a failed pair-setup.
const PAIRING_BACK_OFF: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy)]
pub(crate) struct Retry {
    pub(crate) pauses: [Duration; 3],
    pub(crate) timeout: Duration,
}

// A receiver can ignore new connections until it has given up on the failed session.
pub(crate) const RETRY: Retry = Retry {
    pauses: [
        Duration::from_millis(500),
        Duration::from_secs(2),
        Duration::from_secs(5),
    ],
    timeout: Duration::from_secs(5),
};

pub(crate) enum Step {
    AwaitingApproval,
    Code(Code, oneshot::Sender<Option<String>>),
    Done(Result<VideoFormat>),
}

pub(crate) struct Prompt {
    pub(crate) steps: mpsc::Sender<Step>,
    approval: Rc<Approval>,
}

impl Prompt {
    pub(crate) fn new(steps: mpsc::Sender<Step>) -> Prompt {
        let notify = steps.clone();
        Prompt {
            steps,
            approval: Approval::new(move || {
                let _ = notify.send(Step::AwaitingApproval);
            }),
        }
    }

    async fn code(&self, code: Code) -> Result<String> {
        self.approval.code_entered();
        let (answer, entered) = oneshot::channel();
        let _ = self.steps.send(Step::Code(code, answer));
        let text = entered.await.ok().flatten();
        let text = text.ok_or(Error::new(ErrorKind::Cancelled, "code entry cancelled"))?;
        Ok(match code {
            Code::Pin => text.trim().to_owned(),
            Code::Password => text.trim_end_matches(['\r', '\n']).to_owned(),
        })
    }
}

struct Authenticated {
    control: Control,
    secret: Vec<u8>,
    hap: bool,
}

pub(crate) struct Connector {
    pub(crate) target: Target,
    pub(crate) name: String,
    pub(crate) sound: bool,
    pub(crate) storage: Storage,
    pub(crate) random: Box<dyn Random + Send>,
    pub(crate) retry: Retry,
}

impl Connector {
    pub(crate) async fn connect(&mut self, prompt: Option<&Prompt>) -> Result<Live> {
        let mut store = self.load()?;
        let mut ptp = true;
        let mut connection = self.authenticate(&mut store, prompt).await?;
        loop {
            let offer = Offer {
                name: &self.name,
                sound: self.sound,
                ptp,
                ptp_failed: &|receiver| store.lacks_ptp(receiver),
            };
            let Authenticated {
                control,
                secret,
                hap,
            } = connection;
            let result = Live::establish(control, secret, hap, &offer, &mut *self.random).await;
            match result {
                Ok(mut live) => {
                    live.control.approval = None;
                    return Ok(live);
                }
                Err(SetupError::Other(e)) => return Err(e),
                Err(SetupError::Ptp { receiver, name }) => {
                    info!("{name} does not support PTP, using NTP");
                    if let Some(receiver) = receiver {
                        store.set_lacks_ptp(receiver);
                        self.save(&store)?;
                    }
                    ptp = false;
                    connection = self.reconnect(&mut store, &name).await?;
                }
            }
        }
    }

    async fn reconnect(&mut self, store: &mut Pairings, name: &str) -> Result<Authenticated> {
        for pause in self.retry.pauses {
            sleep(pause).await;
            match timeout(self.retry.timeout, self.authenticate(store, None)).await {
                Ok(Err(e)) if e.kind() != ErrorKind::Unreachable => return Err(e),
                Ok(Ok(connection)) => return Ok(connection),
                Ok(Err(e)) => debug!("reconnecting: {e}"),
                Err(_) => debug!("reconnecting: no answer"),
            }
        }
        let message = format!("{name} does not accept a new connection; try again in a minute");
        Err(Error::new(ErrorKind::Unreachable, message))
    }

    async fn open(&self, prompt: Option<&Prompt>) -> Result<Control> {
        Control::open(self.target.addr, prompt.map(|p| p.approval.clone())).await
    }

    fn load(&mut self) -> Result<Pairings> {
        let failed =
            |e: &dyn std::fmt::Display| Error::protocol(format!("cannot read saved pairings: {e}"));
        match self.storage.load().map_err(|e| failed(&e))? {
            Some(file) => Pairings::from_bytes(&file).map_err(|e| failed(&e.0)),
            None => {
                let store = Pairings::new(Identity::new(&mut *self.random)?);
                self.save(&store)?;
                Ok(store)
            }
        }
    }

    fn save(&self, store: &Pairings) -> Result<()> {
        let failed = |e| Error::protocol(format!("cannot save pairings: {e}"));
        self.storage.save(&store.to_bytes()).map_err(failed)
    }

    async fn authenticate(
        &mut self,
        store: &mut Pairings,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let stored = store.find(self.target.lookup()).cloned();
        if let Some(receiver) = stored.as_ref().filter(|p| p.legacy) {
            let mut control = self.open(prompt).await?;
            let key = &receiver.peer.key;
            let random = &mut *self.random;
            let secret = pairing::verify_legacy(&mut control, &store.identity, key, random).await?;
            return Ok(Authenticated {
                control,
                secret,
                hap: false,
            });
        }
        if stored.is_none() {
            self.target.check_access()?;
        }
        let needs_code = stored.is_none()
            && self
                .target
                .advertised
                .as_ref()
                .is_some_and(Advertisement::requires_pin);
        let refused = if needs_code && prompt.is_some() {
            None
        } else {
            match self.without_code(store, stored.as_ref(), prompt).await {
                Err(e) if e.kind() == ErrorKind::WrongCode => Some(e),
                result => return result,
            }
        };
        let Some(prompt) = prompt else {
            let label = self.target.label();
            let reason = refused.map(|e| format!(" ({e})")).unwrap_or_default();
            let message = format!("{label} requires pairing{reason}");
            return Err(Error::new(ErrorKind::WrongCode, message));
        };
        if let Some(e) = refused {
            debug!("pairing required: {e}");
            sleep(PAIRING_BACK_OFF).await;
        }
        let receiver = self.pair(store, prompt).await?;
        self.without_code(store, Some(&receiver), Some(prompt))
            .await
    }

    async fn without_code(
        &mut self,
        store: &mut Pairings,
        stored: Option<&Pairing>,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let features = self.target.features();
        if stored.is_none() && features.is_some_and(Features::maybe_legacy_pairing) {
            match self.pair_legacy(store, prompt).await {
                Ok(connection) => return Ok(connection),
                Err(e)
                    if features.is_some_and(|f| !f.hap_pairing())
                        && e.kind() == ErrorKind::WrongCode =>
                {
                    return Err(e)
                }
                Err(e) => debug!("legacy pairing: {e}"),
            }
        }
        let mut control = self.open(prompt).await?;
        let random = &mut *self.random;
        let secret = match stored {
            Some(p) => pairing::verify(&mut control, &store.identity, &p.peer, random).await?,
            None => {
                let normal = features.is_some_and(Features::maybe_legacy_pairing);
                pairing::transient(&mut control, normal, random).await?
            }
        };
        control.encrypt(&secret)?;
        Ok(Authenticated {
            control,
            secret,
            hap: true,
        })
    }

    async fn pair_legacy(
        &mut self,
        store: &mut Pairings,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let mut control = self.open(prompt).await?;
        let key = pairing::setup_legacy(&mut control, &store.identity).await?;
        let peer = Peer {
            id: format!("legacy:{}", self.target.label()).into_bytes(),
            key,
        };
        store.insert(self.pairing(peer, None, true));
        self.save(store)?;
        let random = &mut *self.random;
        let secret = pairing::verify_legacy(&mut control, &store.identity, &key, random).await?;
        Ok(Authenticated {
            control,
            secret,
            hap: false,
        })
    }

    async fn pair(&mut self, store: &mut Pairings, prompt: &Prompt) -> Result<Pairing> {
        let mut control = self.open(Some(prompt)).await?;
        let info = match pairing::info(&mut control).await {
            Err(e) if e.kind() == ErrorKind::Unreachable => return Err(e),
            info => info.ok(),
        };
        let status = info.as_ref().and_then(|i| Some((i.features, i.status?)));
        let is_password = match status {
            Some((features, status)) => features.password_is_pin(status),
            None => {
                let advertised = self.target.advertised.as_ref();
                advertised.is_some_and(Advertisement::password_is_pin)
            }
        };
        let code = if is_password {
            Code::Password
        } else {
            Code::Pin
        };
        let challenge = pairing::start_with_code(&mut control, !is_password).await?;
        let text = prompt.code(code).await?;
        let random = &mut *self.random;
        let identity = &store.identity;
        let peer =
            pairing::finish_with_code(&mut control, &challenge, &text, identity, random).await?;
        let pairing = self.pairing(peer, info.and_then(|i| i.device_id), false);
        store.insert(pairing.clone());
        self.save(store)?;
        Ok(pairing)
    }

    fn pairing(&self, peer: Peer, device_id: Option<String>, legacy: bool) -> Pairing {
        let advertised = self.target.advertised.as_ref();
        Pairing {
            peer,
            name: self.target.label(),
            device_id: advertised.and_then(|a| a.device_id.clone()).or(device_id),
            address: self.target.addr.ip(),
            legacy,
        }
    }
}
