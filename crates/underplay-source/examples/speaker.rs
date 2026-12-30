//! Adds a speaker, or uses the existing one, and shows how loud the sound played on it is.
//!
//! ```sh
//! cargo run --release -p underplay-source --example speaker -- "Living Room TV" [recording.raw]
//! cargo run --release -p underplay-source --example speaker -- existing
//! ```
//!
//! The recording is 16-bit stereo at 44.1 kHz.

#![allow(clippy::disallowed_methods)]

use std::fs::File;
use std::io::Write;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use underplay_source::{self as source, Sound, Speaker};

const PAUSE: Duration = Duration::from_millis(300);

enum Message {
    Loudest(u16),
    Quit,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or("give the speaker a name")?;
    let recording = args.next().map(File::create).transpose()?;
    let speaker = match name.as_str() {
        "existing" => Speaker::Existing,
        name => Speaker::Virtual(name),
    };
    let (_speaker, sound) = source::speaker(speaker)?;
    println!("Play something on {speaker:?}. Ctrl-C ends.");
    let (messages, received) = channel();
    let quit = messages.clone();
    ctrlc::set_handler(move || {
        let _ = quit.send(Message::Quit);
    })?;
    std::thread::spawn(move || listen(sound, recording, &messages));
    loop {
        match received.recv_timeout(PAUSE) {
            Ok(Message::Loudest(value)) => {
                let decibels = 20.0 * (f32::from(value) / 32768.0).log10();
                draw(&"#".repeat((60.0 + decibels).max(0.0) as usize));
            }
            Err(RecvTimeoutError::Timeout) => draw("(nothing is playing)"),
            Ok(Message::Quit) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn listen(sound: Sound, mut recording: Option<File>, messages: &Sender<Message>) {
    for (samples, _) in sound {
        let loudest = samples.iter().flatten().map(|s| s.unsigned_abs()).max();
        let _ = messages.send(Message::Loudest(loudest.unwrap_or_default()));
        if let Some(file) = &mut recording {
            let bytes = samples.iter().flatten().flat_map(|s| s.to_le_bytes());
            if let Err(e) = file.write_all(&bytes.collect::<Vec<u8>>()) {
                eprintln!("recording: {e}");
                recording = None;
            }
        }
    }
}

fn draw(line: &str) {
    let mut out = std::io::stdout();
    let _ = write!(out, "\r{line:60}").and_then(|()| out.flush());
}
