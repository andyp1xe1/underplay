pub(crate) use crate::wire::tlv::{tag, Tlv as Tlv8};

use crate::tvpipe::error::{Error, Result};
pub mod method {
    pub const PAIR_SETUP: u8 = 0;
}
pub mod errors {
    pub const UNKNOWN: u8 = 0x01;
    pub const AUTHENTICATION: u8 = 0x02;
    pub const BACKOFF: u8 = 0x03;
    pub const MAX_PEERS: u8 = 0x04;
    pub const MAX_TRIES: u8 = 0x05;
    pub const UNAVAILABLE: u8 = 0x06;
    pub const BUSY: u8 = 0x07;
    pub fn name(code: u8) -> &'static str {
        match code {
            UNKNOWN => "unknown",
            AUTHENTICATION => "authentication failed",
            BACKOFF => "too many attempts, back off",
            MAX_PEERS => "no room for more pairings",
            MAX_TRIES => "too many authentication attempts",
            UNAVAILABLE => "pairing unavailable",
            BUSY => "busy with another pairing",
            _ => "unrecognized error",
        }
    }
}

pub trait TlvExt: Sized {
    fn with_u8(self, tag: u8, value: u8) -> Tlv8;
    fn get_u8(&self, tag: u8) -> Option<u8>;
    fn require(&self, tag: u8) -> Result<&[u8]>;
    fn state(&self) -> Option<u8>;
    fn check_error(&self) -> Result<()>;
    fn encode(&self) -> Vec<u8>;
    fn decode(data: &[u8]) -> Result<Tlv8>;
}

impl TlvExt for Tlv8 {
    fn with_u8(self, tag: u8, value: u8) -> Tlv8 {
        self.with(tag, [value])
    }

    fn get_u8(&self, tag: u8) -> Option<u8> {
        match self.get(tag) {
            Some([b]) => Some(*b),
            _ => None,
        }
    }

    fn require(&self, tag: u8) -> Result<&[u8]> {
        self.get(tag)
            .ok_or_else(|| Error::protocol(format!("tlv8: missing item of type 0x{tag:02x}")))
    }

    fn state(&self) -> Option<u8> {
        self.get_u8(tag::STATE)
    }

    fn check_error(&self) -> Result<()> {
        let Some(v) = self.get(tag::ERROR) else {
            return Ok(());
        };
        let code = v.first().copied().unwrap_or(0);
        let mut msg = format!("tlv8: peer error {code}: {}", errors::name(code));
        if let Some(delay) = self.get(tag::RETRY_DELAY) {
            let secs = delay.iter().rev().fold(0u64, |n, &b| n << 8 | b as u64);
            msg.push_str(&format!(" (retry in {secs} s)"));
        }
        Err(Error::auth(msg))
    }

    fn encode(&self) -> Vec<u8> {
        self.to_bytes()
    }

    fn decode(data: &[u8]) -> Result<Tlv8> {
        Ok(Tlv8::from_bytes(data)?)
    }
}
