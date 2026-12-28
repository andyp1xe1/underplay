//! Encodes pictures to H.264 on the graphics chip and sends them through a
//! [`cordless_send::Session`].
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
//!
//! There is no encoding on the processor: without a working hardware
//! encoder, [`start`] fails with [`Error::NoEncoder`].

#[macro_use]
extern crate log;

mod encoder;
mod frame;
#[cfg(target_os = "linux")]
#[path = "gstreamer.rs"]
mod platform;
#[cfg(not(target_os = "linux"))]
#[path = "unsupported.rs"]
mod platform;

pub use encoder::{start, Encoder, Options};
pub use frame::{Format, Frame};

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// No hardware encoder works here. Says what was tried.
    NoEncoder(String),
    /// The encoder stopped working and could not be started again.
    Failed(String),
    /// The app passed something unusable.
    InvalidInput(String),
}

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
