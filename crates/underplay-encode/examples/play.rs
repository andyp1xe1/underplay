//! Plays a video file on a receiver. Requires `ffmpeg` and `ffprobe`.
//!
//! ```sh
//! cargo run --release -p underplay-encode --example play -- video.mkv "Living Room"
//! ```
//!
//! Skips frames if the computer is too slow, so that they stay in step with the sound.

#![allow(clippy::disallowed_methods)]

use std::io::{Read, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use underplay_encode::{start, Encoded, Format, Frame, Options};
use underplay_send::{
    connect, find, CancellationToken, Connecting, Directory, Event, Receiver, Sent, Session, Sound,
    Step, Video, VideoFormat,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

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

const FRAMES_AHEAD: usize = 8;
const MAX_SKIP: Duration = Duration::from_millis(200);
const SOUND_CHUNK: Duration = Duration::from_millis(10);
const SOUND_CHUNK_BYTES: usize = 441 * 2 * 2;
// The receiver plays the last sound this long after it is sent.
const ENDING: Duration = Duration::from_millis(300);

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

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("give a video file")?;
    let name = args.next().ok_or("give the receiver's name or address")?;
    let cancel = cancel_on_exit()?;
    let source = Picture::of(&file)?;
    let receiver = match Receiver::at(&name) {
        Ok(r) => r,
        Err(_) => find(&name, Duration::from_secs(10), &cancel)?,
    };
    let options = underplay_send::Options {
        storage: Arc::new(
            Directory::for_app("underplay-examples").ok_or("no configuration directory")?,
        ),
        bitrate_kbps: 10_000,
        cancel,
        ..Default::default()
    };
    let (session, video, sound) = wait(connect(&receiver, options)?)?;
    let format = video.format();
    let picture = source.within(format);
    let (mut encoder, control, encoded) = start(Options {
        width: format.width.min(1920),
        height: format.height.min(1080),
        fps: picture.fps().ceil() as u32,
        bitrate_kbps: format.bitrate_kbps,
        keyframe_every: format.keyframe_every,
        ..Options::default()
    })?;

    let pictures = Decoder::start(&file, &picture.decoder_options())?;
    let pcm = Decoder::start(&file, "-map 0:a:0 -f s16le -ar 44100 -ac 2")?;
    let (frames, decoded) = sync_channel(FRAMES_AHEAD);
    std::thread::scope(|threads| {
        let session = session;
        threads.spawn(move || read_frames(pictures, picture.bytes(), &frames));
        let sender = threads.spawn(move || send(encoded, video));
        let mut decoded = decoded.into_iter().peekable();
        decoded.peek().ok_or("the file has no pictures")?;

        let begin = Instant::now();
        let speaker = threads.spawn(move || play_sound(pcm, sound, begin));
        let (mut skipped, mut last) = (0, None);
        for (pixels, time) in decoded.zip(picture.times()) {
            sleep_until(begin + time);
            let is_late = begin.elapsed() > time + picture.every;
            if is_late && last.is_some_and(|last| time - last < MAX_SKIP) {
                skipped += 1;
            } else {
                let frame = Frame::new(&pixels, picture.width, picture.height, Format::Bgra);
                encoder.push(&frame, begin + time)?;
                last = Some(time);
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
        }
        speaker.join().map_err(|_| "the sound thread panicked")?;
        std::thread::sleep(ENDING);
        drop(encoder);
        let dropped = sender.join().map_err(|_| "the video thread panicked")?;
        say(format_args!(
            "Played {:.1?}: {skipped} frames skipped, {dropped} dropped",
            begin.elapsed()
        ));
        Ok(())
    })
}

fn read_frames(mut decoder: Decoder, bytes: usize, frames: &SyncSender<Vec<u8>>) {
    while let Some(pixels) = decoder.read(bytes) {
        if frames.send(pixels).is_err() {
            return;
        }
    }
}

fn send(encoded: Encoded, mut video: Video) -> u32 {
    let mut dropped = 0;
    for (h264, time) in encoded {
        match video.send(&h264, time) {
            Ok(Sent::Queued) => {}
            Ok(Sent::Dropped) => dropped += 1,
            Err(_) => break,
        }
    }
    dropped
}

fn play_sound(mut decoder: Decoder, mut sound: Sound, begin: Instant) {
    let mut time = Duration::ZERO;
    while let Some(chunk) = decoder.read(SOUND_CHUNK_BYTES) {
        let samples = chunk.as_chunks().0.iter();
        let samples: Vec<_> = samples
            .map(|&[a, b, c, d]| [i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d])])
            .collect();
        sleep_until(begin + time);
        if sound.send(&samples, begin + time).is_err() {
            return;
        }
        time += SOUND_CHUNK;
    }
}

fn sleep_until(at: Instant) {
    std::thread::sleep(at.saturating_duration_since(Instant::now()));
}

#[derive(Clone, Copy)]
struct Picture {
    width: u32,
    height: u32,
    every: Duration,
}

impl Picture {
    fn of(file: &str) -> Result<Picture> {
        let wanted = "-v error -select_streams v:0 -of csv=p=0 \
                      -show_entries stream=width,height,r_frame_rate";
        let output = Command::new("ffprobe")
            .args(wanted.split_whitespace())
            .arg(file)
            .output()?;
        let text = String::from_utf8(output.stdout)?;
        let numbers = text.trim().split([',', '/']).map(str::parse);
        let numbers = numbers.collect::<std::result::Result<Vec<u32>, _>>();
        let Ok([width, height, frames, seconds]) = numbers.as_deref() else {
            return Err("the file has no video".into());
        };
        Ok(Picture {
            width: *width,
            height: *height,
            every: Duration::from_secs(1) * *seconds / (*frames).max(1),
        })
    }

    fn within(self, format: VideoFormat) -> Picture {
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let across = f64::from(format.width.min(1920)) / width;
        let down = f64::from(format.height.min(1080)) / height;
        let scale = across.min(down).min(1.0);
        let even = |size: f64| ((size * scale / 2.0).round() as u32 * 2).max(2);
        Picture {
            width: even(width),
            height: even(height),
            every: self.every.max(Duration::from_secs(1) / format.max_fps),
        }
    }

    fn fps(self) -> f64 {
        1.0 / self.every.as_secs_f64()
    }

    fn bytes(self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    fn times(self) -> impl Iterator<Item = Duration> {
        (0..).map(move |n| self.every * n)
    }

    fn decoder_options(self) -> String {
        let Picture { width, height, .. } = self;
        let nanos = self.every.as_nanos();
        format!(
            "-map 0:v:0 -vf fps=1000000000/{nanos},scale={width}:{height}:flags=bilinear \
             -f rawvideo -pix_fmt bgra"
        )
    }
}

struct Decoder {
    process: Child,
    output: ChildStdout,
}

impl Decoder {
    fn start(file: &str, options: &str) -> Result<Decoder> {
        let mut process = Command::new("ffmpeg")
            .args(["-v", "error", "-i", file])
            .args(options.split_whitespace())
            .arg("-")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = process.stdout.take().ok_or("ffmpeg has no output")?;
        Ok(Decoder { process, output })
    }

    fn read(&mut self, bytes: usize) -> Option<Vec<u8>> {
        let mut data = Vec::with_capacity(bytes);
        let read = self.output.by_ref().take(bytes as u64);
        let read = { read }.read_to_end(&mut data).ok()?;
        (read == bytes).then_some(data)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
