use std::io::{ErrorKind, Read, Write};

pub(crate) use crate::wire::rtsp::{Headers, Request, Response, Version};

use crate::tvpipe::error::{Error, Result};

impl Response {
    pub fn error_for_status(self, what: &str) -> Result<Response> {
        if self.is_success() {
            return Ok(self);
        }
        let msg = format!("{what}: {:?} {} {}", self.version, self.status, self.reason);
        Err(match self.status {
            401 | 403 | 470 => Error::auth(msg),
            404 => Error::not_found(msg),
            _ => Error::protocol(msg),
        })
    }
}

pub struct Conn<S> {
    stream: S,
    buffer: Vec<u8>,
}

impl<S> Conn<S> {
    pub fn new(stream: S) -> Conn<S> {
        Conn {
            stream,
            buffer: Vec::new(),
        }
    }

    pub fn get_ref(&self) -> &S {
        &self.stream
    }

    pub fn get_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    pub fn buffered(&self) -> &[u8] {
        &self.buffer
    }

    #[cfg(test)]
    pub fn into_parts(self) -> (S, Vec<u8>) {
        (self.stream, self.buffer)
    }
}

impl<S: Read + Write> Conn<S> {
    #[cfg(test)]
    pub fn read_response(&mut self, _: bool) -> Result<Response> {
        self.read(Response::parse)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream
            .write_all(bytes)
            .and_then(|()| self.stream.flush())
            .map_err(|e| Error::io("http: write", e))
    }

    pub fn send_response(&mut self, resp: &Response) -> Result<()> {
        self.write(&resp.to_bytes()?)
    }

    pub fn request(&mut self, req: &Request) -> Result<Response> {
        self.write(&req.to_bytes()?)?;
        self.read(Response::parse)
    }

    pub fn read_request(&mut self) -> Result<Request> {
        self.read(Request::parse)
    }

    fn read<T>(
        &mut self,
        parse: impl Fn(&[u8]) -> crate::wire::Result<Option<(T, usize)>>,
    ) -> Result<T> {
        loop {
            if let Some((message, len)) = parse(&self.buffer)? {
                self.buffer.drain(..len);
                return Ok(message);
            }
            let mut chunk = [0; 16 << 10];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(Error::closed("http: connection closed")),
                Ok(n) => self.buffer.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::io("http: read", e)),
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::io::{Cursor, Read, Write};
    pub(crate) struct Duplex {
        pub input: Cursor<Vec<u8>>,
        pub output: Vec<u8>,
        pub piece: usize,
    }

    impl Duplex {
        pub(crate) fn new(input: &[u8]) -> Duplex {
            Duplex {
                input: Cursor::new(input.to_vec()),
                output: Vec::new(),
                piece: usize::MAX,
            }
        }
    }

    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.piece);
            self.input.read(&mut buf[..n])
        }
    }

    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
}
