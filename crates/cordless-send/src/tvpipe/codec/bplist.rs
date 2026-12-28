pub(crate) use crate::wire::plist::{Dict, Plist};

impl From<crate::wire::Malformed> for crate::tvpipe::error::Error {
    fn from(e: crate::wire::Malformed) -> Self {
        crate::tvpipe::error::Error::malformed(e.0)
    }
}
