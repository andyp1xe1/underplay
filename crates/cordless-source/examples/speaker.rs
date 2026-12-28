//! Adds a speaker and shows the loudness of what is played on it.
//!
//! ```sh
//! cargo run --release -p cordless-source --example speaker -- "Living Room TV" [recording.raw]
//! ```
//!
//! The recording is 16-bit stereo at 44.1 kHz.

#![allow(clippy::disallowed_methods)]

use std::fs::File;
use std::io::Write;
use std::sync::mpsc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or("give the speaker a name")?;
    let mut recording = args.next().map(File::create).transpose()?;
    let (speaker, sound) = cordless_source::create::speaker(&name)?;
    println!("Select {name:?} in the sound settings and turn it up. Ctrl-C ends.");
    let (quit, quitted) = mpsc::channel();
    ctrlc::set_handler(move || {
        let _ = quit.send(());
    })?;
    std::thread::spawn(move || {
        let _ = quitted.recv();
        drop(speaker);
    });
    for (samples, _) in sound {
        let loudest = samples.iter().flatten().map(|s| s.unsigned_abs()).max();
        let decibels = 20.0 * (f32::from(loudest.unwrap_or_default()) / 32768.0).log10();
        let bar = (60.0 + decibels).max(0.0) as usize;
        let mut out = std::io::stdout();
        let _ = write!(out, "\r{:60}", "#".repeat(bar)).and_then(|()| out.flush());
        if let Some(file) = &mut recording {
            let bytes: Vec<u8> = samples
                .iter()
                .flatten()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            file.write_all(&bytes)?;
        }
    }
    Ok(())
}
