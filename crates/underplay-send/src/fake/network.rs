use std::net::{IpAddr, Ipv4Addr};

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

use crate::engine::network::{Connection, Network, SystemNetwork};

pub(crate) const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

pub(crate) trait Host: Network {
    fn listen(&self, address: IpAddr) -> (u16, UnboundedReceiver<Connection>);
}

impl Host for SystemNetwork {
    fn listen(&self, address: IpAddr) -> (u16, UnboundedReceiver<Connection>) {
        let listener = std::net::TcpListener::bind((address, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let (sender, accepted) = unbounded_channel();
        tokio::task::spawn_local(async move {
            while let Ok((stream, peer)) = listener.accept().await {
                let connection = Connection {
                    local: stream.local_addr().unwrap(),
                    peer,
                    stream: Box::new(stream),
                };
                if sender.send(connection).is_err() {
                    return;
                }
            }
        });
        (port, accepted)
    }
}
