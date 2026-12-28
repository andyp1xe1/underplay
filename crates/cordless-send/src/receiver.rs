use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::airplay::features::{Feature, Features};
use crate::error::{Error, ErrorKind, Result};
use crate::tvpipe::airplay::pair::{Target, DEFAULT_PORT};
use crate::tvpipe::net::discover;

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
            target: Target { addr, device: None },
        })
    }

    /// Advertised name, or the address if created with [`Receiver::at`].
    pub fn name(&self) -> String {
        self.target.label()
    }

    /// Model identifier, e.g. `AppleTV11,1`.
    pub fn model(&self) -> Option<&str> {
        self.target.txt()?.model.as_deref()
    }

    /// Control connection address.
    pub fn address(&self) -> SocketAddr {
        self.target.addr
    }
}

/// Searches for a receiver by name, case-insensitively, for up to `time`.
///
/// Returns on the first match. Allow about 10 s: sleeping devices answer late.
pub fn find(name: &str, time: Duration) -> Result<Receiver> {
    let missing = || Error::new(ErrorKind::NotFound, format!("no receiver named {name:?}"));
    let device = discover::resolve(name, time, &[])?.ok_or_else(missing)?;
    let service = device.airplay.as_ref().ok_or_else(missing)?;
    Ok(Receiver {
        target: Target {
            addr: SocketAddr::new(service.endpoint.addr(), service.endpoint.port),
            device: Some(device),
        },
    })
}

/// Lists the receivers that answer within `time`, sorted by name.
///
/// Uses mDNS on every default-route interface, from an ephemeral port and from
/// port 5353.
pub fn discover(time: Duration) -> Result<Vec<Receiver>> {
    let mut found: Vec<Receiver> = discover::discover(time, &[])?
        .into_iter()
        .filter_map(|device| {
            let service = device.airplay.as_ref()?;
            let shows_video = service
                .txt
                .features
                .is_none_or(|f| Features(f).has(Feature::ScreenMirroring));
            let addr = SocketAddr::new(service.endpoint.addr(), service.endpoint.port);
            shows_video.then_some(Receiver {
                target: Target {
                    addr,
                    device: Some(device),
                },
            })
        })
        .collect();
    found.sort_by_key(|r| r.name().to_lowercase());
    Ok(found)
}
