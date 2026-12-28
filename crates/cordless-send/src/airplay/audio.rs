use std::collections::VecDeque;

use super::keys::AesKey;
use super::time::Timestamp;
use crate::system::crypto::{aes_cbc_encrypt, ChaCha20Poly1305, Key, Nonce};

pub(crate) const SAMPLE_RATE: u32 = 44_100;
pub(crate) const FRAME_SAMPLES: usize = 352;
pub(crate) const FRAME_BYTES: usize = FRAME_SAMPLES * 4;

// Uncompressed ALAC frame: channel pair tag (3 bits), instance (4), unused (12),
// has size (1), shifted bytes (2), not compressed (1), sample count (32).
const ALAC_HEADER: u64 = 1 << 52 | 1 << 35 | 1 << 32 | FRAME_SAMPLES as u64;
const ALAC_HEADER_BITS: u32 = 55;
const ALAC_END: u16 = 7;
const ALAC_END_BITS: u32 = 3;

pub(crate) fn alac_frame(pcm: &[u8]) -> Vec<u8> {
    debug_assert_eq!(pcm.len(), FRAME_BYTES);
    let (mut bits, mut len) = (ALAC_HEADER, ALAC_HEADER_BITS);
    let mut out = Vec::with_capacity(pcm.len() + 8);
    let samples = pcm
        .chunks_exact(2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]));
    for (value, width) in samples.map(|s| (s, 16)).chain([(ALAC_END, ALAC_END_BITS)]) {
        while len >= 8 {
            len -= 8;
            out.push((bits >> len) as u8);
        }
        bits = bits << width | value as u64;
        len += width;
    }
    let padding = len.next_multiple_of(8) - len;
    let rest = (bits << padding).to_be_bytes();
    out.extend_from_slice(&rest[rest.len() - (len + padding) as usize / 8..]);
    out
}

const RTP_HEADER: usize = 12;
const AUDIO: u8 = 96;
const REDUNDANT_AUDIO: u8 = 97;

fn rtp_header(payload_type: u8, sequence: u16, time: u32) -> [u8; RTP_HEADER] {
    let mut h = [0; RTP_HEADER];
    h[0] = 0x80;
    h[1] = payload_type;
    h[2..4].copy_from_slice(&sequence.to_be_bytes());
    h[4..8].copy_from_slice(&time.to_be_bytes());
    h
}

pub(crate) enum Cipher {
    ChaCha {
        cipher: Box<ChaCha20Poly1305>,
        sent: u64,
    },
    AesCbc {
        key: AesKey,
        iv: AesKey,
    },
    None,
}

impl Cipher {
    pub(crate) fn chacha(key: &Key) -> Cipher {
        Cipher::ChaCha {
            cipher: Box::new(ChaCha20Poly1305::new(key)),
            sent: 0,
        }
    }

    fn encrypt(&mut self, header: &[u8; RTP_HEADER], payload: &[u8]) -> Vec<u8> {
        let mut out = payload.to_vec();
        match self {
            Cipher::ChaCha { cipher, sent } => {
                cipher.seal(Nonce::count(*sent), &header[4..], &mut out);
                out.extend(sent.to_le_bytes());
                *sent += 1;
            }
            Cipher::AesCbc { key, iv } => aes_cbc_encrypt(key, iv, &mut out),
            Cipher::None => {}
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Redundancy {
    Rfc2198,
    Repeat,
}

// Packets repeated with each new one.
const REPEATED: usize = 2;
const HISTORY: usize = 512;

// RFC 2198 header without redundant blocks. An uncompressed ALAC frame leaves no room
// for any within the MTU.
const RFC2198_HEADER: u8 = AUDIO;

const RETRANSMIT_REQUEST: [u8; 2] = [0x80, 0xd5];
const RETRANSMIT_REPLY: [u8; 2] = [0x80, 0xd6];

pub(crate) struct Packetizer {
    cipher: Cipher,
    redundancy: Redundancy,
    sequence: u16,
    history: VecDeque<Vec<u8>>,
}

impl Packetizer {
    pub(crate) fn new(cipher: Cipher, redundancy: Redundancy) -> Packetizer {
        Packetizer {
            cipher,
            redundancy,
            sequence: 0,
            history: VecDeque::new(),
        }
    }

    pub(crate) fn packets(&mut self, time: u32, frame: &[u8]) -> Vec<Vec<u8>> {
        self.sequence = self.sequence.wrapping_add(1);
        let mut out = Vec::new();
        if self.redundancy == Redundancy::Rfc2198 {
            let h = rtp_header(REDUNDANT_AUDIO, self.sequence, time);
            let payload = self.cipher.encrypt(&h, frame);
            out.push([&h[..], &[RFC2198_HEADER], &payload].concat());
        }
        let h = rtp_header(AUDIO, self.sequence, time);
        let packet = [&h[..], &self.cipher.encrypt(&h, frame)].concat();
        if self.redundancy == Redundancy::Repeat {
            out.push(packet.clone());
            out.extend(self.history.iter().rev().take(REPEATED).cloned());
        }
        self.history.push_back(packet);
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
        out
    }

    fn sent(&self, sequence: u16) -> Option<&Vec<u8>> {
        let back = self.sequence.wrapping_sub(sequence) as usize;
        self.history.iter().rev().nth(back)
    }

    pub(crate) fn retransmit(&self, request: &[u8]) -> Vec<Vec<u8>> {
        let &[a, b, id0, id1, first0, first1, count0, count1] = request else {
            return Vec::new();
        };
        if [a, b] != RETRANSMIT_REQUEST {
            return Vec::new();
        }
        let first = u16::from_be_bytes([first0, first1]);
        let mut out = Vec::new();
        for i in 0..u16::from_be_bytes([count0, count1]) {
            let sequence = first.wrapping_add(i);
            let packet = self.sent(sequence);
            let [s0, s1] = sequence.to_be_bytes();
            let missing = [s0, s1, 0, 0];
            let body = packet.map_or(&missing[..], |p| p);
            out.push([&RETRANSMIT_REPLY[..], &[id0, id1], body].concat());
            if packet.is_none() {
                break;
            }
        }
        out
    }
}

const SYNC_PTP: u8 = 0xd7;
const SYNC_NTP: u8 = 0xd4;
const SYNC_FIRST: u8 = 0x90;
const SYNC: u8 = 0x80;

fn sync_header(kind: u8, first: bool) -> [u8; 4] {
    [if first { SYNC_FIRST } else { SYNC }, kind, 0, 4]
}

pub(crate) fn sync_ptp(first: bool, playing: u32, time: Timestamp, timeline: u64) -> Vec<u8> {
    [
        &sync_header(SYNC_PTP, first)[..],
        &playing.to_be_bytes(),
        &time.as_nanos().to_be_bytes(),
        &playing.to_be_bytes(),
        &timeline.to_be_bytes(),
    ]
    .concat()
}

pub(crate) fn sync_ntp(first: bool, playing: u32, time: Timestamp, next: u32) -> Vec<u8> {
    [
        &sync_header(SYNC_NTP, first)[..],
        &playing.to_be_bytes(),
        &time.0.to_be_bytes(),
        &next.to_be_bytes(),
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tvpipe::util::vectors::{self, Block};

    fn block(prefix: &str) -> Block {
        vectors::load("airplay-mirror/audio.txt")
            .into_iter()
            .find(|b| b.name().starts_with(prefix))
            .unwrap_or_else(|| panic!("no block {prefix}"))
    }

    #[test]
    fn alac_vector() {
        let b = block("ALAC verbatim frame");
        assert_eq!(alac_frame(&b.hex("pcm_s16le")), b.hex("alac"));
    }

    #[test]
    fn chacha_packets() {
        let blocks = [1, 2].map(|i| block(&format!("ChaCha20-Poly1305 audio packet seq {i}")));
        let key = blocks[0].hex("key").try_into().unwrap();
        let mut p = Packetizer::new(Cipher::chacha(&key), Redundancy::Repeat);
        for b in blocks {
            let out = p.packets(b.parse("rtp_timestamp"), &b.hex("payload"));
            assert_eq!(out[0], b.hex("packet"), "{}", b.name());
        }
    }

    #[test]
    fn aes_cbc_iv_restarts_for_every_packet() {
        let b = block("AES-128-CBC audio packet");
        let cipher = Cipher::AesCbc {
            key: b.hex("key").try_into().unwrap(),
            iv: b.hex("iv").try_into().unwrap(),
        };
        let mut p = Packetizer::new(cipher, Redundancy::Repeat);
        let first = p.packets(352, &b.hex("payload"));
        assert_eq!(first, [b.hex("packet")]);
        let second = p.packets(352, &b.hex("payload"));
        assert_eq!(second[0][4..], first[0][4..]);
    }

    #[test]
    fn repeats_the_last_two_packets() {
        let mut p = Packetizer::new(Cipher::None, Redundancy::Repeat);
        let [a, b, c] = [1, 2, 3].map(|n: u8| p.packets(352 * n as u32, &[n]));
        assert_eq!(a, [[&rtp_header(96, 1, 352)[..], &[1]].concat()]);
        assert_eq!(b[1..], [a[0].clone()]);
        assert_eq!(c[1..], [b[0].clone(), a[0].clone()]);
    }

    #[test]
    fn rfc2198_packets_have_no_redundant_blocks() {
        let mut p = Packetizer::new(Cipher::None, Redundancy::Rfc2198);
        for n in 1..=3 {
            let out = p.packets(352, &[9, 9]);
            let expected = [&rtp_header(97, n, 352)[..], &[0x60, 9, 9]].concat();
            assert_eq!(out, [expected]);
            assert_eq!(p.sent(n).unwrap()[..2], [0x80, 96]);
        }
    }

    #[test]
    fn retransmits() {
        let b = block("retransmit request");
        let mut p = Packetizer::new(Cipher::None, Redundancy::Repeat);
        (p.sequence, p.history) = (1, [b.hex("original_seq1")].into());
        let out = p.retransmit(&b.hex("request"));
        assert_eq!(out, [b.hex("response_1"), b.hex("response_2")]);
        assert!(p.retransmit(&[0x80, 0xd5, 0, 1, 0, 1]).is_empty());
        assert!(p.retransmit(&[0x80, 0xd4, 0, 1, 0, 1, 0, 1]).is_empty());
        for _ in 0..600 {
            p.packets(0, &[]);
        }
        assert!(p.sent(601 - HISTORY as u16).is_none());
        assert_eq!(p.sent(602 - HISTORY as u16).unwrap()[2..4], [0, 90]);
        assert!(p.sent(602).is_none());
    }

    #[test]
    fn sync_vectors() {
        let blocks = vectors::load("airplay-mirror/audio.txt");
        let blocks: Vec<_> = blocks
            .iter()
            .filter(|b| b.get("rtp_now").is_some())
            .collect();
        assert!(!blocks.is_empty());
        for b in blocks {
            let name = b.name();
            let be = |key: &str| u64::from_be_bytes(b.hex(key).try_into().unwrap());
            let next: u32 = b.parse("rtp_now");
            let playing = next.wrapping_sub(b.parse("latency_samples"));
            let (first, time) = (name.contains("first"), Timestamp(be("t_32_32")));
            let packet = if name.starts_with("PTP") {
                sync_ptp(first, playing, time, be("timeline_id"))
            } else {
                sync_ntp(first, playing, time, next)
            };
            assert_eq!(packet, b.hex("packet"), "{name}");
        }
    }
}
