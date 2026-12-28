//! Encodes a test pattern and sends it to a receiver, with a test tone.
//!
//! ```sh
//! cargo run --release -p cordless-encode --example slides -- "Living Room" 30
//! ```
//!
//! The pattern moves for the first two thirds of the duration, then stops.

#![allow(clippy::disallowed_methods)]

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cordless_encode::{start, Format, Frame, Options};
use cordless_send::{connect, find, Code, Event, Prompts, Receiver, Request};

struct Terminal;

impl Prompts for Terminal {
    fn awaiting_approval(&mut self) {
        println!("Waiting. If the TV or Mac asks, choose Accept.");
    }

    fn enter_code(&mut self, code: Code) -> Option<String> {
        print!("{code:?}: ");
        std::io::stdout().flush().ok()?;
        std::io::stdin().lines().next()?.ok()
    }
}

const W: usize = 1920;
const H: usize = 1080;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or("give the receiver's name or address")?;
    let seconds: u64 = args.next().map_or(Ok(30), |a| a.parse())?;
    let receiver = match Receiver::at(&name) {
        Ok(r) => r,
        Err(_) => find(&name, Duration::from_secs(10))?,
    };
    let session = Arc::new(connect(&receiver, Default::default(), &mut Terminal)?);
    let format = session.video_format();
    let options = Options {
        width: format.width.min(1920),
        height: format.height.min(1080),
        fps: format.max_fps.min(30),
        bitrate_kbps: format.bitrate_kbps,
        keyframe_every: format.keyframe_every,
    };
    let output = session.clone();
    let mut encoder = start(options, move |h264, time| {
        let _ = output.send_h264(h264, time);
    })?;
    let control = encoder.control();
    session.on_request(Some(Box::new(move |request| match request {
        Request::Keyframe => control.request_keyframe(),
        Request::Bitrate { kbps } => control.set_bitrate(kbps),
        _ => {}
    })));
    println!("Encoding with {}", encoder.name());

    let mut picture = vec![0u8; W * H * 4];
    let begin = Instant::now();
    let mut beeps = 0;
    let mut frames = 0;
    while begin.elapsed() < Duration::from_secs(seconds) {
        let time = begin.elapsed();
        if time < Duration::from_secs(seconds) * 2 / 3 {
            draw(&mut picture, time);
            encoder.push(
                &Frame::new(&picture, W as u32, H as u32, Format::Bgra),
                time,
            )?;
            frames += 1;
        }
        while Duration::from_millis(10) * beeps <= time {
            session.send_sound(&beep(beeps), Duration::from_millis(10) * beeps)?;
            beeps += 1;
        }
        while let Some(event) = session.next_event(Duration::ZERO) {
            println!("{:6.1?}  {event:?}", begin.elapsed());
            if let Event::Stopped(_) = event {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(33).saturating_sub(begin.elapsed() - time));
    }
    drop(encoder);
    session.stop();
    println!("Pushed {frames} pictures in {:.1?}", begin.elapsed());
    Ok(())
}
fn draw(picture: &mut [u8], time: Duration) {
    const BARS: [[u8; 4]; 6] = [
        [90, 40, 30, 0],
        [40, 110, 40, 0],
        [40, 50, 140, 0],
        [120, 110, 30, 0],
        [110, 40, 110, 0],
        [30, 120, 130, 0],
    ];
    let ms = time.as_millis() as usize;
    let x = ms % 4000 * (W - 200) / 4000;
    let y = if ms % 1000 < 100 { 0 } else { 440 };
    let row: Vec<u8> = (0..W).flat_map(|i| BARS[i * 6 / W]).collect();
    for (n, r) in picture.chunks_exact_mut(W * 4).enumerate() {
        r.copy_from_slice(&row);
        if (y..y + 200).contains(&n) {
            r[x * 4..(x + 200) * 4].fill(255);
        }
    }
}
fn beep(n: u32) -> Vec<i16> {
    (0..441)
        .flat_map(|i| {
            let t = (n * 441 + i) as f64 / 44_100.0;
            let v = (t * 880.0 * std::f64::consts::TAU).sin() * 6000.0;
            [if n % 100 < 10 { v as i16 } else { 0 }; 2]
        })
        .collect()
}
