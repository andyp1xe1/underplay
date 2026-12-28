use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use tokio::task::LocalSet;
use tokio::time::sleep;

use super::receiver::{Behaviour, FakeReceiver, VideoPacket};
use crate::airplay::audio::{FRAME_BYTES, SAMPLE_RATE};
use crate::engine::network::SystemNetwork;

const OUTPUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/fake-tv");
const START_CODE: [u8; 4] = [0, 0, 0, 1];
const PICTURE: u8 = 0;
const PARAMETERS: u8 = 1;
const SPS_LENGTH_AT: usize = 6;
const ALAC_HEADER_BITS: usize = 55;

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

fn pcm(alac: &[u8]) -> Vec<u8> {
    let at = ALAC_HEADER_BITS / 8;
    let sample = |bytes: &[u8]| {
        let bits = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        ((bits >> (24 - 16 - ALAC_HEADER_BITS % 8)) as u16).to_le_bytes()
    };
    let samples = (0..FRAME_BYTES / 2).map(|n| &alac[at + n * 2..][..3]);
    samples.flat_map(sample).collect()
}

fn wav(packets: &[(u16, u32, Vec<u8>)]) -> Vec<u8> {
    let by_time: BTreeMap<_, _> = packets.iter().map(|(_, time, alac)| (time, alac)).collect();
    let (Some((&&first, _)), Some((&&last, _))) =
        (by_time.first_key_value(), by_time.last_key_value())
    else {
        return Vec::new();
    };
    let mut sound = vec![0; (last - first) as usize * 4 + FRAME_BYTES];
    for (&time, alac) in by_time {
        sound[(time - first) as usize * 4..][..FRAME_BYTES].copy_from_slice(&pcm(alac));
    }
    let length = sound.len() as u32;
    [
        &b"RIFF"[..],
        &(length + 36).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &[1, 0, 2, 0],
        &SAMPLE_RATE.to_le_bytes(),
        &(SAMPLE_RATE * 4).to_le_bytes(),
        &[4, 0, 16, 0],
        b"data",
        &length.to_le_bytes(),
        &sound[..],
    ]
    .concat()
}

#[test]
#[ignore]
fn fake_tv() {
    let runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = { runtime }.enable_all().build().unwrap();
    LocalSet::new().block_on(&runtime, async {
        let behaviour = Behaviour {
            nack_after: None,
            ..Behaviour::default()
        };
        let tv = FakeReceiver::start(Rc::new(SystemNetwork), behaviour);
        println!("Fake TV at {}. Ends with the connection.", tv.addr);
        while !tv.rec().teardown {
            sleep(Duration::from_millis(50)).await;
        }
        let received = tv.rec();
        let h264: Vec<u8> = received.video.iter().flat_map(annex_b).collect();
        let pictures = received.video.iter().filter(|p| p.kind == PICTURE).count();
        println!(
            "Received {pictures} pictures, {} sound packets",
            received.audio.len()
        );
        std::fs::create_dir_all(OUTPUT).unwrap();
        for (name, data) in [("video.h264", h264), ("sound.wav", wav(&received.audio))] {
            let file = Path::new(OUTPUT).canonicalize().unwrap().join(name);
            std::fs::write(&file, data).unwrap();
            println!("{}", file.display());
        }
    });
}

#[test]
fn unpacks_what_the_sender_packs() {
    let samples: Vec<u8> = (0..FRAME_BYTES).map(|n| (n * 7 % 251) as u8).collect();
    assert_eq!(pcm(&crate::airplay::audio::alac_frame(&samples)), samples);
}
