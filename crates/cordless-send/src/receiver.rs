use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::airplay::discovery::Advertisement;
use crate::airplay::features::Features;
use crate::airplay::pairings::Lookup;
use crate::engine;
use crate::error::{Error, ErrorKind, Result};

const DEFAULT_PORT: u16 = 7000;

#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub(crate) addr: SocketAddr,
    pub(crate) advertised: Option<Advertisement>,
}

impl Target {
    pub(crate) fn label(&self) -> String {
        match &self.advertised {
            Some(a) => a.name.clone(),
            None => self.addr.to_string(),
        }
    }

    pub(crate) fn lookup(&self) -> Lookup<'_> {
        let a = self.advertised.as_ref();
        Lookup {
            public_key: a.and_then(|a| a.public_key.as_deref()),
            device_id: a.and_then(|a| a.device_id.as_deref()),
            name: a.map(|a| a.name.as_str()),
            address: self.addr.ip(),
        }
    }

    pub(crate) fn features(&self) -> Option<Features> {
        self.advertised.as_ref()?.features
    }

    pub(crate) fn check_access(&self) -> Result<()> {
        let label = self.label();
        let message = match &self.advertised {
            Some(a) if a.home_only => format!(
                "{label} accepts only members of its Apple Home; in the Home app, under Home \
                 Settings > Speakers & TV, set Allow Speaker & TV Access to \"Anyone On the \
                 Same Network\""
            ),
            Some(a) if a.owner_only => format!(
                "{label} accepts only its own user; on that Mac, under System Settings > \
                 General > AirDrop & Handoff, set Allow AirPlay for to \"Anyone on the same \
                 network\""
            ),
            _ => return Ok(()),
        };
        Err(Error::new(ErrorKind::NotAllowed, message))
    }
}

/// An AirPlay receiver that supports screen mirroring.
#[derive(Debug, Clone)]
pub struct Receiver {
    pub(crate) target: Target,
}

impl Receiver {
    /// Creates a receiver from `ip` or `ip:port`. The default port is 7000.
    pub fn at(address: &str) -> Result<Receiver> {
        let addr = address
            .parse::<IpAddr>()
            .map(|ip| SocketAddr::new(ip, DEFAULT_PORT))
            .or_else(|_| address.parse::<SocketAddr>())
            .map_err(|_| {
                Error::new(
                    ErrorKind::InvalidInput,
                    format!("{address:?} is not an IP address or ip:port"),
                )
            })?;
        Ok(Receiver {
            target: Target {
                addr,
                advertised: None,
            },
        })
    }

    /// Advertised name, or the address if created with [`Receiver::at`].
    pub fn name(&self) -> String {
        self.target.label()
    }

    /// Model identifier, e.g. `AppleTV11,1`.
    pub fn model(&self) -> Option<&str> {
        self.target.advertised.as_ref()?.model.as_deref()
    }

    /// Control connection address.
    pub fn address(&self) -> SocketAddr {
        self.target.addr
    }
}

impl From<Advertisement> for Receiver {
    fn from(advertised: Advertisement) -> Receiver {
        Receiver {
            target: Target {
                addr: advertised.addr,
                advertised: Some(advertised),
            },
        }
    }
}

/// Searches for a receiver by name, case-insensitively, for up to `time`.
///
/// Returns on the first match. Allow about 10 s: sleeping devices answer late.
pub fn find(name: &str, time: Duration) -> Result<Receiver> {
    let found = engine::block_on(engine::discovery::find(name, time))??;
    let missing = || Error::new(ErrorKind::NotFound, format!("no receiver named {name:?}"));
    found.map(Receiver::from).ok_or_else(missing)
}

/// Lists the receivers that answer within `time`, sorted by name.
///
/// Uses mDNS on the interface of the default route, from an ephemeral port and from
/// port 5353.
pub fn discover(time: Duration) -> Result<Vec<Receiver>> {
    let found = engine::block_on(engine::discovery::discover(time))??;
    let shown = found.into_iter().filter(Advertisement::shows_video);
    Ok(shown.map(Receiver::from).collect())
}
