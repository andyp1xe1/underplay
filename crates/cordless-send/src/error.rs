//! What can go wrong, in terms an app can show or act on.

use crate::tvpipe::error as inner;

/// The kind of failure. [`Error`]'s text says more, in English.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// No receiver with that name or address.
    NotFound,
    /// The receiver did not answer, or the network is down.
    Unreachable,
    /// Nobody accepted the request on the receiver in time.
    NotAccepted,
    /// The PIN or password was wrong.
    WrongCode,
    /// The person did not enter a PIN or password.
    Cancelled,
    /// A setting on the receiver keeps this computer out.
    NotAllowed,
    /// The receiver lacks something we need, or we lack support for it.
    Unsupported,
    /// The app passed something unusable.
    InvalidInput,
    /// The session has already ended.
    Ended,
    /// Anything else.
    Other,
}

#[derive(Debug, Clone)]
pub struct Error {
    kind: ErrorKind,
    message: String,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
        }
    }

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

impl From<inner::Error> for Error {
    fn from(e: inner::Error) -> Error {
        use inner::ErrorKind as K;
        let kind = match (e.code(), e.kind()) {
            (Some("not-approved"), _) => ErrorKind::NotAccepted,
            (Some("home-only" | "forbidden"), _) => ErrorKind::NotAllowed,
            (Some("password-unsupported"), _) => ErrorKind::Unsupported,
            (_, K::Auth) => ErrorKind::WrongCode,
            (_, K::NotFound) => ErrorKind::NotFound,
            (_, K::Io | K::Timeout | K::Closed) => ErrorKind::Unreachable,
            (_, K::Unsupported | K::Unimplemented) => ErrorKind::Unsupported,
            (_, K::Usage) => ErrorKind::InvalidInput,
            _ => ErrorKind::Other,
        };
        Error::new(kind, e.to_string())
    }
}
