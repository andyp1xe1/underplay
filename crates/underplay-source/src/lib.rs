//! Pictures and sound of virtual or existing screens and speakers.
//!
//! | | Linux | Windows |
//! |---|---|---|
//! | [`Speaker::Virtual`] | PipeWire | Driver of Synchronous Audio Router 0.14, installed separately |
//! | [`Speaker::Existing`] | PipeWire | WASAPI |
//! | [`Screen::Virtual`] | Desktop portal and PipeWire, e.g. in GNOME | Driver SudoVDA, installed separately |
//! | [`Screen::Existing`], [`Screen::Window`] | Desktop portal and PipeWire | Windows.Graphics.Capture |
//!
//! ```no_run
//! use underplay_source::{self as source, Screen, ScreenOptions, Speaker};
//!
//! let (_speaker, sound) = source::speaker(Speaker::Virtual("Living Room TV"))?;
//! std::thread::spawn(|| {
//!     for (samples, time) in sound {
//!         println!("{} samples, {:?} ago", samples.len(), time.elapsed());
//!     }
//! });
//!
//! # fn encoder_gpu() -> source::Gpu { unimplemented!() }
//! let options = ScreenOptions::new(encoder_gpu());
//! let tv = Screen::Virtual { width: 1920, height: 1080 };
//! let (_screen, pictures) = source::screen(tv, options)?;
//! for picture in pictures {
//!     println!("{}x{}, {:?} ago", picture.width, picture.height, picture.time.elapsed());
//! }
//! # Ok::<(), source::Error>(())
//! ```
//!
//! [`supported`] tells whether this computer can create virtual devices, and what else depends on the
//! system.
//!
//! The features `screen` and `speaker` are enabled by default.

#![cfg_attr(test, allow(clippy::disallowed_methods))]
#![cfg_attr(
    not(all(feature = "screen", feature = "speaker")),
    allow(rustdoc::broken_intra_doc_links)
)]

#[allow(unused_imports)]
#[macro_use]
extern crate log;

#[cfg(all(feature = "screen", any(target_os = "linux", windows)))]
mod latest;
#[cfg(target_os = "linux")]
#[path = "linux/mod.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "unsupported/mod.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows/mod.rs"]
mod platform;
#[cfg(all(test, not(windows), feature = "speaker"))]
#[path = "windows/ring.rs"]
mod ring;
#[cfg(feature = "screen")]
mod screen;
#[cfg(feature = "speaker")]
mod speaker;

#[cfg(feature = "screen")]
pub use screen::{screen, OpenScreen, Pictures, Screen, ScreenOptions};
#[cfg(feature = "speaker")]
pub use speaker::{speaker, OpenSpeaker, Sound, Speaker, SAMPLE_RATE};
#[cfg(feature = "screen")]
pub use tokio_util::sync::CancellationToken;
#[cfg(feature = "screen")]
pub use underplay_gpu::{Gpu, GpuPicture};

/// Capability of this computer. See [`supported`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Capability {
    /// [`Screen::Virtual`]
    VirtualScreen,
    /// [`Speaker::Virtual`]
    VirtualSpeaker,
    /// [`OpenScreen::set_pointer`] takes effect without reopening the screen.
    LivePointer,
}

/// Returns the capabilities that this computer supports.
///
/// On Windows, virtual devices need their drivers and [`Capability::LivePointer`] is always
/// supported. On Linux, the desktop portal tells whether it offers virtual screens, and the virtual
/// speaker needs PipeWire. Blocks until the portal has answered.
///
/// # Errors
///
/// If the desktop portal fails to answer.
pub fn supported() -> Result<Vec<Capability>> {
    platform::supported()
}

/// Error returned by this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A required virtual device driver is not installed.
    DriverMissing(String),
    /// The system cannot do this, e.g. the desktop has no screen sharing portal or PipeWire.
    Unavailable(String),
    /// Refused by the user, or cancelled by the application.
    Cancelled,
    /// The system reported an error.
    Failed(String),
}

/// Result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::DriverMissing(why) => write!(f, "driver missing: {why}"),
            Error::Unavailable(why) => write!(f, "not available: {why}"),
            Error::Cancelled => f.write_str("cancelled"),
            Error::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}
