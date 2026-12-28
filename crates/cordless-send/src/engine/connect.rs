use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::{sleep, timeout};

use super::control::{Approval, Control};
use super::pairing;
use super::setup::{Live, Offer, SetupError};
use crate::airplay::features::Features;
use crate::airplay::pairing::Peer;
use crate::connect::Code;
use crate::error::{Error, ErrorKind, Result};
use crate::receiver::Target;
use crate::session::VideoFormat;
use crate::system::random::Random;
use crate::tvpipe::airplay::credentials::{Query, Receiver, Store};
use crate::tvpipe::storage::Storage;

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
        let mut store = Store::open(&self.storage)?;
        let mut ptp = true;
        let mut connection = self.authenticate(&mut store, prompt).await?;
        loop {
            let offer = Offer {
                name: &self.name,
                sound: self.sound,
                ptp,
                ptp_failed: &|receiver| store.ptp_failed(receiver),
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
                        store.remember_ptp_failed(&receiver, &name);
                        store.save()?;
                    }
                    ptp = false;
                    connection = self.reconnect(&mut store, &name).await?;
                }
            }
        }
    }

    async fn reconnect(&mut self, store: &mut Store, name: &str) -> Result<Authenticated> {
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

    fn stored(&self, store: &Store) -> Option<Receiver> {
        let ip = self.target.addr.ip().to_string();
        let by_address = Query {
            addr: Some(&ip),
            ..Query::default()
        };
        let found = store.find(&self.target.query());
        found.or_else(|| store.find(&by_address)).cloned()
    }

    async fn authenticate(
        &mut self,
        store: &mut Store,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let stored = self.stored(store);
        if let Some(receiver) = stored.as_ref().filter(|r| r.raw) {
            let mut control = self.open(prompt).await?;
            let key = &receiver.public_key;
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
        let needs_code = stored.is_none() && self.target.requires_pin();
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
        store: &mut Store,
        stored: Option<&Receiver>,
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
            Some(receiver) => {
                let peer = Peer {
                    id: receiver.id.clone(),
                    key: receiver.public_key,
                };
                pairing::verify(&mut control, &store.identity, &peer, random).await?
            }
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
        store: &mut Store,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let mut control = self.open(prompt).await?;
        let key = pairing::setup_legacy(&mut control, &store.identity).await?;
        let device_id = self.target.device_id();
        let id = device_id.clone();
        let id = id.unwrap_or_else(|| self.target.addr.ip().to_string());
        store.upsert(Receiver {
            id: format!("raw:{id}").into_bytes(),
            public_key: key,
            name: self.target.label(),
            device_id,
            addr: Some(self.target.addr.to_string()),
            raw: true,
        });
        store.save()?;
        let random = &mut *self.random;
        let secret = pairing::verify_legacy(&mut control, &store.identity, &key, random).await?;
        Ok(Authenticated {
            control,
            secret,
            hap: false,
        })
    }

    async fn pair(&mut self, store: &mut Store, prompt: &Prompt) -> Result<Receiver> {
        let mut control = self.open(Some(prompt)).await?;
        let info = match pairing::info(&mut control).await {
            Err(e) if e.kind() == ErrorKind::Unreachable => return Err(e),
            info => info.ok(),
        };
        let status = info.as_ref().and_then(|i| Some((i.features, i.status?)));
        let is_password = match status {
            Some((features, status)) => features.password_is_pin(status),
            None => self.target.password_is_pin(),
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
        let receiver = Receiver {
            id: peer.id,
            public_key: peer.key,
            name: self.target.label(),
            device_id: self
                .target
                .device_id()
                .or_else(|| info.and_then(|i| i.device_id)),
            addr: Some(self.target.addr.to_string()),
            raw: false,
        };
        store.upsert(receiver.clone());
        store.save()?;
        Ok(receiver)
    }
}
