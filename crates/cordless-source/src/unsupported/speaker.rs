use std::sync::mpsc::Sender;

use crate::speaker::{Pcm, Speaker};
use crate::{Error, Result};

pub(crate) struct OpenSpeaker;

impl OpenSpeaker {
    pub(crate) fn new(_: Speaker<'_>, _: Sender<Pcm>) -> Result<OpenSpeaker> {
        Err(Error::Unavailable("not implemented on this system".into()))
    }
}
