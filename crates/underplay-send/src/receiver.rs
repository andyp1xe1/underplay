use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::airplay::discovery::Advertisement;
use crate::engine::target::Target;
use crate::engine::{self, cancellable};
use crate::error::{Error, ErrorKind, Result};

const DEFAULT_PORT: u16 = 7000;

/// An AirPlay receiver that supports screen mirroring.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Lists the receivers now and each time one appears, changes or disappears. See [`watch`].
///
/// Ends when it is dropped or cancelled.
pub struct Receivers {
    lists: mpsc::Receiver<Vec<Receiver>>,
    cancel: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl Iterator for Receivers {
    type Item = Vec<Receiver>;

    fn next(&mut self) -> Option<Vec<Receiver>> {
        self.lists.recv().ok()
    }
}

impl Drop for Receivers {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Listens for receivers until the result is dropped or `cancel` is used.
///
/// Each list is complete and sorted by name. The first one is empty. Receivers that are switched off
/// disappear at once if they say so, otherwise after about 100 s. Without a network, the list is
/// empty until there is one.
pub fn watch(cancel: &CancellationToken) -> Result<Receivers> {
    let cancel = cancel.child_token();
    let (output, lists) = mpsc::channel();
    let thread = engine::watch(cancel.clone(), move |found| {
        let shown = found.into_iter().filter(Advertisement::shows_video);
        let _ = output.send(shown.map(Receiver::from).collect());
    })?;
    Ok(Receivers {
        lists,
        cancel,
        thread: Some(thread),
    })
}
