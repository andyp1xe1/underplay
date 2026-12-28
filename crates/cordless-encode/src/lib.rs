//! Hardware H.264 encoding for [`cordless_send`].
//!
//! | Platform | Backend |
//! |---|---|
//! | Linux | GStreamer: VA-API (AMD, Intel), NVENC (NVIDIA) |
//!
//! Other platforms return [`Error::NoEncoder`]. There is no software fallback.
//!
//! ```no_run
//! # use std::{sync::Arc, time::{Duration, Instant}};
//! # use cordless_encode::{Format, Frame, Options};
//! # fn run(session: Arc<cordless_send::Session>) -> cordless_encode::Result<()> {
//! let encoder = cordless_encode::start(&session, Options::default())?;
//! let start = Instant::now();
//! # let pixels = vec![0u8; 1280 * 720 * 4];
//! encoder.push(&Frame::new(&pixels, 1280, 720, Format::Bgra), start.elapsed())?;
//! # Ok(()) }
//! ```

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[macro_use]
extern crate log;

mod encoder;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod frame;
#[cfg(target_os = "linux")]
#[path = "gstreamer.rs"]
mod platform;
#[cfg(not(target_os = "linux"))]
#[path = "unsupported.rs"]
mod platform;
mod schedule;

pub use encoder::{start, Encoder, Options};
pub use frame::{Format, Frame};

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
}

/// Result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoEncoder(tried) => write!(f, "no working hardware video encoder ({tried})"),
            Error::Failed(why) => write!(f, "the video encoder failed: {why}"),
            Error::InvalidInput(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}
