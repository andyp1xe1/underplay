//! Sends H.264 from standard input to a receiver, with a test tone.
//!
//! ```sh
//! cargo run --release --example cast    # list receivers
//! ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=30 \
//!     -c:v libx264 -bf 0 -g 15 -tune zerolatency -f h264 - |
//!     cargo run --release --example cast -- "Living Room" 30
//! ```
//!
//! Set `UNDERPLAY_LOG` to print log messages.

#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use underplay_send::{
    connect, discover, find, CancellationToken, Connecting, Directory, Event, Options, Receiver,
    Sent, Session, Sound, Step, Video,
};

struct Log;

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        let _ = writeln!(std::io::stderr(), "[{}] {}", r.level(), r.args());
    }
    fn flush(&self) {}
}

fn wait(steps: Connecting) -> underplay_send::Result<(Session, Video, Sound)> {
    for step in steps {
        match step {
            Step::AwaitingApproval => say(format_args!(
                "Waiting. If the TV or Mac asks, choose Accept."
            )),
            Step::Code(code, answer) => {
                say(format_args!("{code:?}:"));
                let tty = if cfg!(windows) { "CONIN$" } else { "/dev/tty" };
                let mut lines = BufReader::new(std::fs::File::open(tty)?).lines();
                if let Some(Ok(line)) = lines.next() {
                    answer.send(line);
                }
            }
            Step::WrongCode => say(format_args!("Wrong code.")),
            Step::Connected(session, video, sound) => return Ok((session, video, sound)),
            Step::Failed(error) => return Err(error),
            _ => {}
        }
    }
    unreachable!("the last step is `Connected` or `Failed`")
}

fn say(text: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn cancel_on_exit() -> std::result::Result<CancellationToken, ctrlc::Error> {
    let cancel = CancellationToken::new();
    let on_signal = cancel.clone();
    ctrlc::set_handler(move || {
        if on_signal.is_cancelled() {
            std::process::exit(1);
        }
        on_signal.cancel();
    })?;
    Ok(cancel)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("UNDERPLAY_LOG").is_some() {
        log::set_logger(&Log).expect("no other logger is set");
        log::set_max_level(log::LevelFilter::Debug);
    }
    let cancel = cancel_on_exit()?;
    let mut args = std::env::args().skip(1);
    let Some(name) = args.next() else {
        for r in discover(Duration::from_secs(3), &cancel)? {
            say(format_args!(
                "{}\t{}\t{}",
                r.name(),
                r.address(),
                r.model().unwrap_or("?")
            ));
        }
        return Ok(());
    };
    let fps: u32 = args.next().map_or(Ok(30), |a| a.parse())?;
    let receiver = match Receiver::at(&name) {
        Ok(r) => r,
        Err(_) => find(&name, Duration::from_secs(10), &cancel)?,
    };

    let options = Options {
        storage: Arc::new(
            Directory::for_app("underplay-examples").ok_or("no configuration directory")?,
        ),
        cancel,
        ..Options::default()
    };
    let began = Instant::now();
    let (session, mut video, mut sound) = wait(connect(&receiver, options)?)?;
    say(format_args!(
        "Connected in {:.1?}: {:?}",
        began.elapsed(),
        video.format()
    ));

    let mut pictures = Pictures::new(std::io::stdin().lock());
    let (mut sent, mut dropped, mut heard) = (0u32, 0u32, 0u32);
    let began = Instant::now();
    while let Some(picture) = pictures.next()? {
        let time = Duration::from_secs(1) * (sent + dropped) / fps;
        std::thread::sleep((began + time).saturating_duration_since(Instant::now()));
        match video.send(&picture, began + time)? {
            Sent::Queued => sent += 1,
            Sent::Dropped => dropped += 1,
        }
        while Duration::from_millis(10) * heard <= time {
            let _ = sound.send(&beep(heard), began + Duration::from_millis(10) * heard)?;
            heard += 1;
        }
        while let Some(event) = session.next_event(Duration::ZERO) {
            say(format_args!("{:6.1?}  {event:?}", began.elapsed()));
            if let Event::Stopped(_) = event {
                return Ok(());
            }
        }
    }
    session.stop();
    say(format_args!(
        "Sent {sent} pictures in {:.1?}, dropped {dropped}",
        began.elapsed()
    ));
    Ok(())
}
fn beep(n: u32) -> Vec<[i16; 2]> {
    (0..441)
        .map(|i| {
            let t = (n * 441 + i) as f64 / 44_100.0;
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
    fn end_of_first(&self) -> Option<usize> {
        let b = &self.buffer;
        let mut seen_picture = false;
        for i in 0..b.len().saturating_sub(4) {
            if b[i..i + 3] != [0, 0, 1] {
                continue;
            }
            let slice = matches!(b[i + 3] & 0x1f, 1..=5);
            if seen_picture && (!slice || b[i + 4] & 0x80 != 0) {
                return Some(if i > 0 && b[i - 1] == 0 { i - 1 } else { i });
            }
            seen_picture |= slice;
        }
        None
    }
}
