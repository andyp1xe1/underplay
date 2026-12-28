use std::sync::mpsc::Sender;

use crate::create::Pcm;
use crate::{Error, Result};

pub(crate) struct Speaker;

impl Speaker {
    pub(crate) fn new(_: &str, _: Sender<Pcm>) -> Result<Speaker> {
        Err(Error::Unavailable("unsupported platform".into()))
    }
}
