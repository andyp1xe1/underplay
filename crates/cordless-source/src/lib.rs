//! Sound from virtual speakers.
//!
//! | Platform | Backend |
//! |---|---|
//! | Linux | PipeWire |
//! | Windows | Driver of Synchronous Audio Router 0.14, installed separately |
//!
//! ```no_run
//! let (speaker, sound) = cordless_source::create::speaker("Living Room TV")?;
//! for (samples, time) in sound {
//!     println!("{} samples, {:?} ago", samples.len(), time.elapsed());
//! }
//! # Ok::<(), cordless_source::Error>(())
//! ```

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[macro_use]
extern crate log;

/// Outputs that exist only for this process. They receive only what is sent to them.
pub mod create;
#[cfg(any(windows, test))]
mod ring;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
#[allow(unsafe_code)]
mod platform;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "unsupported.rs"]
mod platform;

/// Sample rate of all sound.
pub const SAMPLE_RATE: u32 = 44_100;

/// Error returned by this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The system cannot do this, e.g. because a driver is not installed.
    Unavailable(String),
    /// The system reported an error.
    Failed(String),
}

/// Result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unavailable(why) => write!(f, "not available: {why}"),
            Error::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}
