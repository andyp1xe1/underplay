use std::io::{self, Read, Write};
use std::net::TcpStream;

use crate::airplay::channel::Channel;
use crate::airplay::keys::ChannelKeys;
use crate::wire;
use crate::wire::rtsp::{Request, Response};

pub(crate) struct Conn {
    stream: TcpStream,
    channel: Option<Channel>,
    received: Vec<u8>,
}

impl Conn {
    pub(crate) fn new(stream: TcpStream) -> Conn {
        Conn {
            stream,
            channel: None,
            received: Vec::new(),
        }
    }

    pub(crate) fn encrypt(&mut self, keys: &ChannelKeys) {
        assert!(
            self.received.is_empty(),
            "data after the last plain request"
        );
        self.channel = Some(Channel::new(keys));
    }

    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        match &mut self.channel {
            Some(c) => self.stream.write_all(&c.encrypt(data)),
            None => self.stream.write_all(data),
        }
    }

    fn read<T>(
        &mut self,
        parse: impl Fn(&[u8]) -> wire::Result<Option<(T, usize)>>,
    ) -> io::Result<T> {
        loop {
            if let Some((message, len)) = parse(&self.received).unwrap() {
                self.received.drain(..len);
                return Ok(message);
            }
            let mut chunk = [0; 4096];
            let n = self.stream.read(&mut chunk)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            match &mut self.channel {
                Some(c) => self.received.extend(c.decrypt(&chunk[..n]).unwrap()),
                None => self.received.extend_from_slice(&chunk[..n]),
            }
        }
    }

    pub(crate) fn read_request(&mut self) -> io::Result<Request> {
        self.read(Request::parse)
    }

    pub(crate) fn respond(&mut self, response: &Response) -> io::Result<()> {
        self.write(&response.to_bytes().unwrap())
    }

    pub(crate) fn request(&mut self, request: &Request) -> io::Result<Response> {
        self.write(&request.to_bytes().unwrap())?;
        self.read(Response::parse)
    }
}
