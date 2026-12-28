//! AirPlay sender for H.264 video and PCM audio.
//!
//! Works with Apple TV, AirPlay TVs and Macs, on Linux and Windows. Takes encoded
//! H.264; see `cordless-encode` for encoding.
//!
//! ```no_run
//! use std::time::Duration;
//! use cordless_send::{connect, find, Code, Event, Options, Prompts, Request};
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
//! # fn next_frame() -> (Vec<u8>, Duration) { unimplemented!() }
//! # fn main() -> cordless_send::Result<()> {
//! let receiver = find("Living Room", Duration::from_secs(10))?;
//! let session = connect(&receiver, Options::default(), &mut Terminal)?;
//! loop {
//!     let (h264, time) = next_frame();
//!     session.send_h264(&h264, time)?;
//!     match session.next_request(Duration::ZERO) {
//!         Some(Request::Keyframe) => { /* force an IDR frame */ }
//!         Some(Request::Bitrate { kbps }) => { /* reconfigure the encoder */ }
//!         _ => {}
//!     }
//!     if let Some(Event::Stopped(_)) = session.next_event(Duration::ZERO) {
//!         return Ok(());
//!     }
//! }
//! # }
//! ```

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[macro_use]
extern crate log;

mod airplay;
#[allow(clippy::disallowed_methods)]
mod connect;
mod error;
mod receiver;
#[allow(clippy::disallowed_methods)]
mod session;
mod sound;
mod system;
#[allow(
    clippy::all,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    missing_docs,
    unreachable_pub,
    unsafe_code
)]
mod tvpipe;
mod wire;

pub use connect::{connect, Code, Options, Prompts};
pub use error::{Error, ErrorKind, Result};
pub use receiver::{discover, find, Receiver};
pub use session::{Event, Request, Sent, Session, StopReason, VideoFormat};
pub use sound::SoundFormat;
