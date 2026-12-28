//! `tvpipe discover` and `--to NAME` resolution (ARCHITECTURE.md,
//! "Discovery").

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use super::device::{self, Device};
use super::iface;
use super::mdns::{self, BrowseOptions, Cache};
use crate::tvpipe::error::Result;

/// Browses for `timeout` and returns the merged devices.
pub fn discover(timeout: Duration, interfaces: &[Ipv4Addr]) -> Result<Vec<Device>> {
    let cache = browse(timeout, interfaces, |_| false)?;
    Ok(device::devices(&cache))
}

/// Resolves `--to QUERY`. An address is returned without browsing as a
/// bare device-less hint (`Ok(None)`); otherwise browses until a device
/// with exactly that name shows up (or the timeout passes), then applies
/// [`device::select`].
pub fn resolve(query: &str, timeout: Duration, interfaces: &[Ipv4Addr]) -> Result<Option<Device>> {
    if query.parse::<IpAddr>().is_ok() {
        return Ok(None);
    }
    let q = query.to_lowercase();
    let cache = browse(timeout, interfaces, |cache| {
        device::devices(cache)
            .iter()
            .any(|d| d.names().iter().any(|n| n.to_lowercase() == q))
    })?;
    let devices = device::devices(&cache);
    device::select(&devices, query).cloned().map(Some)
}

fn browse(
    timeout: Duration,
    interfaces: &[Ipv4Addr],
    done: impl FnMut(&Cache) -> bool,
) -> Result<Cache> {
    let opts = BrowseOptions {
        services: device::services(),
        interfaces: iface::browse_addrs(interfaces),
        timeout,
        target: BrowseOptions::MDNS,
    };
    mdns::browse(&opts, done)
}
