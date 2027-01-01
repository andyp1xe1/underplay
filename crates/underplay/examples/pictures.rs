//! Shows pictures made by this program on a receiver, with a beep for each.
//!
//! ```sh
//! cargo run --release -p underplay --example pictures -- "Living Room"
//! ```

#![allow(clippy::disallowed_methods)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use underplay::{
    find, from_app, show, CancellationToken, Directory, Format, Frame, Options, Receiver,
};
use underplay::{Source, Step};

const WIDTH: usize = 640;
const HEIGHT: usize = 360;
const PICTURES: usize = 9;

fn picture(number: usize) -> Vec<u8> {
    let bar = WIDTH * number / PICTURES;
    let row = (0..WIDTH).flat_map(|x| if x < bar { [90, 200, 90, 0] } else { [40; 4] });
    row.collect::<Vec<u8>>().repeat(HEIGHT)
}

fn beep() -> Vec<[i16; 2]> {
    let wave = |n: usize| (n as f32 * 0.125).sin() * 6000.0;
    (0..4410).map(|n| [wave(n) as i16; 2]).collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let name = std::env::args().nth(1);
    let name = name.ok_or("give the receiver's name or address")?;
    let receiver = match Receiver::at(&name) {
        Ok(receiver) => receiver,
        Err(_) => find(&name, Duration::from_secs(10), &CancellationToken::new())?,
    };
    let first = picture(0);
    let (app, mut video, mut sound) = from_app(&Frame::new(
        &first,
        WIDTH as u32,
        HEIGHT as u32,
        Format::Bgra,
    ));
    let options = Options {
        storage: Arc::new(
            Directory::for_app("underplay-examples").ok_or("no configuration directory")?,
        ),
        ..Options::default()
    };
    let (tv, steps) = show(&receiver, Source::App(app), options)?;
    let mut tv = Some(tv);
    for step in steps {
        match step {
            Step::Code(code, answer) => {
                println!("{code:?}:");
                if let Some(Ok(line)) = std::io::stdin().lines().next() {
                    answer.send(line);
                }
            }
            Step::Showing(_) if tv.is_some() => {
                for number in 1..=PICTURES {
                    std::thread::sleep(Duration::from_millis(400));
                    let data = picture(number);
                    let frame = Frame::new(&data, WIDTH as u32, HEIGHT as u32, Format::Bgra);
                    video.push(&frame, Instant::now())?;
                    sound.push(&beep(), Instant::now())?;
                }
                std::thread::sleep(Duration::from_secs(2));
                tv = None;
            }
            Step::Problem(error) => println!("{error}"),
            Step::Ended(end) => println!("Ended: {end:?}"),
            _ => {}
        }
    }
    Ok(())
}
