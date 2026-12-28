use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{ErrorKind, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::rc::Rc;
use std::task::{Context, Poll};

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::engine::network::{Connecting, Connection, Network, Socket, SystemNetwork};

const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const STREAM_BUFFER: usize = 256 << 10;

pub(crate) trait Host: Network {
    fn listen(&self) -> (u16, UnboundedReceiver<Connection>);
}

type Datagram = (Vec<u8>, SocketAddr);

#[derive(Default)]
struct Ports {
    last: Cell<u16>,
    listeners: RefCell<HashMap<u16, UnboundedSender<Connection>>>,
    sockets: RefCell<HashMap<u16, UnboundedSender<Datagram>>>,
}

impl Ports {
    fn next(&self) -> SocketAddr {
        self.last.set(self.last.get().max(999) + 1);
        SocketAddr::new(LOCALHOST, self.last.get())
    }
}

#[derive(Clone, Default)]
pub(crate) struct Memory(Rc<Ports>);

impl Network for Memory {
    fn connect(&self, to: SocketAddr) -> Connecting<'_> {
        Box::pin(async move {
            let (ours, theirs) = tokio::io::duplex(STREAM_BUFFER);
            let local = self.0.next();
            let theirs = Connection {
                stream: Box::new(theirs),
                local: to,
                peer: local,
            };
            let listeners = self.0.listeners.borrow();
            let accepted = listeners.get(&to.port()).map(|l| l.send(theirs));
            if !matches!(accepted, Some(Ok(()))) {
                return Err(ErrorKind::ConnectionRefused.into());
            }
            Ok(Connection {
                stream: Box::new(ours),
                local,
                peer: to,
            })
        })
    }

    fn bind(&self, _: IpAddr, port: u16) -> Result<Rc<dyn Socket>> {
        let port = if port == 0 {
            self.0.next().port()
        } else {
            port
        };
        self.0.last.set(self.0.last.get().max(port));
        let (sender, received) = unbounded_channel();
        self.0.sockets.borrow_mut().insert(port, sender);
        Ok(Rc::new(MemorySocket {
            port,
            ports: self.0.clone(),
            received: RefCell::new(received),
        }))
    }
}

impl Host for Memory {
    fn listen(&self) -> (u16, UnboundedReceiver<Connection>) {
        let port = self.0.next().port();
        let (sender, accepted) = unbounded_channel();
        self.0.listeners.borrow_mut().insert(port, sender);
        (port, accepted)
    }
}

struct MemorySocket {
    port: u16,
    ports: Rc<Ports>,
    received: RefCell<UnboundedReceiver<Datagram>>,
}

impl Drop for MemorySocket {
    fn drop(&mut self) {
        self.ports.sockets.borrow_mut().remove(&self.port);
    }
}

impl Socket for MemorySocket {
    fn port(&self) -> u16 {
        self.port
    }

    fn poll_send(&self, _: &mut Context<'_>, data: &[u8], to: SocketAddr) -> Poll<Result<()>> {
        if let Some(socket) = self.ports.sockets.borrow().get(&to.port()) {
            let _ = socket.send((data.to_vec(), SocketAddr::new(LOCALHOST, self.port)));
        }
        Poll::Ready(Ok(()))
    }

    fn poll_receive(
        &self,
        cx: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<Result<(usize, SocketAddr)>> {
        let received = self.received.borrow_mut().poll_recv(cx);
        received.map(|datagram| {
            let (data, from) = datagram.ok_or(ErrorKind::BrokenPipe)?;
            buffer[..data.len()].copy_from_slice(&data);
            Ok((data.len(), from))
        })
    }
}

impl Host for SystemNetwork {
    fn listen(&self) -> (u16, UnboundedReceiver<Connection>) {
        let listener = std::net::TcpListener::bind((LOCALHOST, 0)).unwrap();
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
