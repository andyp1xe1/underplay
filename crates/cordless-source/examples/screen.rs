//! Records a virtual screen, an existing screen or a window as H.264.
//!
//! ```sh
//! cargo run --release -p cordless-source --example screen -- virtual recording.h264 [permission.txt]
//! ```
//!
//! The first argument is `virtual`, `existing` or `window`. The permission is saved in the last file,
//! so that the desktop asks only once.

#![allow(clippy::disallowed_methods)]

use std::fs::File;
use std::io::Write;

use cordless_encode::{start, Format, Frame, Options};
use cordless_source::{self as source, CancellationToken, Screen, ScreenOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let kind = match args.next().as_deref() {
        Some("virtual") => Screen::Virtual {
            width: 1920,
            height: 1080,
        },
        Some("existing") => Screen::Existing,
        Some("window") => Screen::Window,
        _ => return Err("give virtual, existing or window".into()),
    };
    let mut recording = File::create(args.next().ok_or("give a file for the recording")?)?;
    let permission = args.next();
    let remembered = permission.as_ref().map(std::fs::read_to_string);
    let options = ScreenOptions {
        remembered: remembered.and_then(Result::ok),
        ..ScreenOptions::default()
    };
    let cancel: CancellationToken = options.cancel.clone();
    ctrlc::set_handler(move || cancel.cancel())?;
    println!("The desktop asks for permission.");
    let (screen, pictures) = source::screen(kind, options)?;
    if let (Some(file), Some(remembered)) = (permission, screen.remembered()) {
        std::fs::write(file, remembered)?;
    }
    println!("The screen is ready. Ctrl-C ends.");
    let (mut encoder, _control, mut encoded) = start(Options {
        fps: 60,
        ..Options::default()
    })?;
    let writer =
        std::thread::spawn(move || encoded.try_for_each(|(h264, _)| recording.write_all(&h264)));
    let mut count = 0;
    for picture in pictures {
        let mut frame = Frame::new(&picture.data, picture.width, picture.height, Format::Bgra);
        frame.stride = picture.stride;
        encoder.push(&frame, picture.time)?;
        count += 1;
    }
    drop(encoder);
    writer.join().map_err(|_| "the writer panicked")??;
    println!("The screen has ended after {count} pictures.");
    Ok(())
}
