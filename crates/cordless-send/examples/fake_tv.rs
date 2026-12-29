//! Simulated receiver that saves the video and sound of one session.
//!
//! ```sh
//! cargo fake-tv                                      # prints an address
//! cargo run --release --example cast -- ADDRESS      # in another terminal
//! ```

#![allow(clippy::disallowed_methods)]

use std::path::Path;

use cordless_send::fake::record;

const OUTPUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/fake-tv");
const SAMPLE_RATE: u32 = 44_100;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (receiver, recording) = record()?;
    println!(
        "Fake TV at {}. Ends with the connection.",
        receiver.address()
    );
    let received = recording.wait();
    println!(
        "Received {} pictures, {:.1} s of sound",
        received.pictures,
        received.sound.len() as f32 / SAMPLE_RATE as f32
    );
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
