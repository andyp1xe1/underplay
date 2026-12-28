use crate::screen::{Pictures, Screen, ScreenOptions};
use crate::{Error, Result};

pub(crate) struct OpenScreen {
    pub(crate) remembered: Option<String>,
}

impl OpenScreen {
    pub(crate) fn new(_: Screen, _: ScreenOptions) -> Result<(OpenScreen, Pictures)> {
        Err(Error::Unavailable("not implemented on this system".into()))
    }
}
