//! AirPlay sender for H.264 video and PCM audio.
//!
//! Works with Apple TV, AirPlay TVs and Macs, on Linux and Windows. Takes H.264 and
//! 44.1 kHz stereo PCM and does no conversion: `cordless-encode` encodes video, and
//! `cordless-sound` converts other sound formats.
//!
//! ```no_run
//! use std::time::{Duration, Instant};
//! use cordless_send::{connect, find, Code, Event, CancellationToken, Options, Prompts};
//!
//! struct Terminal;
//!
//! impl Prompts for Terminal {
//!     fn awaiting_approval(&mut self) {
//!         println!("If the receiver asks, accept the connection.");
//!     }
//!
//!     fn enter_code(&mut self, code: Code) -> Option<String> {
//!         println!("Enter the {code:?}:");
//!         std::io::stdin().lines().next()?.ok()
//!     }
//! }
//!
//! # fn next_frame() -> (Vec<u8>, Instant) { unimplemented!() }
//! # fn main() -> cordless_send::Result<()> {
//! let cancel = CancellationToken::new(); // `cancel.cancel()` works from any thread
//! let receiver = find("Living Room", Duration::from_secs(10), &cancel)?;
//! let options = Options { cancel, ..Options::default() };
//! let (session, mut video, _sound) = connect(&receiver, options, &mut Terminal)?;
//! loop {
//!     let (h264, time) = next_frame();
//!     let _ = video.send(&h264, time)?;
//!     match session.next_event(Duration::ZERO) {
//!         Some(Event::Keyframe) => { /* force an IDR frame */ }
//!         Some(Event::Bitrate { kbps }) => { /* reconfigure the encoder */ }
//!         Some(Event::Stopped(_)) => return Ok(()),
//!         _ => {}
//!     }
//! }
//! # }
//! ```

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[macro_use]
extern crate log;

mod airplay;
mod connect;
mod engine;
mod error;
mod receiver;
mod session;
mod system;
#[cfg(test)]
mod testing;
mod types;
mod wire;

pub use connect::{connect, Options, Prompts};
pub use error::{Error, ErrorKind, Result};
pub use receiver::{discover, find, watch, Receiver, Receivers};
pub use session::{Sent, Session, Sound, Video};
pub use tokio_util::sync::CancellationToken;
pub use types::{Code, Event, StopReason, VideoFormat};
