use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::{sleep, timeout};
use underplay_storage::Storage;

use super::control::{Approval, Control};
use super::network::Network;
use super::pairing;
use super::setup::{Live, Offer, SetupError};
use super::target::Target;
use crate::airplay::discovery::Advertisement;
use crate::airplay::features::Features;
use crate::airplay::pairing::{Identity, Peer};
use crate::airplay::pairings::{Pairing, Pairings};
use crate::error::{Error, ErrorKind, Result};
use crate::system::random::Random;
use crate::types::{Code, VideoFormat};

// Receivers answer kTLVError_Backoff for 1 s after a failed pair-setup.
const PAIRING_BACK_OFF: Duration = Duration::from_millis(1200);

// A receiver can ignore new connections until it has given up on the failed session.
const RETRY_PAUSES: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_secs(2),
    Duration::from_secs(5),
];
const RETRY_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) enum Progress {
    AwaitingApproval,
    Code(Code, oneshot::Sender<Option<String>>),
    WrongCode,
    Done(Result<VideoFormat>),
}

pub(crate) struct Prompt {
    pub(crate) steps: mpsc::Sender<Progress>,
    approval: Rc<Approval>,
}

impl Prompt {
    pub(crate) fn new(steps: mpsc::Sender<Progress>) -> Prompt {
        let notify = steps.clone();
        Prompt {
            steps,
            approval: Approval::new(move || {
                let _ = notify.send(Progress::AwaitingApproval);
            }),
        }
    }

    async fn code(&self, code: Code) -> Result<String> {
        self.approval.code_entered();
        let (answer, entered) = oneshot::channel();
        let _ = self.steps.send(Progress::Code(code, answer));
        let text = entered.await.ok().flatten();
        let text = text.filter(|t| !t.trim().is_empty());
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
    target: Target,
    name: String,
    sound: bool,
    volume: Option<f64>,
    delay: Option<Duration>,
    pairings: Pairings,
    identity: Identity,
    storage: Arc<dyn Storage>,
    random: Box<dyn Random + Send>,
}

const PAIRINGS: &str = "pairings";

fn storage_error(e: impl std::fmt::Display) -> Error {
    Error::protocol(format!("saved pairings: {e}"))
}

fn load(storage: &dyn Storage) -> Result<Pairings> {
    match storage.load(PAIRINGS).map_err(storage_error)? {
        Some(saved) => Pairings::from_bytes(&saved).map_err(|e| storage_error(e.0)),
        None => Ok(Pairings::default()),
    }
}

pub(crate) fn paired(storage: &dyn Storage) -> Result<Vec<String>> {
    Ok(load(storage)?.names())
}

pub(crate) fn forget(storage: &dyn Storage) -> Result<()> {
    storage.remove(PAIRINGS).map_err(storage_error)
}

impl Connector {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        target: Target,
        name: String,
        sound: bool,
        volume: Option<f64>,
        delay: Option<Duration>,
        storage: Arc<dyn Storage>,
        mut random: Box<dyn Random + Send>,
    ) -> Result<Connector> {
        let mut pairings = load(&*storage)?;
        let is_new = !pairings.has_identity();
        let connector = Connector {
            target,
            name,
            sound,
            volume,
            delay,
            identity: pairings.identity(&mut *random)?,
            pairings,
            storage,
            random,
        };
        if is_new {
            if let Err(e) = connector.save() {
                warn!("{e}");
            }
        }
        Ok(connector)
    }

    fn save(&self) -> Result<()> {
        let pairings = self.pairings.to_bytes();
        self.storage
            .save(PAIRINGS, &pairings)
            .map_err(storage_error)
    }

    pub(crate) async fn connect(
        &mut self,
        network: &Rc<dyn Network>,
        prompt: Option<&Prompt>,
    ) -> Result<Live> {
        let mut ptp = true;
        let mut connection = self.authenticate(&**network, prompt).await?;
        loop {
            let offer = Offer {
                name: &self.name,
                sound: self.sound,
                volume: self.volume,
                delay: self.delay,
                ptp,
                ptp_failed: &|receiver| self.pairings.lacks_ptp(receiver),
            };
            let Authenticated {
                control,
                secret,
                hap,
            } = connection;
            let result = Live::establish(
                network.clone(),
                control,
                secret,
                hap,
                &offer,
                &mut *self.random,
            )
            .await;
            match result {
                Ok(mut live) => {
                    live.control.approval = None;
                    return Ok(live);
                }
                Err(SetupError::Other(e)) => return Err(e),
                Err(SetupError::Ptp { receiver, name }) => {
                    info!("{name} does not support PTP, using NTP");
                    if let Some(receiver) = receiver {
                        self.pairings.set_lacks_ptp(receiver);
                        self.save()?;
                    }
                    ptp = false;
                    connection = self.reconnect(&**network, &name).await?;
                }
            }
        }
    }

    async fn reconnect(&mut self, network: &dyn Network, name: &str) -> Result<Authenticated> {
        for pause in RETRY_PAUSES {
            sleep(pause).await;
            match timeout(RETRY_TIMEOUT, self.authenticate(network, None)).await {
                Ok(Err(e)) if e.kind() != ErrorKind::Unreachable => return Err(e),
                Ok(Ok(connection)) => return Ok(connection),
                Ok(Err(e)) => debug!("reconnecting: {e}"),
                Err(_) => debug!("reconnecting: no answer"),
            }
        }
        let message = format!("{name} does not accept a new connection");
        Err(Error::new(ErrorKind::Unreachable, message))
    }

    async fn open(&self, network: &dyn Network, prompt: Option<&Prompt>) -> Result<Control> {
        Control::open(
            network,
            self.target.addr,
            prompt.map(|p| p.approval.clone()),
        )
        .await
    }

    async fn authenticate(
        &mut self,
        network: &dyn Network,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let stored = self.pairings.find(self.target.lookup()).cloned();
        if let Some(receiver) = stored.as_ref().filter(|p| p.legacy) {
            let mut control = self.open(network, prompt).await?;
            let key = &receiver.peer.key;
            let random = &mut *self.random;
            let secret = pairing::verify_legacy(&mut control, &self.identity, key, random).await?;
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
            match self.without_code(network, stored.as_ref(), prompt).await {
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
        let receiver = loop {
            if let Some(receiver) = self.pair(network, prompt).await? {
                break receiver;
            }
            let _ = prompt.steps.send(Progress::WrongCode);
            sleep(PAIRING_BACK_OFF).await;
        };
        self.without_code(network, Some(&receiver), Some(prompt))
            .await
    }

    async fn without_code(
        &mut self,
        network: &dyn Network,
        stored: Option<&Pairing>,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let features = self.target.features();
        if stored.is_none() && features.is_some_and(Features::maybe_legacy_pairing) {
            match self.pair_legacy(network, prompt).await {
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
        let mut control = self.open(network, prompt).await?;
        let random = &mut *self.random;
        let secret = match stored {
            Some(p) => pairing::verify(&mut control, &self.identity, &p.peer, random).await?,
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
        network: &dyn Network,
        prompt: Option<&Prompt>,
    ) -> Result<Authenticated> {
        let mut control = self.open(network, prompt).await?;
        let key = pairing::setup_legacy(&mut control, &self.identity).await?;
        let peer = Peer {
            id: format!("legacy:{}", self.target.label()).into_bytes(),
            key,
        };
        self.pairings.insert(self.pairing(peer, None, true));
        self.save()?;
        let random = &mut *self.random;
        let secret = pairing::verify_legacy(&mut control, &self.identity, &key, random).await?;
        Ok(Authenticated {
            control,
            secret,
            hap: false,
        })
    }

    async fn pair(&mut self, network: &dyn Network, prompt: &Prompt) -> Result<Option<Pairing>> {
        let mut control = self.open(network, Some(prompt)).await?;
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
        let text = tokio::select! {
            biased;
            text = prompt.code(code) => text?,
            () = control.closed() => {
                let message = "the receiver no longer waits for the code";
                return Err(Error::new(ErrorKind::NotAccepted, message));
            }
        };
        let random = &mut *self.random;
        let identity = &self.identity;
        let peer =
            pairing::finish_with_code(&mut control, &challenge, &text, identity, random).await;
        let peer = match peer {
            Err(e) if e.kind() == ErrorKind::WrongCode => return Ok(None),
            peer => peer?,
        };
        let pairing = self.pairing(peer, info.and_then(|i| i.device_id), false);
        self.pairings.insert(pairing.clone());
        self.save()?;
        Ok(Some(pairing))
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
