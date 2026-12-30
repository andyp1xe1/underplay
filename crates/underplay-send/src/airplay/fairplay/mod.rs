// SPDX-License-Identifier: LGPL-3.0-or-later
//
// FairPlay SAP, which wraps the key of the pictures. Adapted from tvpipe-fairplay 0.4.1 in tvpipe,
// commit 22111c0, a port of `fpsap.go`, `fairplay_crypto.go`, `fairplay.go` and `mirror.go` in
// `internal/airplay` of doubletake, commit be27776 (LGPL-3.0-or-later).
//
// The sender posts `m1` and `m3` to `/fp-setup`, which the receiver answers with `m2` and `m4`.

mod md5;
mod message;
mod sap;
mod tables;
#[cfg(test)]
mod tests;
mod whitebox;

use crate::error::{Error, Result};
use crate::system::crypto;

const M1: [u8; 4] = [2, 0, 3, 0xbb];
const M3: [u8; 3] = [0x8f, 0x1a, 0x9c];
const WRAPPED: [u8; 16] = *b"FPLY\x01\x02\x01\0\0\0\0\x3c\0\0\0\0";
const HEADER_LEN: usize = 12;
const TAIL: usize = 144;

pub(crate) struct Handshake {
    local: [u8; 128],
}

pub(crate) struct Unconfirmed {
    session: Session,
    tail: [u8; 20],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Session {
    local: [u8; 128],
    remote: [u8; 128],
}

impl Handshake {
    pub(crate) fn new(random: &[u8; 126]) -> Handshake {
        let mut local = [0; 128];
        local[1] = 1;
        local[2..].copy_from_slice(random);
        Handshake { local }
    }

    pub(crate) fn m1(&self) -> [u8; 16] {
        let mut m1 = [0; 16];
        m1[..HEADER_LEN].copy_from_slice(&header(1, M1.len()));
        m1[HEADER_LEN..].copy_from_slice(&M1);
        m1
    }

    pub(crate) fn m3(self, m2: &[u8]) -> Result<([u8; 164], Unconfirmed)> {
        let [2, mode, remote @ ..] = payload::<130>(m2, 2)? else {
            return Err(Error::protocol("FairPlay: m2 is not valid"));
        };
        let mode = usize::from(*mode);
        if mode >= message::MODES {
            let message = format!("FairPlay: mode {mode} is not supported");
            return Err(Error::protocol(message));
        }
        let remote = message::decrypt(mode, remote);
        let tail = whitebox::m3_tail(&self.local, &remote);

        let mut m3 = [0; 164];
        m3[..HEADER_LEN].copy_from_slice(&header(3, 152));
        m3[HEADER_LEN] = mode as u8;
        m3[13..16].copy_from_slice(&M3);
        m3[16..TAIL].copy_from_slice(&message::encrypt(mode, &self.local));
        m3[TAIL..].copy_from_slice(&tail);
        let local = self.local;
        let session = Session { local, remote };
        Ok((m3, Unconfirmed { session, tail }))
    }
}

impl Unconfirmed {
    pub(crate) fn confirm(self, m4: &[u8]) -> Result<Session> {
        if *payload::<20>(m4, 4)? != self.tail {
            return Err(Error::protocol("FairPlay: m4 does not confirm m3"));
        }
        Ok(self.session)
    }
}

impl Session {
    pub(crate) fn wrap(&self, key: &[u8; 16], mask: &[u8; 16]) -> [u8; 72] {
        let mut wrapped = [0; 72];
        wrapped[..16].copy_from_slice(&WRAPPED);
        wrapped[16..32].copy_from_slice(mask);
        wrapped[32..36].copy_from_slice(&16u32.to_be_bytes());

        let signed = [&wrapped[..36], key].concat();
        let signing_key = whitebox::descriptor(&self.local, &self.remote);
        wrapped[36..56].copy_from_slice(&crypto::hmac_sha1(&signing_key, &signed));

        let wrapping_key = whitebox::wrapping_key(&self.local, &self.remote);
        wrapped[56..].copy_from_slice(key);
        crypto::aes_cbc_encrypt(&wrapping_key, mask, &mut wrapped[56..]);
        wrapped
    }
}

fn header(kind: u8, len: usize) -> [u8; HEADER_LEN] {
    let [.., high, low] = len.to_be_bytes();
    [b'F', b'P', b'L', b'Y', 3, 1, kind, 0, 0, 0, high, low]
}

fn payload<const N: usize>(record: &[u8], kind: u8) -> Result<&[u8; N]> {
    let payload = record.strip_prefix(&header(kind, N));
    payload
        .and_then(|payload| payload.try_into().ok())
        .ok_or_else(|| Error::protocol(format!("FairPlay: m{kind} is not valid")))
}
