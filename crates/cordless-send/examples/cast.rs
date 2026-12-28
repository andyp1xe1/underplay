//! Tries the library on a real receiver:
//!
//! ```sh
//! cargo run --release --example cast                      # list receivers
//! ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=30 \
//!     -c:v libx264 -bf 0 -g 15 -tune zerolatency -f h264 - |
//!     cargo run --release --example cast -- "Living Room" 30
//! ```
//!
//! H.264 is read from standard input and sent at the given frame rate, and a
//! short beep plays every second.

use std::io::{BufRead, Read, Write};
use std::time::{Duration, Instant};

use cordless_send::{connect, discover, Code, Event, Options, Prompts, Receiver, Sent};

struct Terminal;

/// Prints the library's log when CORDLESS_LOG is set.
struct Log;

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        eprintln!("[{}] {}", r.level(), r.args());
    }
    fn flush(&self) {}
}

impl Prompts for Terminal {
    fn awaiting_approval(&mut self) {
        println!("Waiting. If the TV or Mac asks, choose Accept.");
    }

    fn enter_code(&mut self, code: Code) -> Option<String> {
        match code {
            Code::Pin => print!("PIN shown on the screen: "),
            Code::Password => print!("AirPlay password: "),
        }
        std::io::stdout().flush().ok()?;
        // Standard input carries the video, so ask the terminal itself.
        let tty = if cfg!(windows) { "CONIN$" } else { "/dev/tty" };
        let mut line = String::new();
        std::io::BufReader::new(std::fs::File::open(tty).ok()?)
            .read_line(&mut line)
            .ok()?;
        Some(line.trim().to_owned())
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("CORDLESS_LOG").is_some() {
        log::set_logger(&Log).expect("no other logger is set");
        log::set_max_level(log::LevelFilter::Debug);
    }
    let mut args = std::env::args().skip(1);
    let Some(name) = args.next() else {
        for r in discover(Duration::from_secs(3))? {
            println!(
                "{}\t{}\t{}",
                r.name(),
                r.address(),
                r.model().unwrap_or("?")
            );
        }
        return Ok(());
    };
    let fps: u32 = args.next().map_or(Ok(30), |a| a.parse())?;
    let receiver = match Receiver::at(&name) {
        Ok(r) => r,
        Err(_) => discover(Duration::from_secs(3))?
            .into_iter()
            .find(|r| r.name().eq_ignore_ascii_case(&name))
            .ok_or_else(|| format!("no receiver named {name:?}"))?,
    };

    let began = Instant::now();
    let session = connect(&receiver, Options::default(), &mut Terminal)?;
    println!(
        "Connected in {:.1?}: {:?}",
        began.elapsed(),
        session.video_format()
    );

    let mut pictures = Pictures::new(std::io::stdin().lock());
    let (mut sent, mut dropped, mut heard) = (0u32, 0u32, 0u32);
    let began = Instant::now();
    while let Some(picture) = pictures.next()? {
        let time = Duration::from_secs(1) * (sent + dropped) / fps;
        std::thread::sleep((began + time).saturating_duration_since(Instant::now()));
        match session.send_h264(&picture, time)? {
            Sent::Queued => sent += 1,
            Sent::Dropped => dropped += 1,
        }
        // Keep the sound level with the picture.
        while Duration::from_millis(10) * heard <= time {
            session.send_sound(&beep(heard), Duration::from_millis(10) * heard)?;
            heard += 1;
        }
        while let Some(event) = session.next_event(Duration::ZERO) {
            println!("{:6.1?}  {event:?}", began.elapsed());
            if let Event::Stopped(_) = event {
                return Ok(());
            }
        }
    }
    session.stop();
    println!(
        "Sent {sent} pictures in {:.1?}, dropped {dropped}",
        began.elapsed()
    );
    Ok(())
}

/// The `n`th 10 ms of a tone that sounds for 100 ms every second.
fn beep(n: u32) -> Vec<i16> {
    (0..480)
        .flat_map(|i| {
            let t = (n * 480 + i) as f64 / 48_000.0;
            let on = n % 100 < 10;
            let v = if on {
                (t * 880.0 * std::f64::consts::TAU).sin() * 6000.0
            } else {
                0.0
            };
            [v as i16; 2]
        })
        .collect()
}

/// Splits a raw H.264 stream into pictures.
struct Pictures<R> {
    input: R,
    buffer: Vec<u8>,
    done: bool,
}

impl<R: Read> Pictures<R> {
    fn new(input: R) -> Pictures<R> {
        Pictures {
            input,
            buffer: Vec::new(),
            done: false,
        }
    }

    fn next(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        let mut chunk = [0; 65536];
        loop {
            if let Some(end) = self.end_of_first() {
                return Ok(Some(self.buffer.drain(..end).collect()));
            }
            if self.done {
                let rest = std::mem::take(&mut self.buffer);
                return Ok((!rest.is_empty()).then_some(rest));
            }
            let n = self.input.read(&mut chunk)?;
            self.done = n == 0;
            self.buffer.extend_from_slice(&chunk[..n]);
        }
    }

    /// Where the second picture starts, once all of the first is here.
    fn end_of_first(&self) -> Option<usize> {
        let b = &self.buffer;
        let mut seen_picture = false;
        for i in 0..b.len().saturating_sub(4) {
            if b[i..i + 3] != [0, 0, 1] {
                continue;
            }
            let slice = matches!(b[i + 3] & 0x1f, 1..=5);
            // A slice whose first bit is set starts a new picture; so does
            // anything else that follows a slice.
            if seen_picture && (!slice || b[i + 4] & 0x80 != 0) {
                return Some(if i > 0 && b[i - 1] == 0 { i - 1 } else { i });
            }
            seen_picture |= slice;
        }
        None
    }
}
