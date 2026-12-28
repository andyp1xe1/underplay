use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::airplay::channel::Channel;
use crate::airplay::keys::ChannelKeys;
use crate::error::{Error, ErrorKind, Result};
use crate::wire;

pub(crate) type Parser<T> = fn(&[u8]) -> wire::Result<Option<(T, usize)>>;

pub(crate) async fn connect(addr: SocketAddr, limit: Duration) -> Result<TcpStream> {
    let failed = |why: &str| {
        let message = format!("cannot connect to {addr}: {why}");
        Error::new(ErrorKind::Unreachable, message)
    };
    let stream = timeout(limit, TcpStream::connect(addr))
        .await
        .map_err(|_| failed("timed out"))?
        .map_err(|e| failed(&e.to_string()))?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

pub(crate) struct Link {
    pub(crate) stream: TcpStream,
    channel: Option<Channel>,
    received: Vec<u8>,
}

impl Link {
    pub(crate) fn new(stream: TcpStream, keys: Option<&ChannelKeys>) -> Link {
        Link {
            stream,
            channel: keys.map(Channel::new),
            received: Vec::new(),
        }
    }

    pub(crate) fn encrypt(&mut self, keys: &ChannelKeys) -> Result<()> {
        if !self.received.is_empty() {
            return Err(Error::protocol("unexpected data before encryption"));
        }
        self.channel = Some(Channel::new(keys));
        Ok(())
    }

    pub(crate) async fn write(&mut self, data: &[u8]) -> Result<()> {
        match &mut self.channel {
            Some(c) => self.stream.write_all(&c.encrypt(data)).await?,
            None => self.stream.write_all(data).await?,
        }
        Ok(())
    }

    pub(crate) async fn read<T>(&mut self, parse: Parser<T>) -> Result<Option<T>> {
        loop {
            if let Some((message, len)) = parse(&self.received)? {
                self.received.drain(..len);
                return Ok(Some(message));
            }
            let mut chunk = [0; 4096];
            let n = self.stream.read(&mut chunk).await?;
            if n == 0 {
                return Ok(None);
            }
            match &mut self.channel {
                Some(c) => self.received.extend(c.decrypt(&chunk[..n])?),
                None => self.received.extend_from_slice(&chunk[..n]),
            }
        }
    }
}
