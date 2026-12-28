//! Finding receivers.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::error::{Error, ErrorKind, Result};
use crate::tvpipe::airplay::pair::{Target, DEFAULT_PORT};
use crate::tvpipe::airplay::policy::{self, bit};
use crate::tvpipe::net::discover;

/// Something that can show video: an Apple TV, a TV or a Mac.
#[derive(Debug, Clone)]
pub struct Receiver {
    pub(crate) target: Target,
}

impl Receiver {
    /// A receiver at a known address, for networks where searching does not
    /// work. `address` is `192.168.1.20` or `192.168.1.20:7000`.
    pub fn at(address: &str) -> Result<Receiver> {
        let addr = address
            .parse::<IpAddr>()
            .map(|ip| SocketAddr::new(ip, DEFAULT_PORT))
            .or_else(|_| address.parse::<SocketAddr>())
            .map_err(|_| {
                Error::new(
                    ErrorKind::InvalidInput,
                    format!("{address:?} is not an address like 192.168.1.20"),
                )
            })?;
        Ok(Receiver {
            target: Target { addr, device: None },
        })
    }

    /// Its name, or its address when it was not found by searching.
    pub fn name(&self) -> String {
        self.target.label()
    }

    /// Its model, such as `AppleTV11,1`, if it says.
    pub fn model(&self) -> Option<&str> {
        self.target.txt()?.model.as_deref()
    }

    pub fn address(&self) -> SocketAddr {
        self.target.addr
    }
}

/// Looks for one receiver by name (upper and lower case are the same) and
/// returns as soon as it answers. A dozing device can take a while, so give
/// it about ten seconds.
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

/// Looks for receivers for `time` (three seconds find most).
/// Speakers and other devices without a screen are left out.
pub fn discover(time: Duration) -> Result<Vec<Receiver>> {
    let mut found: Vec<Receiver> = discover::discover(time, &[])?
        .into_iter()
        .filter_map(|device| {
            let service = device.airplay.as_ref()?;
            let shows_video = service
                .txt
                .features
                .is_none_or(|f| policy::has(f, bit::SCREEN_MIRRORING));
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
