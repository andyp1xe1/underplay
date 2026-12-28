// HomeKit Accessory Protocol TLV8.

use super::{Malformed, Result};

// Longer values are split into 255-byte fragments of the same type.
const PIECE: usize = 255;

pub(crate) mod tag {
    pub(crate) const METHOD: u8 = 0;
    pub(crate) const IDENTIFIER: u8 = 1;
    pub(crate) const SALT: u8 = 2;
    pub(crate) const PUBLIC_KEY: u8 = 3;
    pub(crate) const PROOF: u8 = 4;
    pub(crate) const ENCRYPTED_DATA: u8 = 5;
    pub(crate) const STATE: u8 = 6;
    pub(crate) const ERROR: u8 = 7;
    pub(crate) const RETRY_DELAY: u8 = 8;
    pub(crate) const SIGNATURE: u8 = 10;
    pub(crate) const FLAGS: u8 = 19;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tlv(Vec<(u8, Vec<u8>)>);

impl Tlv {
    pub(crate) fn new() -> Tlv {
        Tlv::default()
    }

    pub(crate) fn with(mut self, tag: u8, value: impl Into<Vec<u8>>) -> Tlv {
        self.0.push((tag, value.into()));
        self
    }

    pub(crate) fn get(&self, tag: u8) -> Option<&[u8]> {
        self.0.iter().find(|(t, _)| *t == tag).map(|(_, v)| &v[..])
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (tag, value) in &self.0 {
            let pieces = value
                .chunks(PIECE)
                .chain(value.is_empty().then_some(&[][..]));
            for p in pieces {
                out.extend([*tag, p.len() as u8]);
                out.extend(p);
            }
        }
        out
    }

    pub(crate) fn from_bytes(mut data: &[u8]) -> Result<Tlv> {
        let mut items: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut goes_on = false;
        while let [tag, len, rest @ ..] = data {
            let (value, rest) = rest
                .split_at_checked(*len as usize)
                .ok_or(Malformed("tlv8: truncated"))?;
            match items.last_mut() {
                Some((last, start)) if goes_on && last == tag => start.extend(value),
                _ => items.push((*tag, value.to_vec())),
            }
            goes_on = value.len() == PIECE;
            data = rest;
        }
        if data.is_empty() {
            Ok(Tlv(items))
        } else {
            Err(Malformed("tlv8: truncated"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for len in [0, 1, 254, 255, 256, 510, 511] {
            let t = Tlv::new()
                .with(tag::STATE, [3])
                .with(tag::PUBLIC_KEY, vec![7; len])
                .with(tag::PROOF, [1, 2]);
            assert_eq!(Tlv::from_bytes(&t.to_bytes()).unwrap(), t, "{len}");
        }
    }

    #[test]
    fn fragmentation() {
        let b = Tlv::new().with(3, vec![7; 300]).to_bytes();
        assert_eq!(
            (b.len(), &b[..2], &b[257..259]),
            (304, &[3, 255][..], &[3, 45][..])
        );
        let t = Tlv::from_bytes(&[3, 1, 5, 3, 1, 6]).unwrap();
        assert_eq!(t, Tlv::new().with(3, [5]).with(3, [6]));
        assert_eq!(t.get(3), Some(&[5][..]));
        assert_eq!(t.get(4), None);
    }

    #[test]
    fn truncated_input() {
        for b in [&[6][..], &[6, 1], &[6, 2, 1]] {
            assert!(Tlv::from_bytes(b).is_err());
        }
        assert_eq!(Tlv::from_bytes(&[]).unwrap(), Tlv::new());
    }
}
