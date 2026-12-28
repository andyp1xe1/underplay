use crate::airplay::pairing;
use crate::system::crypto;
use crate::tvpipe::error as inner;
use crate::wire::Malformed;

/// Error category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// No receiver matched.
    NotFound,
    /// Connection failed or timed out.
    Unreachable,
    /// The session was declined, or not accepted in time.
    NotAccepted,
    /// PIN or password rejected.
    WrongCode,
    /// [`Prompts::enter_code`](crate::Prompts::enter_code) returned `None`.
    Cancelled,
    /// Blocked by the receiver's access settings.
    NotAllowed,
    /// Feature missing on either side.
    Unsupported,
    /// Invalid argument.
    InvalidInput,
    /// The session has ended.
    Ended,
    /// Protocol or internal error.
    Other,
}

/// Error returned by this crate.
#[derive(Debug, Clone)]
pub struct Error {
    kind: ErrorKind,
    message: String,
}

/// Result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
        }
    }

    pub(crate) fn protocol(message: impl Into<String>) -> Error {
        Error::new(ErrorKind::Other, message)
    }

    /// Returns the category.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::new(ErrorKind::Unreachable, format!("connection failed: {e}"))
    }
}

impl From<Malformed> for Error {
    fn from(e: Malformed) -> Error {
        Error::protocol(e.0)
    }
}

impl From<crypto::Error> for Error {
    fn from(e: crypto::Error) -> Error {
        Error::protocol(e.0)
    }
}

impl From<pairing::Error> for Error {
    fn from(e: pairing::Error) -> Error {
        let kind = match e {
            pairing::Error::Invalid(_) => ErrorKind::Other,
            _ => ErrorKind::WrongCode,
        };
        Error::new(kind, e.to_string())
    }
}

impl From<inner::Error> for Error {
    fn from(e: inner::Error) -> Error {
        use inner::ErrorKind as K;
        let kind = match e.kind() {
            K::NotFound => ErrorKind::NotFound,
            K::Io => ErrorKind::Unreachable,
            K::Usage => ErrorKind::InvalidInput,
            _ => ErrorKind::Other,
        };
        Error::new(kind, e.to_string())
    }
}
