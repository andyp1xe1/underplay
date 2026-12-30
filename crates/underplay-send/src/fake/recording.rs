use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::Duration;

use super::receiver::{Recorded, VideoPacket};
use crate::airplay::audio::FRAME_SAMPLES;

const START_CODE: [u8; 4] = [0, 0, 0, 1];
const PICTURE: u8 = 0;
const PARAMETERS: u8 = 1;
const SPS_LENGTH_AT: usize = 6;
const ALAC_HEADER_BITS: usize = 55;

/// What a simulated receiver got during one session.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Received {
    /// Pictures in `video`.
    pub pictures: Vec<Picture>,
    /// H.264 with start codes.
    pub video: Vec<u8>,
    /// Stereo at 44.1 kHz, from the first packet to the last. Missing packets are silent.
    pub sound: Vec<[i16; 2]>,
}

/// Times of a received picture, both since those of the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Picture {
    /// When it is due on the screen.
    pub due: Duration,
    /// When it arrived.
    pub arrived: Duration,
}

/// Session that a simulated receiver records. See [`record`](super::record).
#[derive(Debug)]
pub struct Recording {
    pub(super) received: mpsc::Receiver<Received>,
}

impl Recording {
    /// Waits until the sender ends the session.
    pub fn wait(self) -> Received {
        self.received.recv().unwrap_or_default()
    }
}

impl Received {
    pub(super) fn new(recorded: &Recorded) -> Received {
        let video = &recorded.video;
        Received {
            pictures: times(video),
            video: video.iter().flat_map(annex_b).collect(),
            sound: in_order(&recorded.audio),
        }
    }
}

fn times(video: &[VideoPacket]) -> Vec<Picture> {
    let mut pictures = video.iter().filter(|p| p.kind == PICTURE).peekable();
    let Some((first, arrived)) = pictures.peek().map(|p| (p.ts, p.arrived)) else {
        return Vec::new();
    };
    let times = pictures.map(|p| Picture {
        due: fixed_point(p.ts.saturating_sub(first)),
        arrived: p.arrived - arrived,
    });
    times.collect()
}

fn fixed_point(time: u64) -> Duration {
    Duration::from_nanos(((u128::from(time) * 1_000_000_000) >> 32) as u64)
}

fn unit<'a>(data: &mut &'a [u8], length_bytes: usize) -> &'a [u8] {
    let (length, rest) = data.split_at(length_bytes);
    let length = length.iter().fold(0, |n, &b| n << 8 | b as usize);
    let (unit, rest) = rest.split_at(length);
    *data = rest;
    unit
}

fn annex_b(packet: &VideoPacket) -> Vec<u8> {
    let mut data = &packet.payload[..];
    let mut units = Vec::new();
    match packet.kind {
        PICTURE => {
            while !data.is_empty() {
                units.push(unit(&mut data, 4));
            }
        }
        PARAMETERS => {
            data = &data[SPS_LENGTH_AT..];
            units.push(unit(&mut data, 2));
            data = &data[1..];
            units.push(unit(&mut data, 2));
        }
        _ => {}
    }
    units
        .iter()
        .flat_map(|u| [&START_CODE, *u].concat())
        .collect()
}

fn pcm(alac: &[u8]) -> Vec<[i16; 2]> {
    let at = ALAC_HEADER_BITS / 8;
    let sample = |n: usize| {
        let bytes = &alac[at + n * 2..][..3];
        let bits = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        (bits >> (24 - 16 - ALAC_HEADER_BITS % 8)) as i16
    };
    let frames = 0..FRAME_SAMPLES;
    frames.map(|n| [sample(n * 2), sample(n * 2 + 1)]).collect()
}

fn in_order(packets: &[(u16, u32, Vec<u8>)]) -> Vec<[i16; 2]> {
    let by_time: BTreeMap<_, _> = packets
        .iter()
        .map(|(_, time, alac)| (*time, alac))
        .collect();
    let (Some(first), Some(last)) = (by_time.keys().next(), by_time.keys().next_back()) else {
        return Vec::new();
    };
    let mut sound = vec![[0; 2]; (last - first) as usize + FRAME_SAMPLES];
    for (time, alac) in &by_time {
        sound[(time - first) as usize..][..FRAME_SAMPLES].copy_from_slice(&pcm(alac));
    }
    sound
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airplay::audio::alac_frame;

    #[test]
    fn unpacks_what_the_sender_packs() {
        let sample = |n: usize| (n * 7919 % 65536) as u16 as i16;
        let sound: Vec<[i16; 2]> = (0..FRAME_SAMPLES)
            .map(|n| [sample(n), sample(n + 1)])
            .collect();
        let bytes: Vec<u8> = sound
            .iter()
            .flatten()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        assert_eq!(pcm(&alac_frame(&bytes)), sound);
    }

    #[test]
    fn reads_fixed_point_times() {
        assert_eq!(fixed_point(5 << 31), Duration::from_millis(2500));
    }

    #[test]
    fn missing_sound_is_silent() {
        let ones = alac_frame(&[1, 0].repeat(FRAME_SAMPLES * 2));
        let length = FRAME_SAMPLES as u32;
        let sound = in_order(&[(3, 9 + length * 2, ones.clone()), (1, 9, ones)]);
        let of = |n: usize| &sound[n * FRAME_SAMPLES..][..FRAME_SAMPLES];
        assert!(of(0).iter().chain(of(2)).all(|s| *s == [1, 1]));
        assert!(of(1).iter().all(|s| *s == [0, 0]));
    }
}
