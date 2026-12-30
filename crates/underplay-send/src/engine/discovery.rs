use std::net::{Ipv4Addr, SocketAddr};
use std::rc::Rc;
use std::time::Duration;

use socket2::{Domain, Protocol, Type};
use tokio::net::UdpSocket;
use tokio::time::sleep_until;

use super::network::{Socket, SystemSocket};
use super::now;
use crate::airplay::discovery::{Advertisement, Browser};
use crate::error::{Error, ErrorKind, Result};

const MDNS: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(GROUP), PORT);
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
const TTL: u32 = 255;
const MAX_PACKET: usize = 9000;

const CHECK_NETWORK_EVERY: Duration = Duration::from_secs(3);
const FOREVER: Duration = Duration::from_secs(1 << 30);

// Any address outside the local network. Nothing is sent to it.
const REMOTE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

pub(crate) struct Sockets {
    to: SocketAddr,
    own: Rc<dyn Socket>,
    shared: Option<Rc<dyn Socket>>,
}

impl Sockets {
    async fn open(local: Ipv4Addr) -> Result<Sockets> {
        let own = UdpSocket::bind((local, 0)).await?;
        own.set_multicast_ttl_v4(TTL)?;
        let shared = match shared_socket(local) {
            Ok(socket) => Some(Rc::new(SystemSocket { port: PORT, socket }) as Rc<dyn Socket>),
            Err(e) => {
                debug!("mDNS port not available: {e}");
                None
            }
        };
        Ok(Sockets {
            to: MDNS,
            own: Rc::new(SystemSocket {
                port: own.local_addr()?.port(),
                socket: own,
            }),
            shared,
        })
    }

    async fn send(&self, packet: &[u8]) {
        for socket in [Some(&self.own), self.shared.as_ref()]
            .into_iter()
            .flatten()
        {
            if let Err(e) = socket.send(packet, self.to).await {
                debug!("mDNS query: {e}");
            }
        }
    }
}

async fn local_address() -> Result<Ipv4Addr> {
    for remote in [REMOTE, GROUP] {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        if socket.connect((remote, PORT)).await.is_err() {
            continue;
        }
        if let SocketAddr::V4(local) = socket.local_addr()? {
            if !local.ip().is_loopback() && !local.ip().is_unspecified() {
                return Ok(*local.ip());
            }
        }
    }
    let message = "not connected to a network";
    Err(Error::new(ErrorKind::Unreachable, message))
}

// Firewalls often drop replies to other ports.
const SHARED_ADDRESS: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::UNSPECIFIED), PORT);

fn shared_socket(local: Ipv4Addr) -> std::io::Result<UdpSocket> {
    let socket = socket2::Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.bind(&SHARED_ADDRESS.into())?;
    socket.join_multicast_v4(&GROUP, &local)?;
    socket.set_multicast_if_v4(&local)?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

async fn receive(socket: Option<&Rc<dyn Socket>>, buffer: &mut [u8]) -> usize {
    let Some(socket) = socket else {
        return std::future::pending().await;
    };
    match socket.receive(buffer).await {
        Ok((len, _)) => len,
        Err(_) => 0,
    }
}

async fn browse(
    sockets: &Sockets,
    limit: Duration,
    mut found: impl FnMut(&Browser) -> bool,
) -> Browser {
    let mut browser = Browser::new(now());
    let end = now() + limit.min(FOREVER);
    let (mut a, mut b) = (vec![0; MAX_PACKET], vec![0; MAX_PACKET]);
    loop {
        let queries = browser.queries(now());
        if found(&browser) {
            return browser;
        }
        for query in queries {
            sockets.send(&query).await;
        }
        let wake = browser.next_query().min(end);
        let packet = tokio::select! {
            biased;
            len = receive(Some(&sockets.own), &mut a) => &a[..len],
            len = receive(sockets.shared.as_ref(), &mut b) => &b[..len],
            () = sleep_until(wake.into()) => {
                if now() >= end {
                    return browser;
                }
                continue;
            }
        };
        if let Err(e) = browser.receive(packet, now()) {
            trace!("{}", e.0);
        }
    }
}

pub(crate) async fn discover(limit: Duration) -> Result<Vec<Advertisement>> {
    let sockets = Sockets::open(local_address().await?).await?;
    Ok(browse(&sockets, limit, |_| false).await.receivers())
}

pub(crate) async fn find(name: &str, limit: Duration) -> Result<Option<Advertisement>> {
    let sockets = Sockets::open(local_address().await?).await?;
    let browser = browse(&sockets, limit, |b| b.find(name).is_some()).await;
    Ok(browser.find(name))
}

pub(crate) async fn watch(mut changed: impl FnMut(Vec<Advertisement>)) {
    let mut last = None;
    let mut report = |receivers: Vec<Advertisement>| {
        if last.as_ref() != Some(&receivers) {
            last = Some(receivers.clone());
            changed(receivers);
        }
    };
    loop {
        let local = local_address().await.ok();
        let sockets = match local {
            Some(local) => Sockets::open(local).await.ok(),
            None => None,
        };
        let moved = async {
            loop {
                sleep_until((now() + CHECK_NETWORK_EVERY).into()).await;
                if sockets.is_none() || local_address().await.ok() != local {
                    return;
                }
            }
        };
        let Some(sockets) = &sockets else {
            report(Vec::new());
            moved.await;
            continue;
        };
        let watched = browse(sockets, FOREVER, |browser| {
            report(browser.receivers());
            false
        });
        tokio::select! {
            _ = watched => {}
            () = moved => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::network::Network;
    use crate::testing::network::Memory;
    use crate::testing::vectors;

    fn sockets(network: &Memory) -> (Rc<dyn Socket>, Sockets) {
        let bind = || network.bind(Ipv4Addr::LOCALHOST.into(), 0).unwrap();
        let responder = bind();
        let sockets = Sockets {
            to: (Ipv4Addr::LOCALHOST, responder.port()).into(),
            own: bind(),
            shared: Some(bind()),
        };
        (responder, sockets)
    }

    #[tokio::test(start_paused = true)]
    async fn finds_a_receiver_as_soon_as_it_answers() {
        let (responder, sockets) = sockets(&Memory::default());
        let answer = async {
            let mut buffer = [0; 512];
            let (len, from) = responder.receive(&mut buffer).await.unwrap();
            assert!(buffer[..len].windows(8).any(|w| w == b"_airplay"));
            tokio::time::sleep(Duration::from_secs(4)).await;
            responder.send(b"garbage", from).await.unwrap();
            for (_, packet) in vectors::captured_packets() {
                responder.send(&packet, from).await.unwrap();
            }
        };
        let start = now();
        let name = "Livingroom (2)";
        let limit = Duration::from_secs(20);
        let found = browse(&sockets, limit, |b| b.find(name).is_some());
        let (browser, ()) = tokio::join!(found, answer);
        assert!(browser.find(name).is_some());
        assert_eq!((now() - start).as_secs(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn stops_at_the_limit() {
        let (_, sockets) = sockets(&Memory::default());
        let start = now();
        let limit = Duration::from_secs(10);
        assert!(browse(&sockets, limit, |_| false)
            .await
            .receivers()
            .is_empty());
        assert_eq!((now() - start).as_secs(), 10);
    }
}
