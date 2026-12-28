use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::airplay::features::{Feature, Features};
use crate::error::{Error, ErrorKind, Result};
use crate::tvpipe::airplay::credentials::Query;
use crate::tvpipe::airplay::discovery::AirPlayTxt;
use crate::tvpipe::net::device::Device;
use crate::tvpipe::net::discover;

const DEFAULT_PORT: u16 = 7000;

#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub(crate) addr: SocketAddr,
    pub(crate) device: Option<Device>,
}

impl Target {
    pub(crate) fn label(&self) -> String {
        match &self.device {
            Some(d) => d.name.clone(),
            None => self.addr.to_string(),
        }
    }

    fn txt(&self) -> Option<&AirPlayTxt> {
        let device = self.device.as_ref()?;
        let service = device.airplay.as_ref().or(device.raop.as_ref())?;
        Some(&service.txt)
    }

    pub(crate) fn query(&self) -> Query<'_> {
        Query {
            public_key: self.txt().and_then(|t| t.pk.as_deref()),
            device_id: self.txt().and_then(|t| t.deviceid.as_deref()),
            names: self.device.as_ref().map(Device::names).unwrap_or_default(),
            addr: None,
        }
    }

    pub(crate) fn device_id(&self) -> Option<String> {
        self.txt()?.deviceid.clone()
    }

    pub(crate) fn features(&self) -> Option<Features> {
        self.txt()?.features.map(Features)
    }

    pub(crate) fn requires_pin(&self) -> bool {
        self.txt().is_some_and(AirPlayTxt::pin_required)
    }

    pub(crate) fn password_is_pin(&self) -> bool {
        self.txt().is_some_and(AirPlayTxt::password_is_pin)
    }

    pub(crate) fn check_access(&self) -> Result<()> {
        let label = self.label();
        let message = match self.txt() {
            Some(t) if t.home_only() => format!(
                "{label} accepts only members of its Apple Home; in the Home app, under Home \
                 Settings > Speakers & TV, set Allow Speaker & TV Access to \"Anyone On the \
                 Same Network\""
            ),
            Some(t) if t.owner_only() => format!(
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
