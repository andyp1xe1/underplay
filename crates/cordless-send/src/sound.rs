//! Turns the app's sound into what AirPlay takes: 44.1 kHz stereo in
//! frames of 352 samples.

use std::time::Duration;

pub(crate) const RATE: u32 = 44_100;
/// Samples (per channel) in one AirPlay sound frame.
pub(crate) const FRAME: usize = 352;
/// Filter length per output sample, on the input side.
const TAPS: usize = 32;
/// Sound further than this from where it should be starts anew.
const MAX_SHIFT: f64 = 0.05;

/// The layout of the sound an app sends: signed 16-bit, interleaved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundFormat {
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: u8,
}

impl Default for SoundFormat {
    fn default() -> SoundFormat {
        SoundFormat {
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

impl SoundFormat {
    pub(crate) fn is_valid(&self) -> bool {
        (8_000..=192_000).contains(&self.sample_rate) && (1..=2).contains(&self.channels)
    }
}

/// One 352-sample frame, ready to send.
#[derive(Debug, PartialEq)]
pub(crate) struct SoundFrame {
    /// Its first sample's position at 44.1 kHz.
    pub pts: u64,
    /// Little-endian 16-bit stereo.
    pub data: Vec<u8>,
}

pub(crate) struct Converter {
    format: SoundFormat,
    /// Output step in input samples is `num / den`.
    num: u64,
    den: u64,
    /// `den` filters of [`TAPS`] coefficients; empty at 44.1 kHz.
    filters: Vec<[f32; TAPS]>,
    /// Input not used up yet, stereo.
    input: Vec<[f32; 2]>,
    /// The next output sample's place in `input`, in `1 / den`.
    at: u64,
    output: Vec<[f32; 2]>,
    /// Position of `output[0]` at 44.1 kHz; `None` before the first sound.
    pts: Option<u64>,
    /// When the next input should start, in seconds.
    expected: f64,
}

impl Converter {
    pub fn new(format: SoundFormat) -> Converter {
        let g = gcd(format.sample_rate as u64, RATE as u64);
        let (num, den) = (format.sample_rate as u64 / g, RATE as u64 / g);
        let filters = if num == den {
            Vec::new()
        } else {
            let cutoff = (RATE as f64 / format.sample_rate as f64).min(1.0) * 0.95;
            (0..den)
                .map(|p| filter(p as f64 / den as f64, cutoff))
                .collect()
        };
        Converter {
            format,
            num,
            den,
            filters,
            input: Vec::new(),
            at: 0,
            output: Vec::new(),
            pts: None,
            expected: 0.0,
        }
    }

    /// Takes sound that starts at `time` and returns the full frames.
    pub fn push(&mut self, pcm: &[i16], time: Duration) -> Vec<SoundFrame> {
        let time = time.as_secs_f64();
        if self.pts.is_none() || (time - self.expected).abs() > MAX_SHIFT {
            self.input = vec![
                [0.0; 2];
                if self.filters.is_empty() {
                    0
                } else {
                    TAPS / 2 - 1
                }
            ];
            self.at = 0;
            self.output.clear();
            self.pts = Some((time * RATE as f64).round() as u64);
            self.expected = time;
        }
        let ch = self.format.channels as usize;
        self.expected += (pcm.len() / ch) as f64 / self.format.sample_rate as f64;
        self.input.extend(
            pcm.chunks_exact(ch)
                .map(|s| [s[0] as f32, s[ch - 1] as f32]),
        );
        self.convert();

        let mut frames = Vec::new();
        let mut used = 0;
        while self.output.len() - used >= FRAME {
            let pts = self.pts.unwrap_or_default();
            let mut data = Vec::with_capacity(FRAME * 4);
            for s in self.output[used..used + FRAME].iter().flatten() {
                let v = s.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                data.extend_from_slice(&v.to_le_bytes());
            }
            frames.push(SoundFrame { pts, data });
            self.pts = Some(pts + FRAME as u64);
            used += FRAME;
        }
        self.output.drain(..used);
        frames
    }

    fn convert(&mut self) {
        if self.filters.is_empty() {
            self.output.append(&mut self.input);
            return;
        }
        loop {
            let (first, phase) = ((self.at / self.den) as usize, self.at % self.den);
            let Some(window) = self.input.get(first..first + TAPS) else {
                self.input.drain(..first.min(self.input.len()));
                self.at = phase;
                return;
            };
            let mut out = [0.0f32; 2];
            for (s, k) in window.iter().zip(&self.filters[phase as usize]) {
                out[0] += s[0] * k;
                out[1] += s[1] * k;
            }
            self.output.push(out);
            self.at += self.num;
        }
    }
}

/// A low-pass filter for an output sample `frac` of the way between two
/// input samples (Blackman-windowed sinc, normalized).
fn filter(frac: f64, cutoff: f64) -> [f32; TAPS] {
    use std::f64::consts::PI;
    let half = TAPS as f64 / 2.0;
    let mut k = [0.0f64; TAPS];
    for (i, k) in k.iter_mut().enumerate() {
        let x = i as f64 - (half - 1.0) - frac;
        let sinc = if x.abs() < 1e-9 {
            cutoff
        } else {
            (PI * x * cutoff).sin() / (PI * x)
        };
        let w = 0.42 + 0.5 * (PI * x / half).cos() + 0.08 * (2.0 * PI * x / half).cos();
        *k = if x.abs() < half { sinc * w } else { 0.0 };
    }
    let sum: f64 = k.iter().sum();
    k.map(|v| (v / sum) as f32)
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
    use super::*;

    fn sine(rate: u32, seconds: f64) -> Vec<i16> {
        (0..(rate as f64 * seconds) as usize)
            .flat_map(|i| {
                let t = i as f64 / rate as f64;
                let v = ((t * 1000.0 * std::f64::consts::TAU).sin() * 20_000.0) as i16;
                [v, -v]
            })
            .collect()
    }

    fn samples(frames: &[SoundFrame]) -> Vec<[i16; 2]> {
        frames
            .iter()
            .flat_map(|f| f.data.chunks_exact(4))
            .map(|b| {
                [
                    i16::from_le_bytes([b[0], b[1]]),
                    i16::from_le_bytes([b[2], b[3]]),
                ]
            })
            .collect()
    }

    #[test]
    fn native_rate_passes_through() {
        let pcm = sine(RATE, 0.1);
        let mut c = Converter::new(SoundFormat {
            sample_rate: RATE,
            channels: 2,
        });
        let frames = c.push(&pcm, Duration::from_secs(1));
        assert_eq!(
            (frames.len(), frames[0].pts, frames[1].pts),
            (12, 44_100, 44_452)
        );
        assert_eq!(samples(&frames).concat(), pcm[..12 * FRAME * 2]);
    }

    /// The same tone comes out, on time, with the channels apart, whatever
    /// the size of the pieces it goes in with.
    #[test]
    fn converts_48_khz_cleanly() {
        let pcm = sine(48_000, 1.0);
        for piece in [480 * 2, 1023 * 2] {
            let mut c = Converter::new(SoundFormat::default());
            let (mut frames, mut done) = (Vec::new(), 0);
            for p in pcm.chunks(piece) {
                frames.extend(c.push(p, Duration::from_secs_f64(done as f64 / 48_000.0)));
                done += p.len() / 2;
            }
            assert!(frames
                .windows(2)
                .all(|w| w[1].pts == w[0].pts + FRAME as u64));
            let out = samples(&frames);
            assert!(out.len() > 43_500, "{}", out.len());
            for (i, s) in out.iter().enumerate().skip(100) {
                let want = (i as f64 / 44_100.0 * 1000.0 * std::f64::consts::TAU).sin() * 20_000.0;
                assert!(
                    (s[0] as f64 - want).abs() < 60.0,
                    "sample {i}: {} {want}",
                    s[0]
                );
                assert!((s[0] as i32 + s[1] as i32).abs() <= 2);
            }
        }
    }

    #[test]
    fn mono_plays_on_both_sides_and_gaps_restart() {
        let mut c = Converter::new(SoundFormat {
            sample_rate: RATE,
            channels: 1,
        });
        let f = c.push(&[7; 400], Duration::ZERO);
        assert_eq!(samples(&f)[0], [7, 7]);
        let f = c.push(&[7; 400], Duration::from_secs(2));
        assert_eq!(f[0].pts, 88_200);
    }
}
