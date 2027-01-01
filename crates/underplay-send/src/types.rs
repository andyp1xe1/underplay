use std::time::Duration;

/// Video limits of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat {
    /// Width of the receiver's screen, or less if that is larger than 1920x1080.
    pub width: u32,
    /// Height that belongs to `width`.
    pub height: u32,
    /// Maximum frame rate, up to 60.
    pub max_fps: u32,
    /// Initial bitrate. Changed by [`Event::Bitrate`].
    pub bitrate_kbps: u32,
    /// Maximum keyframe interval.
    pub keyframe_every: Duration,
}

/// Session state change or request to the video encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The first frame was sent. Emitted again after a reconnect.
    Live,
    /// Connection lost, reconnecting. Keep sending.
    Reconnecting,
    /// Encode the next frame as an IDR frame. Other frames are dropped until then.
    Keyframe,
    /// Change the target bitrate.
    Bitrate {
        /// Bitrate in kbit/s.
        kbps: u32,
    },
    /// The session ended. No more events follow.
    Stopped(StopReason),
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopReason {
    /// Ended by the application.
    Requested,
    /// The receiver closed the session.
    EndedByReceiver,
    /// Connection lost. Contains the last error.
    Lost(String),
}

/// Credential requested by a receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// PIN currently shown on the receiver.
    Pin,
    /// Configured AirPlay password.
    Password,
}
