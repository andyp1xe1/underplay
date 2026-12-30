use super::keys::AesKey;
use super::time::Timestamp;
use crate::system::crypto::{AesCtr, ChaCha20Poly1305, Key, Nonce};
use crate::wire::h264::{nal_units, picture_size, NalType};
use crate::wire::{Malformed, Result};

// 0..4    payload length, little-endian
// 4       packet type
// 5       0x10 for keyframes
// 6       format
// 8..16   presentation time, little-endian
// 16..24, 40..48, 56..64   width and height as f32 (parameter packets)
// 40..48  timeline ID, little-endian (frame packets)
pub(crate) const HEADER: usize = 128;

const FRAME: u8 = 0;
const PARAMETERS: u8 = 1;
const HEARTBEAT: u8 = 2;
const KEYFRAME: u8 = 0x10;
const FORMAT_H264: u8 = 0x16;
const FORMAT_HEARTBEAT: u8 = 0x1e;

fn header(kind: u8, payload_len: usize, time: Timestamp) -> [u8; HEADER] {
    let mut h = [0; HEADER];
    h[..4].copy_from_slice(&(payload_len as u32).to_le_bytes());
    h[4] = kind;
    h[8..16].copy_from_slice(&time.0.to_le_bytes());
    h
}

pub(crate) fn heartbeat() -> [u8; HEADER] {
    let mut h = header(HEARTBEAT, 0, Timestamp(0));
    h[6] = FORMAT_HEARTBEAT;
    h
}

pub(crate) fn parameter_packet(parameters: &Parameters, time: Timestamp) -> Vec<u8> {
    let mut h = header(PARAMETERS, parameters.record.len(), time);
    h[6] = FORMAT_H264;
    h[7] = 1;
    let (width, height) = parameters.size;
    for at in [16, 40, 56] {
        h[at..at + 4].copy_from_slice(&(width as f32).to_le_bytes());
        h[at + 4..at + 8].copy_from_slice(&(height as f32).to_le_bytes());
    }
    [&h[..], &parameters.record].concat()
}

// ISO/IEC 14496-15 AVCDecoderConfigurationRecord: version 1, 4-byte lengths, one SPS.
const RECORD_VERSION: u8 = 1;
const RECORD_LENGTHS: [u8; 2] = [0xff, 0xe1];
const RECORD_TRAILER: [u8; 4] = [2, 0, 0, 0];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parameters {
    record: Vec<u8>,
    size: (u32, u32),
}

impl Parameters {
    pub(crate) fn new(sps: &[u8], pps: &[u8]) -> Result<Parameters> {
        Ok(Parameters {
            record: parameter_record(sps, pps)?,
            size: picture_size(sps)?,
        })
    }
}

fn parameter_record(sps: &[u8], pps: &[u8]) -> Result<Vec<u8>> {
    let (Some(profile), Ok(sps_len), Ok(pps_len)) = (
        sps.get(1..4),
        u16::try_from(sps.len()),
        u16::try_from(pps.len()),
    ) else {
        return Err(Malformed("h264: invalid SPS or PPS size"));
    };
    Ok([
        &[RECORD_VERSION],
        profile,
        &RECORD_LENGTHS,
        &sps_len.to_be_bytes(),
        sps,
        &[1],
        &pps_len.to_be_bytes(),
        pps,
        &RECORD_TRAILER,
    ]
    .concat())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AccessUnit {
    pub(crate) payload: Vec<u8>,
    pub(crate) keyframe: bool,
    pub(crate) parameters: Option<Parameters>,
}

impl AccessUnit {
    pub(crate) fn parse(annex_b: &[u8]) -> Result<AccessUnit> {
        if !(annex_b.starts_with(&[0, 0, 1]) || annex_b.starts_with(&[0, 0, 0, 1])) {
            return Err(Malformed("H.264 data is not in Annex B format"));
        }
        let (mut sps, mut pps) = (None, None);
        let (mut keyframe, mut has_slice) = (false, false);
        let mut payload = Vec::with_capacity(annex_b.len() + 8);
        for unit in nal_units(annex_b) {
            match NalType::of(unit) {
                NalType::Sps => {
                    sps.get_or_insert(unit);
                    continue;
                }
                NalType::Pps => {
                    pps.get_or_insert(unit);
                    continue;
                }
                NalType::Delimiter => continue,
                NalType::Keyframe => (keyframe, has_slice) = (true, true),
                NalType::Slice => has_slice = true,
                NalType::Other => {}
            }
            payload.extend((unit.len() as u32).to_be_bytes());
            payload.extend(unit);
        }
        if !has_slice {
            return Err(Malformed("H.264 data contains no slice"));
        }
        let parameters = match (sps, pps) {
            (Some(sps), Some(pps)) => Some(Parameters::new(sps, pps)?),
            _ => None,
        };
        Ok(AccessUnit {
            payload,
            keyframe,
            parameters,
        })
    }
}

pub(crate) enum Cipher {
    ChaCha { cipher: ChaCha20Poly1305, sent: u64 },
    AesCtr(AesCtr),
}

impl Cipher {
    pub(crate) fn chacha(key: &Key) -> Cipher {
        Cipher::ChaCha {
            cipher: ChaCha20Poly1305::new(key),
            sent: 0,
        }
    }

    pub(crate) fn aes_ctr((key, iv): (AesKey, AesKey)) -> Cipher {
        Cipher::AesCtr(AesCtr::new(&key, &iv))
    }

    pub(crate) fn frame_packet(
        &mut self,
        mut payload: Vec<u8>,
        keyframe: bool,
        time: Timestamp,
        timeline: u64,
    ) -> Vec<u8> {
        let tag = match self {
            Cipher::ChaCha { .. } => ChaCha20Poly1305::TAG,
            Cipher::AesCtr(_) => 0,
        };
        let mut h = header(FRAME, payload.len() + tag, time);
        if keyframe {
            h[5] = KEYFRAME;
        }
        h[40..48].copy_from_slice(&timeline.to_le_bytes());
        match self {
            Cipher::ChaCha { cipher, sent } => {
                cipher.seal(Nonce::count(*sent), &h, &mut payload);
                *sent += 1;
            }
            Cipher::AesCtr(ctr) => ctr.apply(&mut payload),
        }
        [&h[..], &payload].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::h264::{frame, keyframe, with_lengths};
    use crate::testing::vectors::{self, Block};

    fn block(file: &str, name: &str) -> Block {
        vectors::load(file)
            .into_iter()
            .find(|b| b.name() == name)
            .unwrap_or_else(|| panic!("no block {name}"))
    }

    fn video(name: &str) -> Block {
        block("airplay-mirror/video.txt", name)
    }

    fn u64_at(v: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(v[at..at + 8].try_into().unwrap())
    }

    #[test]
    fn parameter_packets() {
        let b = video("avcC record for codec packet");
        let (sps, pps) = (b.hex("sps"), b.hex("pps"));
        let b = video("codec packet (H.264), 1920x1080");
        let expected = [b.hex("header"), b.hex("payload")].concat();
        let time = Timestamp(u64_at(&expected, 8));
        let record = parameter_record(&sps, &pps).unwrap();
        let size = (1920, 1080);
        let p = parameter_packet(&Parameters { record, size }, time);
        assert_eq!(p, expected);
        assert!(parameter_record(&[0x67], &[0x68]).is_err());
    }

    #[test]
    fn chacha_frames() {
        let mut cipher = None;
        for i in 0..2 {
            let b = video(&format!(
                "ChaCha20-Poly1305 video frame {i} (nonce counter {i})"
            ));
            let key = b.hex("key").try_into().unwrap();
            let header = b.hex("header");
            let packet = cipher
                .get_or_insert_with(|| Cipher::chacha(&key))
                .frame_packet(
                    b.hex("plaintext"),
                    header[5] == KEYFRAME,
                    Timestamp(u64_at(&header, 8)),
                    u64_at(&header, 40),
                );
            assert_eq!(packet, [header, b.hex("ciphertext_and_tag")].concat());
        }
    }

    #[test]
    fn aes_ctr_keystream_continues_across_frames() {
        let mut cipher = None;
        for i in 0..5 {
            let b = video(&format!(
                "AES-128-CTR video payload {i} (continuous keystream)"
            ));
            let key = (
                b.hex("key").try_into().unwrap(),
                b.hex("iv").try_into().unwrap(),
            );
            let packet = cipher
                .get_or_insert_with(|| Cipher::aes_ctr(key))
                .frame_packet(b.hex("plaintext"), false, Timestamp(1), 0);
            assert_eq!(packet[HEADER..], b.hex("ciphertext"), "payload {i}");
        }
    }

    #[test]
    fn unencrypted_length_in_aes_ctr_header() {
        let b = video(
            "video frame header, NTP timing (timeline 0), non-IDR, AES-CTR mode (payload as-is)",
        );
        let expected = b.hex("header");
        let time = Timestamp(u64_at(&expected, 8));
        let p = Cipher::aes_ctr(([0; 16], [0; 16])).frame_packet(vec![0; 5], false, time, 0);
        assert_eq!(p[..HEADER], expected);
        assert_eq!(heartbeat()[..], video("heartbeat packet").hex("header"));
    }

    #[test]
    fn matches_headers_accepted_by_an_apple_tv() {
        let sent = |name: &str| {
            let name = format!("{name} (accepted by the Apple TV)");
            block("airplay-mirror/appletv-session.txt", &name).hex("bytes")
        };
        let expected = sent("sent codec packet header");
        let payload = sent("sent codec packet payload (avcC)");
        let time = Timestamp(u64_at(&expected, 8));
        let sps_len = u16::from_be_bytes([payload[6], payload[7]]) as usize;
        let (sps, rest) = payload[8..].split_at(sps_len);
        let pps = &rest[3..rest.len() - RECORD_TRAILER.len()];
        let record = parameter_record(sps, pps).unwrap();
        let size = (1920, 1080);
        let p = parameter_packet(&Parameters { record, size }, time);
        assert_eq!(p, [expected, payload].concat());

        let expected = sent("sent video frame header");
        let time = Timestamp(u64_at(&expected, 8));
        let p = Cipher::chacha(&[0; 32]).frame_packet(
            vec![0; 66802],
            true,
            time,
            0xaabb_ccff_fe00_000a,
        );
        assert_eq!(p[..HEADER], expected);
        assert_eq!(heartbeat()[..], sent("sent heartbeat"));
    }

    #[test]
    fn access_units() {
        let extra = [&[0, 0, 1, 0x69, 0xf0][..], &keyframe(), &[0, 0, 1, 0x66, 9]].concat();
        let unit = AccessUnit::parse(&extra).unwrap();
        assert!(unit.keyframe);
        assert_eq!(unit.parameters.unwrap().size, (1280, 720));
        let kinds: Vec<_> = nal_units(&keyframe()).map(NalType::of).collect();
        assert_eq!(kinds, [NalType::Sps, NalType::Pps, NalType::Keyframe]);
        let slice = nal_units(&keyframe()).nth(2).unwrap().to_vec();
        assert_eq!(
            unit.payload,
            with_lengths([&slice[..], &[0x66, 9]].into_iter())
        );
        let unit = AccessUnit::parse(&frame(1)).unwrap();
        assert!(!unit.keyframe && unit.parameters.is_none());
        for invalid in [&[0, 0, 1, 0x67, 1, 2, 3, 4][..], &[1, 2, 3], &[]] {
            assert!(AccessUnit::parse(invalid).is_err());
        }
    }
}
