//! Converts 16-bit PCM to 44.1 kHz stereo.
//!
//! ```
//! use std::time::Instant;
//! use underplay_sound::{Converter, Format};
//!
//! let mut converter = Converter::new(Format { sample_rate: 48_000, channels: 1 })?;
//! let captured = Instant::now();
//! let sound = converter.convert(&[0; 480], captured);
//! assert_eq!(sound.time, captured);
//! # Ok::<(), underplay_sound::UnsupportedFormat>(())
//! ```

use std::time::{Duration, Instant};

/// Output sample rate in Hz.
pub const SAMPLE_RATE: u32 = 44_100;

const TAPS: usize = 32;
const LOWPASS: f64 = 0.95;

const MAX_GAP: Duration = Duration::from_millis(50);

/// Input format. Samples are interleaved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// 8000 to 192000 Hz.
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: u8,
}

/// Sample rate or channel count outside the range of [`Format`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnsupportedFormat(pub Format);

impl std::fmt::Display for UnsupportedFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Format {
            sample_rate,
            channels,
        } = self.0;
        write!(
            f,
            "unsupported sound: {sample_rate} Hz, {channels} channels"
        )
    }
}

impl std::error::Error for UnsupportedFormat {}

/// Output of [`Converter::convert`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sound {
    /// Left and right values at 44.1 kHz.
    pub samples: Vec<[i16; 2]>,
    /// Capture time of the first sample.
    pub time: Instant,
}

/// Converts one stream.
pub struct Converter {
    format: Format,
    step: u64,
    phases: u64,
    filters: Vec<[f32; TAPS]>,
    input: Vec<[f32; 2]>,
    at: u64,
    start: Option<Instant>,
    received: u64,
    converted: u64,
}

impl Converter {
    /// Creates a converter for `format`.
    pub fn new(format: Format) -> Result<Converter, UnsupportedFormat> {
        let valid = (8_000..=192_000).contains(&format.sample_rate);
        if !valid || !(1..=2).contains(&format.channels) {
            return Err(UnsupportedFormat(format));
        }
        let (from, to) = (format.sample_rate as u64, SAMPLE_RATE as u64);
        let divisor = gcd(from, to);
        let phases = to / divisor;
        let cutoff = (to as f64 / from as f64).min(1.0) * LOWPASS;
        let filter = |phase| blackman_sinc(phase as f64 / phases as f64, cutoff);
        let mut converter = Converter {
            format,
            step: from / divisor,
            phases,
            filters: (0..phases).filter(|_| from != to).map(filter).collect(),
            input: Vec::new(),
            at: 0,
            start: None,
            received: 0,
            converted: 0,
        };
        converter.restart(None);
        Ok(converter)
    }

    fn restart(&mut self, start: Option<Instant>) {
        let lead = if self.filters.is_empty() {
            0
        } else {
            TAPS / 2 - 1
        };
        self.input = vec![[0.0; 2]; lead];
        (self.at, self.start) = (0, start);
        (self.received, self.converted) = (0, 0);
    }

    /// Converts samples captured from `time` on. The output lags by up to 16 samples.
    pub fn convert(&mut self, pcm: &[i16], time: Instant) -> Sound {
        let expected = self
            .start
            .map(|start| start + length(self.received, self.format.sample_rate));
        let follows = expected.is_some_and(|at| {
            let late = time.saturating_duration_since(at);
            let early = at.saturating_duration_since(time);
            late.max(early) <= MAX_GAP
        });
        if !follows {
            self.restart(Some(time));
        }
        let channels = self.format.channels as usize;
        let samples = pcm.chunks_exact(channels);
        self.received += samples.len() as u64;
        let stereo = samples.map(|s| [s[0] as f32, s[channels - 1] as f32]);
        self.input.extend(stereo);
        let time = self.start.unwrap_or(time) + length(self.converted, SAMPLE_RATE);
        let samples = self.resample();
        self.converted += samples.len() as u64;
        Sound { samples, time }
    }

    fn resample(&mut self) -> Vec<[i16; 2]> {
        let to_i16 = |v: f32| v.round() as i16;
        if self.filters.is_empty() {
            return self.input.drain(..).map(|s| s.map(to_i16)).collect();
        }
        let mut out = Vec::new();
        loop {
            let first = (self.at / self.phases) as usize;
            let phase = self.at % self.phases;
            let Some(window) = self.input.get(first..first + TAPS) else {
                self.input.drain(..first.min(self.input.len()));
                self.at = phase;
                return out;
            };
            let mut sample = [0.0f32; 2];
            for (input, factor) in window.iter().zip(&self.filters[phase as usize]) {
                sample[0] += input[0] * factor;
                sample[1] += input[1] * factor;
            }
            out.push(sample.map(to_i16));
            self.at += self.step;
        }
    }
}

fn blackman_sinc(offset: f64, cutoff: f64) -> [f32; TAPS] {
    use std::f64::consts::PI;
    let half = TAPS as f64 / 2.0;
    let factors: [f64; TAPS] = std::array::from_fn(|i| {
        let x = i as f64 - (half - 1.0) - offset;
        let sinc = if x.abs() < 1e-9 {
            cutoff
        } else {
            (PI * x * cutoff).sin() / (PI * x)
        };
        let window = 0.42 + 0.5 * (PI * x / half).cos() + 0.08 * (2.0 * PI * x / half).cos();
        if x.abs() < half {
            sinc * window
        } else {
            0.0
        }
    });
    let sum: f64 = factors.iter().sum();
    factors.map(|f| (f / sum) as f32)
}

fn length(samples: u64, rate: u32) -> Duration {
    Duration::from_secs_f64(samples as f64 / rate as f64)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)]

    use super::*;

    fn format(sample_rate: u32, channels: u8) -> Format {
        Format {
            sample_rate,
            channels,
        }
    }

    fn sine(rate: u32, seconds: f64) -> Vec<i16> {
        (0..(rate as f64 * seconds) as usize)
            .flat_map(|i| {
                let t = i as f64 / rate as f64;
                let v = ((t * 1000.0 * std::f64::consts::TAU).sin() * 20_000.0) as i16;
                [v, -v]
            })
            .collect()
    }

    #[test]
    fn leaves_44_100_hz_stereo_unchanged() {
        let pcm = sine(SAMPLE_RATE, 0.1);
        let mut c = Converter::new(format(SAMPLE_RATE, 2)).unwrap();
        let time = Instant::now();
        let expected = Sound {
            samples: pcm.chunks_exact(2).map(|s| [s[0], s[1]]).collect(),
            time,
        };
        assert_eq!(c.convert(&pcm, time), expected);
    }

    #[test]
    fn resamples_without_audible_error() {
        for (rate, piece) in [(48_000, 480), (48_000, 1023), (96_000, 960), (32_000, 7)] {
            let mut c = Converter::new(format(rate, 2)).unwrap();
            let start = Instant::now();
            let (mut out, mut done) = (Vec::new(), 0);
            for pcm in sine(rate, 1.0).chunks(piece * 2) {
                let sound = c.convert(pcm, start + length(done, rate));
                let expected = out.len() as f64 / SAMPLE_RATE as f64;
                assert!(((sound.time - start).as_secs_f64() - expected).abs() < 1e-6);
                out.extend(sound.samples);
                done += pcm.len() as u64 / 2;
            }
            assert!(out.len() > 44_000, "{}", out.len());
            for (i, s) in out.iter().enumerate().skip(100) {
                let t = i as f64 / SAMPLE_RATE as f64;
                let expected = (t * 1000.0 * std::f64::consts::TAU).sin() * 20_000.0;
                assert!(
                    (s[0] as f64 - expected).abs() < 60.0,
                    "{rate} Hz, {i}: {s:?}"
                );
                assert!((s[0] as i32 + s[1] as i32).abs() <= 2);
            }
        }
    }

    #[test]
    fn duplicates_mono_and_restarts_after_gaps() {
        let mut c = Converter::new(format(SAMPLE_RATE, 1)).unwrap();
        let start = Instant::now();
        let sound = c.convert(&[7, 8], start);
        assert_eq!(sound.samples, [[7, 7], [8, 8]]);
        let sound = c.convert(&[9], start + Duration::from_millis(40));
        assert!(sound.time < start + Duration::from_millis(1));
        for time in [start + Duration::from_secs(2), start] {
            assert_eq!(c.convert(&[9], time).time, time);
        }
    }

    #[test]
    fn rejects_other_formats() {
        for f in [format(48_000, 0), format(48_000, 6), format(1, 2)] {
            assert_eq!(Converter::new(f).err(), Some(UnsupportedFormat(f)));
        }
    }
}
