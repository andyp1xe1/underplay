//! Hardware H.264 encoding.
//!
//! | Platform | Backend |
//! |---|---|
//! | Linux | GStreamer: VA-API (AMD, Intel), NVENC (NVIDIA) |
//! | Windows | Media Foundation: AMD, Intel, NVIDIA |
//!
//! Other platforms return [`Error::NoEncoder`]. There is no software fallback.
//!
//! ```no_run
//! # use std::time::Instant;
//! use underplay_encode::{start, Format, Frame, Options};
//!
//! let (mut encoder, _control, encoded) = start(Options::default())?;
//! std::thread::spawn(|| {
//!     for (h264, time) in encoded {
//!         println!("{} bytes captured {:?} ago", h264.len(), time.elapsed());
//!     }
//! });
//! # let pixels = vec![0u8; 1280 * 720 * 4];
//! encoder.push(&Frame::new(&pixels, 1280, 720, Format::Bgra), Instant::now())?;
//! # Ok::<(), underplay_encode::Error>(())
//! ```

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[macro_use]
extern crate log;

mod encoder;
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
mod frame;
#[cfg(target_os = "linux")]
#[path = "gstreamer.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows/mod.rs"]
#[allow(unsafe_code)]
mod platform;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "unsupported.rs"]
mod platform;
#[cfg(any(windows, test))]
mod progress;
mod schedule;

pub use encoder::{start, Control, Encoded, Encoder, Options};
pub use frame::{Fit, Format, Frame};
pub use underplay_gpu::{Gpu, GpuPicture, Part};

/// Error returned by this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// No working hardware encoder. Lists what was tried.
    NoEncoder(String),
    /// The encoder failed and could not be restarted.
    Failed(String),
    /// Invalid argument.
    InvalidInput(String),
    /// The encoder does not read graphics memory.
    NoGpuInput,
}

/// Result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoEncoder(tried) => write!(f, "no working hardware video encoder ({tried})"),
            Error::Failed(why) => write!(f, "the video encoder failed: {why}"),
            Error::InvalidInput(why) => f.write_str(why),
            Error::NoGpuInput => f.write_str("the encoder does not read graphics memory"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
fn hardware() -> std::sync::MutexGuard<'static, ()> {
    static IN_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    IN_USE.lock().unwrap_or_else(|e| e.into_inner())
}
