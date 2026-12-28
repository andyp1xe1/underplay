use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::Sender;

use crate::airplay::video::AccessUnit;
use crate::engine::front::{lock, Front};
use crate::engine::media::Item;
use crate::error::{Error, ErrorKind, Result};
use crate::types::{Event, Request, VideoFormat};

/// Result of [`Session::send_h264`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Sent {
    /// Queued for sending.
    Queued,
    /// Dropped: a keyframe is required or the queue is full.
    Dropped,
}

/// Connection to a receiver. Dropping it ends the session.
///
/// All methods take `&self` and can be called from any thread.
pub struct Session {
    front: Arc<Front>,
    queue: Sender<Item>,
    engine: Mutex<Option<JoinHandle<()>>>,
    format: VideoFormat,
    sound: bool,
}

impl Session {
    pub(crate) fn new(
        front: Arc<Front>,
        queue: Sender<Item>,
        engine: Option<JoinHandle<()>>,
        format: VideoFormat,
        sound: bool,
    ) -> Session {
        Session {
            front,
            queue,
            engine: Mutex::new(engine),
            format,
            sound,
        }
    }

    /// Returns the receiver's video limits.
    pub fn video_format(&self) -> VideoFormat {
        self.format
    }

    /// Queues one H.264 access unit. Never blocks.
    ///
    /// - Annex B, with SPS and PPS in every keyframe.
    /// - No B-frames.
    /// - `time` is the capture time, strictly increasing, on the same clock as
    ///   [`Session::send_sound`].
    ///
    /// Receivers need at least 5 frames per second. Repeat the last frame if the
    /// picture is static.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] or [`ErrorKind::Ended`].
    pub fn send_h264(&self, picture: &[u8], time: Duration) -> Result<Sent> {
        self.check_open()?;
        let unit =
            AccessUnit::parse(picture).map_err(|e| Error::new(ErrorKind::InvalidInput, e.0))?;
        let keyframe = unit.keyframe && unit.parameters.is_some();
        let mut gate = lock(&self.front.gate);
        if !gate.advance(time) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "frame times must increase; B-frames are not supported",
            ));
        }
        if gate.accepts(keyframe) {
            match self.queue.try_send(Item::Video(unit, time)) {
                Ok(()) => {
                    if keyframe {
                        gate.keyframe_queued();
                    }
                    return Ok(Sent::Queued);
                }
                Err(TrySendError::Closed(_)) => return Err(ended()),
                Err(TrySendError::Full(_)) => {}
            }
        }
        drop(gate);
        self.front.require_keyframe();
        Ok(Sent::Dropped)
    }

    /// Queues 44.1 kHz stereo sound as interleaved 16-bit samples. Never blocks.
    ///
    /// `time` is the capture time of the first sample. Audio sent before the first
    /// video frame is dropped. `cordless-sound` converts other formats.
    pub fn send_sound(&self, samples: &[i16], time: Duration) -> Result<()> {
        self.check_open()?;
        if !self.sound {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "sound is disabled for this session",
            ));
        }
        if samples.len() % 2 != 0 {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "stereo sound needs an even number of samples",
            ));
        }
        let _ = self.queue.try_send(Item::Sound(samples.to_vec(), time));
        Ok(())
    }

    /// Returns the next event, waiting up to `wait`.
    pub fn next_event(&self, wait: Duration) -> Option<Event> {
        self.front.events.take(wait)
    }

    /// Returns the next encoder request, waiting up to `wait`.
    ///
    /// Returns nothing while a handler is set with [`Session::on_request`].
    pub fn next_request(&self, wait: Duration) -> Option<Request> {
        self.front.requests.take(wait)
    }

    /// Sets a function that receives encoder requests as they are made, or removes it.
    ///
    /// It is called on any thread and must not block or call this session.
    /// `cordless-encode` sets one.
    pub fn on_request(&self, handler: Option<Box<dyn Fn(Request) + Send>>) {
        self.front.requests.set_handler(handler);
    }

    /// Ends the session and waits for the teardown.
    pub fn stop(&self) {
        self.front.stop.notify_one();
        if let Some(engine) = lock(&self.engine).take() {
            let _ = engine.join();
        }
    }

    fn check_open(&self) -> Result<()> {
        if self.front.has_ended() {
            return Err(ended());
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn ended() -> Error {
    Error::new(ErrorKind::Ended, "session ended")
}
