use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::Sender;

use crate::airplay::video::AccessUnit;
use crate::engine::front::{lock, Front};
use crate::engine::media::Item;
use crate::error::{Error, ErrorKind, Result};
use crate::sound::SoundFormat;

/// Video limits of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat {
    /// Maximum width.
    pub width: u32,
    /// Maximum height.
    pub height: u32,
    /// Maximum frame rate.
    pub max_fps: u32,
    /// Initial bitrate. Changed by [`Request::Bitrate`].
    pub bitrate_kbps: u32,
    /// Maximum keyframe interval.
    pub keyframe_every: Duration,
}

/// Session state change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The first frame was sent. Emitted again after a reconnect.
    Live,
    /// Connection lost. Reconnects for up to 60 s; keep sending.
    Reconnecting,
    /// The session ended. No more events follow.
    Stopped(StopReason),
}

/// Request to the video encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Request {
    /// Encode the next frame as an IDR frame. Other frames are dropped until then.
    Keyframe,
    /// Change the target bitrate.
    Bitrate {
        /// Bitrate in kbit/s.
        kbps: u32,
    },
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopReason {
    /// [`Session::stop`] was called.
    Requested,
    /// The receiver closed the session.
    EndedByReceiver,
    /// Reconnecting failed. Contains the last error.
    Lost(String),
}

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
    sound: Option<SoundFormat>,
}

impl Session {
    pub(crate) fn new(
        front: Arc<Front>,
        queue: Sender<Item>,
        engine: JoinHandle<()>,
        format: VideoFormat,
        sound: Option<SoundFormat>,
    ) -> Session {
        Session {
            front,
            queue,
            engine: Mutex::new(Some(engine)),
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

    /// Queues interleaved 16-bit PCM in the format of
    /// [`Options::sound`](crate::Options::sound). Never blocks.
    ///
    /// `time` is the capture time of the first sample. Audio sent before the first
    /// video frame is dropped.
    pub fn send_sound(&self, samples: &[i16], time: Duration) -> Result<()> {
        self.check_open()?;
        let Some(format) = self.sound else {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "sound is disabled for this session",
            ));
        };
        if samples.len() % format.channels as usize != 0 {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "sample count is not a multiple of the channel count",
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
