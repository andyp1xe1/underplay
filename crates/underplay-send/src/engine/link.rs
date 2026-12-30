use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::network::Stream;
use crate::airplay::channel::Channel;
use crate::airplay::keys::ChannelKeys;
use crate::error::{Error, Result};
use crate::wire;

pub(crate) type Parser<T> = fn(&[u8]) -> wire::Result<Option<(T, usize)>>;

pub(crate) struct Link {
    stream: Box<dyn Stream>,
    channel: Option<Channel>,
    received: Vec<u8>,
}

impl Link {
    pub(crate) fn new(stream: Box<dyn Stream>, keys: Option<&ChannelKeys>) -> Link {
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
            if !self.receive().await? {
                return Ok(None);
            }
        }
    }

    pub(crate) async fn receive(&mut self) -> Result<bool> {
        let mut chunk = [0; 4096];
        let n = self.stream.read(&mut chunk).await?;
        match &mut self.channel {
            Some(c) => self.received.extend(c.decrypt(&chunk[..n])?),
            None => self.received.extend_from_slice(&chunk[..n]),
        }
        Ok(n > 0)
    }
}
