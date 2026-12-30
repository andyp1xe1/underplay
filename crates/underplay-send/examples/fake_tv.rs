//! Simulated receiver that saves the video and sound of one session.
//!
//! ```sh
//! cargo fake-tv                                      # prints an address
//! cargo run --release --example cast -- ADDRESS      # in another terminal
//! ```
//!
//! `cargo fake-tv 192.168.1.2` listens on that address of this computer, for senders on others.

#![allow(clippy::disallowed_methods)]

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::time::Duration;

use underplay_send::fake::{record, Picture};

const OUTPUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/fake-tv");
const SAMPLE_RATE: u32 = 44_100;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = std::env::args().nth(1);
    let address = address.map_or(Ok(Ipv4Addr::LOCALHOST.into()), |a| a.parse::<IpAddr>())?;
    let (receiver, recording) = record(address)?;
    println!(
        "Fake TV at {}. Ends with the connection.",
        receiver.address()
    );
    let received = recording.wait();
    println!(
        "Received {} pictures, {:.1} s of sound",
        received.pictures.len(),
        received.sound.len() as f32 / SAMPLE_RATE as f32
    );
    print_delays(&received.pictures);
    std::fs::create_dir_all(OUTPUT)?;
    let directory = Path::new(OUTPUT).canonicalize()?;
    for (name, data) in [
        ("video.h264", received.video),
        ("sound.wav", wav(&received.sound)),
    ] {
        let file = directory.join(name);
        std::fs::write(&file, data)?;
        println!("{}", file.display());
    }
    Ok(())
}

fn print_delays(pictures: &[Picture]) {
    let delay = |p: &Picture| p.arrived.as_secs_f32() - p.due.as_secs_f32();
    let mut delays: Vec<f32> = pictures.iter().map(delay).collect();
    delays.sort_by(f32::total_cmp);
    let Some(&quickest) = delays.first() else {
        return;
    };
    let at = |percent: usize| {
        Duration::from_secs_f32(delays[(delays.len() - 1) * percent / 100] - quickest)
    };
    println!(
        "Slower than the quickest picture: {:.0?} half of them, {:.0?} the slowest 5 %, {:.0?} the slowest",
        at(50), at(95), at(100)
    );
}

fn wav(sound: &[[i16; 2]]) -> Vec<u8> {
    let length = sound.len() as u32 * 4;
    let header = [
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
    ];
    let samples = sound.iter().flatten().flat_map(|s| s.to_le_bytes());
    header.concat().into_iter().chain(samples).collect()
}
