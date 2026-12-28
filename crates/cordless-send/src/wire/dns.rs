// RFC 1035 messages with the record types used by DNS-SD (RFC 6763).

use std::net::{Ipv4Addr, Ipv6Addr};

use super::{Malformed, Result};

pub(crate) const A: u16 = 1;
pub(crate) const PTR: u16 = 12;
pub(crate) const TXT: u16 = 16;
const AAAA: u16 = 28;
pub(crate) const SRV: u16 = 33;

const INTERNET: u16 = 1;
const RESPONSE: u16 = 0x8000;
const RESPONSE_CODE: u16 = 0xf;
const POINTER: u8 = 0xc0;
const MAX_NAME: usize = 255;

const TRUNCATED: Malformed = Malformed("dns: truncated message");

#[derive(Debug, Clone, Default)]
pub(crate) struct Name(Vec<String>);

impl PartialEq for Name {
    fn eq(&self, other: &Name) -> bool {
        self.0.len() == other.0.len()
            && self
                .0
                .iter()
                .zip(&other.0)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
    }
}

impl Eq for Name {}

impl Name {
    pub(crate) fn new(labels: &[&str]) -> Name {
        Name(labels.iter().map(|&l| l.to_owned()).collect())
    }

    pub(crate) fn first_label(&self) -> &str {
        self.0.first().map_or("", |l| l)
    }

    fn write(&self, out: &mut Vec<u8>) {
        for label in &self.0 {
            let label = &label.as_bytes()[..label.len().min(63)];
            out.push(label.len() as u8);
            out.extend(label);
        }
        out.push(0);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Data {
    A(Ipv4Addr),
    Aaaa(Ipv6Addr),
    Ptr(Name),
    Srv { port: u16, target: Name },
    Txt(Vec<(String, String)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) name: Name,
    pub(crate) ttl: u32,
    pub(crate) data: Data,
}

pub(crate) fn query(id: u16, name: &Name, kind: u16) -> Vec<u8> {
    let header: [u16; 6] = [id, 0, 1, 0, 0, 0];
    let mut out: Vec<u8> = header.iter().flat_map(|n| n.to_be_bytes()).collect();
    name.write(&mut out);
    out.extend(kind.to_be_bytes());
    out.extend(INTERNET.to_be_bytes());
    out
}

pub(crate) fn parse_response(message: &[u8]) -> Result<Vec<Record>> {
    let mut r = Reader { message, at: 2 };
    let flags = r.u16()?;
    let questions = r.u16()?;
    let records = r.u16()? as u32 + r.u16()? as u32 + r.u16()? as u32;
    if flags & RESPONSE == 0 || flags & RESPONSE_CODE != 0 {
        return Ok(Vec::new());
    }
    for _ in 0..questions {
        r.name()?;
        r.take(4)?;
    }
    let mut out = Vec::new();
    for _ in 0..records {
        out.extend(r.record()?);
    }
    Ok(out)
}

struct Reader<'a> {
    message: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let bytes = self.message.get(self.at..self.at + len).ok_or(TRUNCATED)?;
        self.at += len;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let bytes = self.take(N)?;
        bytes.try_into().map_err(|_| TRUNCATED)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn name(&mut self) -> Result<Name> {
        let mut labels = Vec::new();
        let (mut at, mut limit, mut end) = (self.at, self.at, None);
        let mut size = 0;
        loop {
            let len = *self.message.get(at).ok_or(TRUNCATED)?;
            at += 1;
            if len & POINTER == POINTER {
                let low = *self.message.get(at).ok_or(TRUNCATED)?;
                end.get_or_insert(at + 1);
                at = u16::from_be_bytes([len & !POINTER, low]) as usize;
                if at >= limit {
                    return Err(Malformed("dns: name pointer does not point backwards"));
                }
                limit = at;
            } else if len & POINTER != 0 {
                return Err(Malformed("dns: unsupported label type"));
            } else if len == 0 {
                break;
            } else {
                let label = self.message.get(at..at + len as usize).ok_or(TRUNCATED)?;
                labels.push(String::from_utf8_lossy(label).into_owned());
                at += len as usize;
                size += len as usize + 1;
                if size > MAX_NAME {
                    return Err(Malformed("dns: name too long"));
                }
            }
        }
        self.at = end.unwrap_or(at);
        Ok(Name(labels))
    }

    fn record(&mut self) -> Result<Option<Record>> {
        let name = self.name()?;
        let kind = self.u16()?;
        self.u16()?;
        let ttl = u32::from_be_bytes(self.array()?);
        let len = self.u16()? as usize;
        let end = self.at + len;
        if end > self.message.len() {
            return Err(TRUNCATED);
        }
        let data = match kind {
            A => Data::A(self.array::<4>()?.into()),
            AAAA => Data::Aaaa(self.array::<16>()?.into()),
            PTR => Data::Ptr(self.name()?),
            SRV => {
                self.take(4)?;
                Data::Srv {
                    port: self.u16()?,
                    target: self.name()?,
                }
            }
            TXT => Data::Txt(self.pairs(end)?),
            _ => {
                self.at = end;
                return Ok(None);
            }
        };
        if self.at != end {
            return Err(Malformed("dns: invalid record length"));
        }
        Ok(Some(Record { name, ttl, data }))
    }

    fn pairs(&mut self, end: usize) -> Result<Vec<(String, String)>> {
        let mut pairs = Vec::new();
        while self.at < end {
            let [len] = self.array()?;
            let text = String::from_utf8_lossy(self.take(len as usize)?);
            let (key, value) = text.split_once('=').unwrap_or((&text, ""));
            pairs.push((key.to_ascii_lowercase(), value.trim().to_owned()));
        }
        Ok(pairs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vectors;

    fn response(records: u16, body: &[u8]) -> Vec<u8> {
        let header: [u16; 6] = [0, 0x8400, 0, records, 0, 0];
        let header = header.iter().flat_map(|n| n.to_be_bytes());
        header.chain(body.iter().copied()).collect()
    }

    #[test]
    fn queries() {
        let q = query(7, &Name::new(&["_airplay", "_tcp"]), PTR);
        assert_eq!(q[..12], [0, 7, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(q[12..], *b"\x08_airplay\x04_tcp\x00\x00\x0c\x00\x01");
        assert_eq!(parse_response(&q), Ok(Vec::new()));
    }

    #[test]
    fn compressed_names() {
        let body = b"\x04_tcp\x00\x00\x0c\x00\x01\x00\x00\x00\x0a\x00\x05\x02TV\xc0\x0c";
        let records = parse_response(&response(1, body)).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(
            (&records[0].name, records[0].ttl),
            (&Name::new(&["_TCP"]), 10)
        );
        assert_eq!(records[0].data, Data::Ptr(Name::new(&["TV", "_tcp"])));
    }

    #[test]
    fn rejects_pointer_loops_and_wrong_lengths() {
        let itself = b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x0a\x00\x00";
        assert!(parse_response(&response(1, itself)).is_err());
        let long_address = b"\x00\x00\x01\x00\x01\x00\x00\x00\x0a\x00\x05\x01\x02\x03\x04\x05";
        assert!(parse_response(&response(1, long_address)).is_err());
        let long_name: Vec<u8> = [&[63][..], &[b'a'; 63]].concat().repeat(5);
        assert!(parse_response(&response(1, &long_name)).is_err());
    }

    #[test]
    fn captured_packets_truncated_anywhere_are_errors() {
        for (_, packet) in vectors::captured_packets() {
            assert!(!parse_response(&packet).unwrap().is_empty());
            for len in 0..packet.len() {
                assert!(parse_response(&packet[..len]).is_err());
            }
        }
    }
}
