use crate::tvpipe::error as inner;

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
