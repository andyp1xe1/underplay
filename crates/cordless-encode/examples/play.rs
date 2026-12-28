//! Plays a video file on a receiver. Requires `ffmpeg` and `ffprobe`.
//!
//! ```sh
//! cargo run --release -p cordless-encode --example play -- video.mkv "Living Room"
//! ```

#![allow(clippy::disallowed_methods)]

use std::io::{Read, Write};
use std::process::{ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use cordless_encode::{start, Encoded, Format, Frame, Options};
use cordless_send::{connect, find, Code, Event, Prompts, Receiver, Sent, Sound, Video};
use cordless_sound::Converter;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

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

const SOUND: cordless_sound::Format = cordless_sound::Format {
    sample_rate: 48_000,
    channels: 2,
};
const SOUND_CHUNK: Duration = Duration::from_millis(10);
const SOUND_CHUNK_BYTES: usize = 480 * 2 * 2;

struct Picture {
    width: u32,
    height: u32,
    every: Duration,
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("give a video file")?;
    let name = args.next().ok_or("give the receiver's name or address")?;
    let Picture {
        width,
        height,
        every,
    } = probe(&file)?;
    let mut pictures = decode(&file, "-map 0:v:0 -f rawvideo -pix_fmt bgra")?;
    let pcm = decode(&file, "-map 0:a:0 -f s16le -ar 48000 -ac 2")?;
    let mut pixels = vec![0; width as usize * height as usize * 4];
    pictures.read_exact(&mut pixels)?;

    let receiver = match Receiver::at(&name) {
        Ok(r) => r,
        Err(_) => find(&name, Duration::from_secs(10))?,
    };
    let options = cordless_send::Options {
        bitrate_kbps: 10_000,
        ..Default::default()
    };
    let (session, video, sound) = connect(&receiver, options, &mut Terminal)?;
    let format = video.format();
    let (mut encoder, control, encoded) = start(Options {
        width: format.width.min(1920),
        height: format.height.min(1080),
        fps: (1.0 / every.as_secs_f64()).ceil().min(60.0) as u32,
        bitrate_kbps: format.bitrate_kbps,
        keyframe_every: format.keyframe_every,
    })?;

    let begin = Instant::now();
    let sender = std::thread::spawn(move || send(encoded, video));
    let speaker = std::thread::spawn(move || play_sound(pcm, sound, begin));
    let (mut count, mut late) = (0, 0);
    loop {
        let time = every * count;
        sleep_until(begin + time);
        late += u32::from(begin.elapsed() > time + every);
        encoder.push(&Frame::new(&pixels, width, height, Format::Bgra), time)?;
        count += 1;
        while let Some(event) = session.next_event(Duration::ZERO) {
            println!("{:6.1?}  {event:?}", begin.elapsed());
            match event {
                Event::Keyframe => control.request_keyframe(),
                Event::Bitrate { kbps } => control.set_bitrate(kbps),
                Event::Stopped(_) => return Ok(()),
                _ => {}
            }
        }
        if pictures.read_exact(&mut pixels).is_err() {
            break;
        }
    }
    speaker.join().map_err(|_| "the sound thread panicked")??;
    drop(encoder);
    let dropped = sender.join().map_err(|_| "the video thread panicked")??;
    session.stop();
    println!(
        "Played {count} pictures in {:.1?}: {late} late, {dropped} dropped",
        begin.elapsed()
    );
    Ok(())
}

fn send(encoded: Encoded, mut video: Video) -> Result<u32> {
    let mut dropped = 0;
    for (h264, time) in encoded {
        dropped += u32::from(video.send(&h264, time)? == Sent::Dropped);
    }
    Ok(dropped)
}

fn play_sound(mut pcm: ChildStdout, mut sound: Sound, begin: Instant) -> Result<()> {
    let mut converter = Converter::new(SOUND)?;
    let mut chunk = [0; SOUND_CHUNK_BYTES];
    let mut time = Duration::ZERO;
    while pcm.read_exact(&mut chunk).is_ok() {
        let samples = chunk.chunks_exact(2);
        let samples: Vec<i16> = samples.map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let converted = converter.convert(&samples, time);
        sleep_until(begin + time);
        sound.send(&converted.samples, converted.time)?;
        time += SOUND_CHUNK;
    }
    Ok(())
}

fn sleep_until(at: Instant) {
    std::thread::sleep(at.saturating_duration_since(Instant::now()));
}

fn probe(file: &str) -> Result<Picture> {
    let wanted = "-v error -select_streams v:0 -of csv=p=0 \
                  -show_entries stream=width,height,r_frame_rate";
    let output = Command::new("ffprobe")
        .args(wanted.split_whitespace())
        .arg(file)
        .output()?;
    let text = String::from_utf8(output.stdout)?;
    let numbers = text.trim().split([',', '/']).map(str::parse);
    let numbers = numbers.collect::<std::result::Result<Vec<u32>, _>>()?;
    let [width, height, frames, seconds] = numbers[..] else {
        return Err("the file has no video".into());
    };
    Ok(Picture {
        width,
        height,
        every: Duration::from_secs(1) * seconds / frames.max(1),
    })
}

fn decode(file: &str, output: &str) -> Result<ChildStdout> {
    let mut decoder = Command::new("ffmpeg")
        .args(["-v", "error", "-i", file])
        .args(output.split_whitespace())
        .arg("-")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    Ok(decoder.stdout.take().ok_or("ffmpeg has no output")?)
}
