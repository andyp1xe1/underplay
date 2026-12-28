use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::time::sleep_until;

use super::now;
use crate::airplay::discovery::{Advertisement, Browser};
use crate::error::{Error, ErrorKind, Result};

const MDNS: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(GROUP), PORT);
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
const TTL: u32 = 255;
const MAX_PACKET: usize = 9000;

// Any address outside the local network. Nothing is sent to it.
const REMOTE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

pub(crate) struct Sockets {
    to: SocketAddr,
    own: UdpSocket,
    shared: Option<UdpSocket>,
}

impl Sockets {
    async fn open() -> Result<Sockets> {
        let local = local_address().await?;
        let own = UdpSocket::bind((local, 0)).await?;
        own.set_multicast_ttl_v4(TTL)?;
        let shared = shared_socket(local)
            .inspect_err(|e| debug!("mDNS port not available: {e}"))
            .ok();
        Ok(Sockets {
            to: MDNS,
            own,
            shared,
        })
    }

    async fn send(&self, packet: &[u8]) {
        for socket in [Some(&self.own), self.shared.as_ref()]
            .into_iter()
            .flatten()
        {
            if let Err(e) = socket.send_to(packet, self.to).await {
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
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.bind(&SHARED_ADDRESS.into())?;
    socket.join_multicast_v4(&GROUP, &local)?;
    socket.set_multicast_if_v4(&local)?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

async fn receive(socket: Option<&UdpSocket>, buffer: &mut [u8]) -> usize {
    let Some(socket) = socket else {
        return std::future::pending().await;
    };
    match socket.recv_from(buffer).await {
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
    let end = now() + limit;
    let (mut a, mut b) = (vec![0; MAX_PACKET], vec![0; MAX_PACKET]);
    loop {
        for query in browser.queries(now()) {
            sockets.send(&query).await;
        }
        let wake = browser.next_query().min(end);
        let packet = tokio::select! {
            len = receive(Some(&sockets.own), &mut a) => &a[..len],
            len = receive(sockets.shared.as_ref(), &mut b) => &b[..len],
            () = sleep_until(wake.into()) => {
                if now() >= end {
                    return browser;
                }
                continue;
            }
        };
        if let Err(e) = browser.receive(packet) {
            trace!("{}", e.0);
        }
        if found(&browser) {
            return browser;
        }
    }
}

pub(crate) async fn discover(limit: Duration) -> Result<Vec<Advertisement>> {
    let sockets = Sockets::open().await?;
    Ok(browse(&sockets, limit, |_| false).await.receivers())
}

pub(crate) async fn find(name: &str, limit: Duration) -> Result<Option<Advertisement>> {
    let sockets = Sockets::open().await?;
    let browser = browse(&sockets, limit, |b| b.find(name).is_some()).await;
    Ok(browser.find(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vectors;

    async fn local() -> UdpSocket {
        UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap()
    }

    #[tokio::test]
    async fn finds_a_receiver_as_soon_as_it_answers() {
        let responder = local().await;
        let sockets = Sockets {
            to: responder.local_addr().unwrap(),
            own: local().await,
            shared: Some(local().await),
        };
        let answer = async {
            let mut buffer = [0; 512];
            let (len, from) = responder.recv_from(&mut buffer).await.unwrap();
            assert!(buffer[..len].windows(8).any(|w| w == b"_airplay"));
            responder.send_to(b"garbage", from).await.unwrap();
            for (_, packet) in vectors::captured_packets() {
                responder.send_to(&packet, from).await.unwrap();
            }
        };
        let start = now();
        let name = "Livingroom (2)";
        let limit = Duration::from_secs(20);
        let (browser, ()) =
            tokio::join!(browse(&sockets, limit, |b| b.find(name).is_some()), answer);
        assert!(browser.find(name).is_some());
        assert!(now() - start < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn stops_at_the_limit() {
        let responder = local().await;
        let sockets = Sockets {
            to: responder.local_addr().unwrap(),
            own: local().await,
            shared: None,
        };
        let limit = Duration::from_millis(50);
        let browser = browse(&sockets, limit, |_| false).await;
        assert!(browser.receivers().is_empty());
    }
}
