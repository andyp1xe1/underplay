use std::future::Future;
use std::io::Result;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

use crate::error::{Error, ErrorKind};

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin {}

impl<T: AsyncRead + AsyncWrite + Unpin> Stream for T {}

pub(crate) struct Connection {
    pub(crate) stream: Box<dyn Stream>,
    pub(crate) local: SocketAddr,
    pub(crate) peer: SocketAddr,
}

pub(crate) type Connecting<'a> = Pin<Box<dyn Future<Output = Result<Connection>> + 'a>>;

pub(crate) trait Socket {
    fn port(&self) -> u16;
    fn poll_send(&self, cx: &mut Context<'_>, data: &[u8], to: SocketAddr) -> Poll<Result<()>>;
    fn poll_receive(
        &self,
        cx: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<Result<(usize, SocketAddr)>>;
}

impl dyn Socket + '_ {
    pub(crate) async fn send(&self, data: &[u8], to: SocketAddr) -> Result<()> {
        std::future::poll_fn(|cx| self.poll_send(cx, data, to)).await
    }

    pub(crate) async fn receive(&self, buffer: &mut [u8]) -> Result<(usize, SocketAddr)> {
        std::future::poll_fn(|cx| self.poll_receive(cx, buffer)).await
    }
}

pub(crate) trait Network {
    fn connect(&self, to: SocketAddr) -> Connecting<'_>;
    fn bind(&self, address: IpAddr, port: u16) -> Result<Rc<dyn Socket>>;
}

impl dyn Network + '_ {
    pub(crate) async fn connect_within(
        &self,
        to: SocketAddr,
        limit: Duration,
    ) -> std::result::Result<Connection, Error> {
        let failed = |why: &str| {
            let message = format!("cannot connect to {to}: {why}");
            Error::new(ErrorKind::Unreachable, message)
        };
        timeout(limit, self.connect(to))
            .await
            .map_err(|_| failed("timed out"))?
            .map_err(|e| failed(&e.to_string()))
    }
}

pub(crate) struct SystemNetwork;

impl Network for SystemNetwork {
    fn connect(&self, to: SocketAddr) -> Connecting<'_> {
        Box::pin(async move {
            let stream = TcpStream::connect(to).await?;
            stream.set_nodelay(true)?;
            Ok(Connection {
                local: stream.local_addr()?,
                peer: stream.peer_addr()?,
                stream: Box::new(stream),
            })
        })
    }

    fn bind(&self, address: IpAddr, port: u16) -> Result<Rc<dyn Socket>> {
        let socket = std::net::UdpSocket::bind((address, port))?;
        socket.set_nonblocking(true)?;
        Ok(Rc::new(SystemSocket {
            port: socket.local_addr()?.port(),
            socket: UdpSocket::from_std(socket)?,
        }))
    }
}

pub(crate) struct SystemSocket {
    pub(crate) port: u16,
    pub(crate) socket: UdpSocket,
}

impl Socket for SystemSocket {
    fn port(&self) -> u16 {
        self.port
    }

    fn poll_send(&self, cx: &mut Context<'_>, data: &[u8], to: SocketAddr) -> Poll<Result<()>> {
        self.socket.poll_send_to(cx, data, to).map_ok(drop)
    }

    fn poll_receive(
        &self,
        cx: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<Result<(usize, SocketAddr)>> {
        let mut buffer = ReadBuf::new(buffer);
        let from = self.socket.poll_recv_from(cx, &mut buffer);
        from.map_ok(|from| (buffer.filled().len(), from))
    }
}
