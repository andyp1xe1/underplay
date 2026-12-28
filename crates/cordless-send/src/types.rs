use std::time::Duration;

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
    /// [`Session::stop`](crate::Session::stop) was called.
    Requested,
    /// The receiver closed the session.
    EndedByReceiver,
    /// Reconnecting failed. Contains the last error.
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
