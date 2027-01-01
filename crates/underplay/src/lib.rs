//! Shows a screen, a window or an application's own pictures on an AirPlay receiver.
//!
//! ```no_run
//! use std::sync::Arc;
//! use std::time::Duration;
//! use underplay::{find, show, CancellationToken, Directory, Options, Source, Step};
//!
//! let receiver = find("Living Room", Duration::from_secs(10), &CancellationToken::new())?;
//! let storage = Arc::new(Directory::for_app("my-app").ok_or("no configuration directory")?);
//! let options = Options { storage, ..Options::default() }; // keeps the pairing
//! let (tv, steps) = show(&receiver, Source::Virtual, options)?;
//! for step in steps {
//!     match step {
//!         Step::AwaitingApproval => println!("If the receiver asks, accept the connection."),
//!         Step::Code(code, answer) => {
//!             println!("Enter the {code:?}:");
//!             if let Some(Ok(line)) = std::io::stdin().lines().next() {
//!                 answer.send(line);
//!             }
//!         }
//!         Step::Showing(kind) => println!("Showing {kind:?}"), // `tv.change(..)` replaces it
//!         Step::Ended(end) => println!("{end:?}"),
//!         _ => {}
//!     }
//! }
//! # drop(tv);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Something is shown as long as the show lasts: there is no connection without a source, and a
//! source ends only when it is replaced. The receiver is a speaker of this computer in the meantime,
//! unless [`Options::speaker`] is changed. [`supported`] tells whether this computer can
//! create a virtual screen and speaker.
//!
//! The feature `fake` adds simulated receivers to try an application with.
//!
//! The parts can be used without this crate: `underplay-send`, `underplay-encode` and
//! `underplay-source`.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[macro_use]
extern crate log;

mod app;
mod plan;
mod show;

use underplay_source::Screen;

pub use app::{from_app, App, AppSound, AppVideo};
pub use show::{show, Options, Steps, Tv};
pub use underplay_encode::{Fit, Format, Frame, Gpu, GpuPicture, Part};
#[cfg(feature = "fake")]
pub use underplay_send::fake;
pub use underplay_send::{
    discover, find, forget, paired, watch, Answer, CancellationToken, Code, Directory, ErrorKind,
    Memory, Receiver, Receivers, Storage,
};
pub use underplay_source::{supported, Capability, Error as SourceError};

/// Where the pictures come from.
#[non_exhaustive]
pub enum Source {
    /// Extra screen of this computer, as large as the receiver's.
    Virtual,
    /// Screen chosen by the user. Everything on it is visible, including notifications.
    Existing,
    /// Window chosen by the user.
    Window,
    /// Pictures of the application. See [`from_app`].
    App(App),
}

impl Source {
    /// Returns the kind of this source.
    pub fn kind(&self) -> Kind {
        match self {
            Source::Virtual => Kind::Virtual,
            Source::Existing => Kind::Existing,
            Source::Window => Kind::Window,
            Source::App(_) => Kind::App,
        }
    }
}

/// Kind of a [`Source`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// [`Source::Virtual`]
    Virtual,
    /// [`Source::Existing`]
    Existing,
    /// [`Source::Window`]
    Window,
    /// [`Source::App`]
    App,
}

impl Kind {
    fn asks_the_user(self) -> bool {
        matches!(self, Kind::Existing | Kind::Window)
    }

    fn screen(self, (width, height): (u32, u32)) -> Option<Screen> {
        match self {
            Kind::Virtual => Some(Screen::Virtual { width, height }),
            Kind::Existing => Some(Screen::Existing),
            Kind::Window => Some(Screen::Window),
            Kind::App => None,
        }
    }
}

/// Source of the sound of a show. See [`Options::speaker`] and [`Tv::set_speaker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Speaker {
    /// Extra speaker with the name of the receiver. What is played on it is heard only there.
    #[default]
    Virtual,
    /// What this computer plays. It is heard here, and later on the receiver.
    Existing,
}

/// Step of a show. See [`show()`].
#[non_exhaustive]
pub enum Step {
    /// The receiver has not answered for 1.5 s. Usually it is waiting for the user to accept.
    AwaitingApproval,
    /// The receiver requires a code. It waits until [`Answer::send`] is used.
    Code(Code, Answer),
    /// The code was wrong. [`Step::Code`] follows when the receiver takes another one.
    WrongCode,
    /// The source is being opened. The desktop may ask the user to choose or to permit it.
    Opening(Kind),
    /// The source is shown. Also after a refused [`Tv::change`], with the source that is still shown.
    Showing(Kind),
    /// The active speaker changed, or `None` if no speaker could be opened. Also after a failed
    /// [`Tv::set_speaker`], with the speaker that stayed open.
    Speaker(Option<Speaker>),
    /// The connection was lost and is being restored. [`Step::Showing`] follows.
    Interrupted,
    /// Something did not work, but the show continues.
    Problem(Error),
    /// Last step.
    Ended(End),
}

/// Why a show ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum End {
    /// [`Tv`] was dropped, or [`Options::cancel`] was used.
    Stopped,
    /// Ended on the receiver.
    ByReceiver,
    /// The user stopped sharing in the desktop, or closed the window.
    ByDesktop,
    /// The user did not choose or permit the first source.
    Refused,
    /// Did not work.
    Failed(Error),
}

/// Error of this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The receiver or the connection to it.
    Send(underplay_send::Error),
    /// The connection was lost and could not be restored. Contains the last error.
    Lost(String),
    /// The video encoder.
    Encode(underplay_encode::Error),
    /// The screen or the window.
    Screen(underplay_source::Error),
    /// The speaker.
    Speaker(underplay_source::Error),
    /// The application's pictures or sound are not shown.
    NotShown,
}

/// Result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Send(e) => e.fmt(f),
            Error::Lost(why) => write!(f, "the connection was lost: {why}"),
            Error::Encode(e) => e.fmt(f),
            Error::Screen(e) | Error::Speaker(e) => e.fmt(f),
            Error::NotShown => f.write_str("not shown"),
        }
    }
}

impl std::error::Error for Error {}

impl From<underplay_send::Error> for Error {
    fn from(e: underplay_send::Error) -> Error {
        Error::Send(e)
    }
}

impl From<underplay_encode::Error> for Error {
    fn from(e: underplay_encode::Error) -> Error {
        Error::Encode(e)
    }
}
