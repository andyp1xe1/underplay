//! Encodes a test pattern and sends it to a receiver, with a test tone.
//!
//! ```sh
//! cargo run --release -p underplay-encode --example slides -- "Living Room" 30
//! ```
//!
//! The pattern moves for the first two thirds of the duration, then stops.

#![allow(clippy::disallowed_methods)]

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use underplay_encode::{start, Format, Frame, Options};
use underplay_send::{
    connect, find, CancellationToken, Connecting, Directory, Event, Receiver, Session, Sound, Step,
    Video,
};

fn wait(steps: Connecting) -> underplay_send::Result<(Session, Video, Sound)> {
    for step in steps {
        match step {
            Step::AwaitingApproval => say(format_args!(
                "Waiting. If the TV or Mac asks, choose Accept."
            )),
            Step::Code(code, answer) => {
                say(format_args!("{code:?}:"));
                if let Some(Ok(line)) = std::io::stdin().lines().next() {
                    answer.send(line);
                }
            }
            Step::Connected(session, video, sound) => return Ok((session, video, sound)),
            Step::Failed(error) => return Err(error),
            _ => {}
        }
    }
    unreachable!("the last step is `Connected` or `Failed`")
}

const W: usize = 1920;
const H: usize = 1080;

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or("give the receiver's name or address")?;
    let seconds: u64 = args.next().map_or(Ok(30), |a| a.parse())?;
    let cancel = cancel_on_exit()?;
    let receiver = match Receiver::at(&name) {
        Ok(r) => r,
        Err(_) => find(&name, Duration::from_secs(10), &cancel)?,
    };
    let options = underplay_send::Options {
        storage: Arc::new(
            Directory::for_app("underplay-examples").ok_or("no configuration directory")?,
        ),
        cancel,
        ..Default::default()
    };
    let (session, mut video, mut sound) = wait(connect(&receiver, options)?)?;
    let format = video.format();
    let (mut encoder, control, encoded) = start(Options {
        width: format.width.min(1920),
        height: format.height.min(1080),
        fps: format.max_fps.min(30),
        bitrate_kbps: format.bitrate_kbps,
        keyframe_every: format.keyframe_every,
        ..Options::default()
    })?;
    let sender = std::thread::spawn(move || -> underplay_send::Result<()> {
        for (h264, time) in encoded {
            let _ = video.send(&h264, time)?;
        }
        Ok(())
    });
    say(format_args!("Encoding with {}", encoder.name()));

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
                begin + time,
            )?;
            frames += 1;
        }
        while Duration::from_millis(10) * beeps <= time {
            let _ = sound.send(&beep(beeps), begin + Duration::from_millis(10) * beeps)?;
            beeps += 1;
        }
        while let Some(event) = session.next_event(Duration::ZERO) {
            say(format_args!("{:6.1?}  {event:?}", begin.elapsed()));
            match event {
                Event::Keyframe => control.request_keyframe(),
                Event::Bitrate { kbps } => control.set_bitrate(kbps),
                Event::Stopped(_) => return Ok(()),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(33).saturating_sub(begin.elapsed() - time));
    }
    drop(encoder);
    let _ = sender.join();
    session.stop();
    say(format_args!(
        "Pushed {frames} pictures in {:.1?}",
        begin.elapsed()
    ));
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
    for (n, r) in picture
        .as_chunks_mut::<{ W * 4 }>()
        .0
        .iter_mut()
        .enumerate()
    {
        r.copy_from_slice(&row);
        if (y..y + 200).contains(&n) {
            r[x * 4..(x + 200) * 4].fill(255);
        }
    }
}
fn beep(n: u32) -> Vec<[i16; 2]> {
    (0..441)
        .map(|i| {
            let t = (n * 441 + i) as f64 / 44_100.0;
            let v = (t * 880.0 * std::f64::consts::TAU).sin() * 6000.0;
            [if n % 100 < 10 { v as i16 } else { 0 }; 2]
        })
        .collect()
}
