use std::io::{self, Read, Write};

use crate::airplay::channel::Channel;
use crate::airplay::keys::ChannelKeys;

pub struct SecureStream<S> {
    inner: S,
    channel: Channel,
    plain: Vec<u8>,
    broken: bool,
}

impl<S> std::fmt::Debug for SecureStream<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecureStream")
    }
}

impl<S> SecureStream<S> {
    pub fn new(inner: S, keys: &ChannelKeys) -> SecureStream<S> {
        SecureStream {
            inner,
            channel: Channel::new(keys),
            plain: Vec::new(),
            broken: false,
        }
    }

    pub fn get_ref(&self) -> &S {
        &self.inner
    }

    pub fn into_inner(self) -> S {
        self.inner
    }
}

impl<S: Read> Read for SecureStream<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.plain.is_empty() && !buf.is_empty() {
            let mut chunk = [0; 4096];
            let n = self.inner.read(&mut chunk)?;
            if n == 0 {
                return if self.channel.has_partial_frame() {
                    Err(io::ErrorKind::UnexpectedEof.into())
                } else {
                    Ok(0)
                };
            }
            self.plain = self
                .channel
                .decrypt(&chunk[..n])
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.0))?;
        }
        let n = buf.len().min(self.plain.len());
        buf[..n].copy_from_slice(&self.plain[..n]);
        self.plain.drain(..n);
        Ok(n)
    }
}

impl<S: Write> Write for SecureStream<S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let wire = self.channel.encrypt(buf);
        self.inner
            .write_all(&wire)
            .inspect_err(|_| self.broken = true)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
