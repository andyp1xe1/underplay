use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;

use crate::airplay::video::AccessUnit;
use crate::engine::front::Front;
use crate::engine::media::{Inbox, Pcm, Picture};
use crate::error::{Error, ErrorKind, Result};
use crate::types::{Event, VideoFormat};

const QUEUE: usize = 64;
const ASK_AGAIN: Duration = Duration::from_secs(1);

pub(crate) struct Parts {
    events: mpsc::Receiver<Event>,
    asks: mpsc::Sender<Event>,
    keyframe_needed: Arc<AtomicBool>,
    cancel: CancellationToken,
    video: tokio::sync::mpsc::Sender<Picture>,
    sound: tokio::sync::mpsc::Sender<Pcm>,
}

pub(crate) fn channel(cancel: &CancellationToken) -> (Parts, Front, Inbox) {
    let (asks, events) = mpsc::channel();
    let (video, pictures) = tokio::sync::mpsc::channel(QUEUE);
    let (sound, pcm) = tokio::sync::mpsc::channel(QUEUE);
    let inbox = Inbox {
        video: pictures,
        sound: pcm,
    };
    let front = Front {
        events: asks.clone(),
        keyframe_needed: Arc::new(AtomicBool::new(true)),
        cancel: cancel.child_token(),
    };
    let parts = Parts {
        events,
        asks,
        keyframe_needed: front.keyframe_needed.clone(),
        cancel: front.cancel.clone(),
        video,
        sound,
    };
    (parts, front, inbox)
}

impl Parts {
    pub(crate) fn open(
        self,
        format: VideoFormat,
        sound: bool,
        engine: Option<JoinHandle<()>>,
    ) -> (Session, Video, Sound) {
        let session = Session {
            events: self.events,
            cancel: self.cancel,
            engine,
        };
        let sound = Sound {
            queue: self.sound,
            enabled: sound,
        };
        let video = Video {
            queue: self.video,
            asks: self.asks,
            keyframe_needed: self.keyframe_needed,
            format,
            last: None,
            asked: None,
        };
        (session, video, sound)
    }
}

/// Connection to a receiver. Dropping it ends the connection.
pub struct Session {
    events: mpsc::Receiver<Event>,
    pub(crate) cancel: CancellationToken,
    engine: Option<JoinHandle<()>>,
}

impl Session {
    /// Returns the next event, waiting up to `wait`.
    ///
    /// Events must be read during the whole session: some are requests to the encoder.
    pub fn next_event(&self, wait: Duration) -> Option<Event> {
        self.events.recv_timeout(wait).ok()
    }

    /// Ends the session and waits for the teardown.
    pub fn stop(self) {}
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(engine) = self.engine.take() {
            let _ = engine.join();
        }
    }
}

/// Result of [`Video::send`] and [`Sound::send`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Sent {
    /// Queued for sending.
    Queued,
    /// Dropped: the queue is full, or video needs a keyframe.
    Dropped,
}

/// Video input of a [`Session`].
pub struct Video {
    queue: tokio::sync::mpsc::Sender<Picture>,
    asks: mpsc::Sender<Event>,
    keyframe_needed: Arc<AtomicBool>,
    format: VideoFormat,
    last: Option<Instant>,
    asked: Option<Instant>,
}

impl Video {
    /// Returns the receiver's limits.
    pub fn format(&self) -> VideoFormat {
        self.format
    }

    /// Queues one H.264 access unit. Never blocks.
    ///
    /// - Annex B, with SPS and PPS in every keyframe.
    /// - No B-frames.
    /// - `time` is the capture time. It must increase, and be at most 1 s in the future.
    ///
    /// Receivers need at least 5 frames per second. Repeat the last frame if the
    /// picture is static.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] or [`ErrorKind::Ended`].
    pub fn send(&mut self, h264: &[u8], time: Instant) -> Result<Sent> {
        if self.queue.is_closed() {
            return Err(ended());
        }
        let unit = AccessUnit::parse(h264).map_err(|e| invalid(e.0))?;
        if self.last.is_some_and(|last| time <= last) {
            return Err(invalid(
                "frame times must increase; B-frames are not supported",
            ));
        }
        self.last = Some(time);
        let keyframe = unit.keyframe && unit.parameters.is_some();
        if keyframe {
            self.keyframe_needed.store(false, Ordering::Release);
        }
        if keyframe || !self.keyframe_needed.load(Ordering::Acquire) {
            match self.queue.try_send((unit, time)) {
                Ok(()) => {
                    self.asked = None;
                    return Ok(Sent::Queued);
                }
                Err(TrySendError::Closed(_)) => return Err(ended()),
                Err(TrySendError::Full(_)) => self.keyframe_needed.store(true, Ordering::Release),
            }
        }
        if self.asked.is_none_or(|asked| time >= asked + ASK_AGAIN) {
            self.asked = Some(time);
            let _ = self.asks.send(Event::Keyframe);
        }
        Ok(Sent::Dropped)
    }
}

/// Sound input of a [`Session`].
pub struct Sound {
    queue: tokio::sync::mpsc::Sender<Pcm>,
    enabled: bool,
}

impl Sound {
    /// Queues 44.1 kHz sound. Each sample is a left and a right value. Never blocks.
    ///
    /// `time` is the capture time of the first sample, at most 1 s in the future. Audio sent
    /// before the first video frame is dropped. `underplay-sound` converts other formats.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] or [`ErrorKind::Ended`].
    pub fn send(&mut self, samples: &[[i16; 2]], time: Instant) -> Result<Sent> {
        if self.queue.is_closed() {
            return Err(ended());
        }
        if !self.enabled {
            return Err(invalid("sound is disabled for this session"));
        }
        match self.queue.try_send((samples.to_vec(), time)) {
            Ok(()) => Ok(Sent::Queued),
            Err(TrySendError::Full(_)) => Ok(Sent::Dropped),
            Err(TrySendError::Closed(_)) => Err(ended()),
        }
    }
}

fn invalid(why: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, why)
}

fn ended() -> Error {
    Error::new(ErrorKind::Ended, "session ended")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::h264::{frame, keyframe};
    use std::sync::LazyLock;

    const FORMAT: VideoFormat = VideoFormat {
        width: 1920,
        height: 1080,
        max_fps: 60,
        bitrate_kbps: 6000,
        keyframe_every: Duration::from_millis(500),
    };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn send(video: &mut Video, h264: &[u8], time: u64) -> std::result::Result<Sent, ErrorKind> {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        video.send(h264, *START + ms(time)).map_err(|e| e.kind())
    }

    #[test]
    fn asks_for_a_keyframe_once_per_second() {
        let (parts, _front, _inbox) = channel(&CancellationToken::new());
        let (session, mut video, _sound) = parts.open(FORMAT, true, None);
        let asked = [1, 500, 1000, 1001, 1500].map(|t| {
            assert_eq!(send(&mut video, &frame(1), t), Ok(Sent::Dropped));
            session.next_event(Duration::ZERO).is_some()
        });
        assert_eq!(asked, [true, false, false, true, false]);
        assert_eq!(send(&mut video, &keyframe(), 1600), Ok(Sent::Queued));
        assert_eq!(send(&mut video, &frame(1), 1700), Ok(Sent::Queued));
        assert_eq!(session.next_event(Duration::ZERO), None);
    }

    #[test]
    fn a_full_queue_requires_a_keyframe() {
        let (parts, _front, mut inbox) = channel(&CancellationToken::new());
        let (session, mut video, _sound) = parts.open(FORMAT, true, None);
        for t in 0..QUEUE as u64 {
            assert_eq!(send(&mut video, &keyframe(), t), Ok(Sent::Queued));
        }
        assert_eq!(send(&mut video, &keyframe(), 100), Ok(Sent::Dropped));
        assert_eq!(session.next_event(Duration::ZERO), Some(Event::Keyframe));
        inbox.video.try_recv().unwrap();
        assert_eq!(send(&mut video, &frame(1), 101), Ok(Sent::Dropped));
        assert_eq!(send(&mut video, &keyframe(), 102), Ok(Sent::Queued));
    }

    #[test]
    fn a_full_queue_affects_only_its_own_kind() {
        let (parts, _front, _inbox) = channel(&CancellationToken::new());
        let (_session, mut video, mut sound) = parts.open(FORMAT, true, None);
        let mut pcm = || sound.send(&[[0; 2]], Instant::now()).unwrap();
        for t in 0..QUEUE as u64 {
            assert_eq!(send(&mut video, &keyframe(), t), Ok(Sent::Queued));
        }
        assert_eq!(send(&mut video, &keyframe(), 100), Ok(Sent::Dropped));
        for _ in 0..QUEUE {
            assert_eq!(pcm(), Sent::Queued);
        }
        assert_eq!(pcm(), Sent::Dropped);
    }

    #[test]
    fn the_engine_asks_once_until_a_keyframe_is_sent() {
        let (parts, front, _inbox) = channel(&CancellationToken::new());
        let (session, mut video, _sound) = parts.open(FORMAT, true, None);
        assert_eq!(send(&mut video, &keyframe(), 1), Ok(Sent::Queued));
        front.require_keyframe();
        front.require_keyframe();
        assert_eq!(session.next_event(Duration::ZERO), Some(Event::Keyframe));
        assert_eq!(session.next_event(Duration::ZERO), None);
        front.restart();
        assert_eq!(session.next_event(Duration::ZERO), Some(Event::Keyframe));
        assert_eq!(send(&mut video, &frame(1), 2), Ok(Sent::Dropped));
    }

    #[test]
    fn inputs_end_with_the_connection() {
        let (parts, _front, inbox) = channel(&CancellationToken::new());
        let (_session, mut video, mut sound) = parts.open(FORMAT, true, None);
        drop(inbox);
        assert_eq!(send(&mut video, &keyframe(), 1), Err(ErrorKind::Ended));
        let error = sound.send(&[[0; 2]], Instant::now()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Ended);
    }
}
