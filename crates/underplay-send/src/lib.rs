//! AirPlay sender for H.264 video and PCM audio.
//!
//! Works with Apple TV, AirPlay TVs and Macs, on Linux and Windows. Takes H.264 and
//! 44.1 kHz stereo PCM and does no conversion: `underplay-encode` encodes video, and
//! `underplay-sound` converts other sound formats.
//!
//! ```no_run
//! use std::time::{Duration, Instant};
//! use underplay_send::{connect, find, CancellationToken, Event, Options, Session, Step, Video};
//!
//! # fn main() -> underplay_send::Result<()> {
//! let cancel = CancellationToken::new(); // `cancel.cancel()` works from any thread
//! let receiver = find("Living Room", Duration::from_secs(10), &cancel)?;
//! let options = Options { cancel, ..Options::default() };
//! for step in connect(&receiver, options)? {
//!     match step {
//!         Step::AwaitingApproval => println!("If the receiver asks, accept the connection."),
//!         Step::Code(code, answer) => {
//!             println!("Enter the {code:?}:");
//!             if let Some(Ok(line)) = std::io::stdin().lines().next() {
//!                 answer.send(line);
//!             }
//!         }
//!         Step::Connected(session, video, _sound) => stream(session, video)?,
//!         Step::Failed(error) => return Err(error),
//!         _ => {}
//!     }
//! }
//! # Ok(())
//! # }
//! # fn next_frame() -> (Vec<u8>, Instant) { unimplemented!() }
//!
//! fn stream(session: Session, mut video: Video) -> underplay_send::Result<()> {
//!     loop {
//!         let (h264, time) = next_frame();
//!         let _ = video.send(&h264, time)?;
//!         match session.next_event(Duration::ZERO) {
//!             Some(Event::Keyframe) => { /* force an IDR frame */ }
//!             Some(Event::Bitrate { kbps }) => { /* reconfigure the encoder */ }
//!             Some(Event::Stopped(_)) => return Ok(()),
//!             _ => {}
//!         }
//!     }
//! }
//! ```
//!
//! The feature `fake` adds simulated receivers.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[macro_use]
extern crate log;

mod airplay;
mod connect;
mod engine;
mod error;
/// Simulated receivers on this computer, to try an application without a real one.
///
/// They use the real protocol over the local network interface.
#[cfg(any(test, feature = "fake"))]
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::disallowed_methods, clippy::unwrap_used)]
pub mod fake;
mod receiver;
mod session;
mod system;
#[cfg(test)]
mod testing;
mod types;
mod wire;

pub use connect::{connect, forget, paired, Answer, Connecting, Options, Step};
pub use error::{Error, ErrorKind, Result};
pub use receiver::{discover, find, watch, Receiver, Receivers};
pub use session::{Sent, Session, Sound, Video};
pub use tokio_util::sync::CancellationToken;
pub use types::{Code, Event, StopReason, VideoFormat};
pub use underplay_storage::{Directory, Memory, Storage};
