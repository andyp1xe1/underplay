//! Sends H.264 video and sound to AirPlay receivers: Apple TVs, TVs with
//! AirPlay and Macs.
//!
//! It takes finished H.264 and plain sound, and knows nothing about where
//! they come from. Encoding and capturing are other packages' jobs.
//!
//! ```no_run
//! use std::time::Duration;
//! use cordless_send::{connect, discover, Code, Event, Options, Prompts, Request};
//!
//! struct Terminal;
//! impl Prompts for Terminal {
//!     fn awaiting_approval(&mut self) {
//!         println!("If the TV or Mac asks, choose Accept.");
//!     }
//!     fn enter_code(&mut self, code: Code) -> Option<String> {
//!         println!("Enter the {code:?}:");
//!         std::io::stdin().lines().next()?.ok()
//!     }
//! }
//!
//! # fn next_picture() -> (Vec<u8>, Duration) { unimplemented!() }
//! # fn main() -> cordless_send::Result<()> {
//! let tvs = discover(Duration::from_secs(3))?;
//! let session = connect(&tvs[0], Options::default(), &mut Terminal)?;
//! loop {
//!     let (h264, time) = next_picture();
//!     session.send_h264(&h264, time)?;
//!     match session.next_request(Duration::ZERO) {
//!         Some(Request::Keyframe) => { /* tell the encoder */ }
//!         Some(Request::Bitrate { kbps }) => { /* tell the encoder */ }
//!         _ => {}
//!     }
//!     if let Some(Event::Stopped(_)) = session.next_event(Duration::ZERO) {
//!         return Ok(());
//!     }
//! }
//! # }
//! ```

#[macro_use]
extern crate log;

mod connect;
mod error;
mod receiver;
mod session;
mod sound;
mod tvpipe;

pub use connect::{connect, Code, Options, Prompts};
pub use error::{Error, ErrorKind, Result};
pub use receiver::{discover, find, Receiver};
pub use session::{Event, Request, Sent, Session, StopReason, VideoFormat};
pub use sound::SoundFormat;
