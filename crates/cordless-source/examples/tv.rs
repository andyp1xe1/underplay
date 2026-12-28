//! Adds a screen and a speaker to the computer, and sends them to a receiver.
//!
//! ```sh
//! cargo run --release -p cordless-source --example tv -- "Living Room"
//! ```
//!
//! Ends with Ctrl-C, on the receiver, or by stopping the screen in the desktop.

#![allow(clippy::disallowed_methods)]

use std::time::Duration;

use cordless_encode::{start, Encoded, Encoder};
use cordless_send::{connect, find, Connecting, Event, Receiver, Session, Step, Video};
use cordless_source::{
    self as source, CancellationToken, Gpu, OpenScreen, Pictures, Screen, ScreenOptions, Sound,
    Speaker,
};
use cordless_storage::{Directory, Storage};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MAX_WIDTH: u32 = 1920;
const MAX_HEIGHT: u32 = 1080;
const MAX_FPS: u32 = 60;

fn wait(steps: Connecting) -> cordless_send::Result<(Session, Video, cordless_send::Sound)> {
    for step in steps {
        match step {
            Step::AwaitingApproval => println!("Waiting. If the TV or Mac asks, choose Accept."),
            Step::Code(code, answer) => {
                println!("{code:?}:");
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

fn main() -> Result<()> {
    let name = std::env::args().nth(1);
    let name = name.ok_or("give the receiver's name or address")?;
    let cancel = CancellationToken::new();
    let on_signal = cancel.clone();
    ctrlc::set_handler(move || on_signal.cancel())?;

    let receiver = match Receiver::at(&name) {
        Ok(receiver) => receiver,
        Err(_) => find(&name, Duration::from_secs(10), &cancel)?,
    };
    let options = cordless_send::Options {
        bitrate_kbps: 10_000,
        cancel: cancel.clone(),
        ..Default::default()
    };
    let (session, video, tv_sound) = wait(connect(&receiver, options)?)?;
    let format = video.format();
    let (width, height) = (format.width.min(MAX_WIDTH), format.height.min(MAX_HEIGHT));
    let fps = format.max_fps.min(MAX_FPS);
    let (encoder, control, encoded) = start(cordless_encode::Options {
        width,
        height,
        fps,
        bitrate_kbps: format.bitrate_kbps,
        keyframe_every: format.keyframe_every,
    })?;
    let size = Screen::Virtual { width, height };
    let (screen, pictures) = add_screen(size, fps, encoder.gpu()?, &cancel)?;
    let name = receiver.name();
    let (speaker, sound) = source::speaker(Speaker::Virtual(&name))?;
    println!("Use the new screen, and select the speaker {name:?}. Ctrl-C ends.");

    std::thread::scope(|threads| {
        threads.spawn(|| {
            let _end = cancel.clone().drop_guard();
            encode(pictures, encoder)
        });
        threads.spawn(|| send(encoded, video));
        threads.spawn(|| play(sound, tv_sound));
        while let Some(event) = session.next_event(Duration::MAX) {
            println!("{event:?}");
            match event {
                Event::Keyframe => control.request_keyframe(),
                Event::Bitrate { kbps } => control.set_bitrate(kbps),
                Event::Stopped(_) => break,
                _ => {}
            }
        }
        drop((screen, speaker));
    });
    Ok(())
}

fn add_screen(
    size: Screen,
    fps: u32,
    gpu: Gpu,
    cancel: &CancellationToken,
) -> Result<(OpenScreen, Pictures)> {
    let storage = Directory::for_app("cordless").ok_or("no directory for the permission")?;
    let remembered = storage.load("screen")?.map(String::from_utf8).transpose()?;
    let options = ScreenOptions {
        fps,
        remembered,
        cancel: cancel.clone(),
        ..ScreenOptions::new(gpu)
    };
    let (screen, pictures) = source::screen(size, options)?;
    if let Some(permission) = screen.remembered() {
        storage.save("screen", permission.as_bytes())?;
    }
    Ok((screen, pictures))
}

fn encode(pictures: Pictures, mut encoder: Encoder) {
    for picture in pictures {
        if let Err(e) = encoder.push_gpu(picture) {
            return println!("The encoder failed: {e}");
        }
    }
}

fn send(encoded: Encoded, mut video: Video) {
    for (h264, time) in encoded {
        if video.send(&h264, time).is_err() {
            return;
        }
    }
}

fn play(sound: Sound, mut tv: cordless_send::Sound) {
    for (samples, time) in sound {
        if tv.send(&samples, time).is_err() {
            return;
        }
    }
}
