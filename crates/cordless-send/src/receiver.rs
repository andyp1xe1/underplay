use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::airplay::discovery::Advertisement;
use crate::engine::target::Target;
use crate::engine::{self, cancellable};
use crate::error::{Error, ErrorKind, Result};

const DEFAULT_PORT: u16 = 7000;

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
pub fn find(name: &str, time: Duration, cancel: &CancellationToken) -> Result<Receiver> {
    let found = engine::block_on(|| cancellable(cancel, engine::discovery::find(name, time)))??;
    let missing = || Error::new(ErrorKind::NotFound, format!("no receiver named {name:?}"));
    found.map(Receiver::from).ok_or_else(missing)
}

/// Lists the receivers that answer within `time`, sorted by name.
///
/// Uses mDNS on the interface of the default route, from an ephemeral port and from
/// port 5353.
pub fn discover(time: Duration, cancel: &CancellationToken) -> Result<Vec<Receiver>> {
    let found = engine::block_on(|| cancellable(cancel, engine::discovery::discover(time)))??;
    let shown = found.into_iter().filter(Advertisement::shows_video);
    Ok(shown.map(Receiver::from).collect())
}
