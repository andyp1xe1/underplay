use crate::encoder::{Backend, Output, Settings};
use crate::{Error, Result};

pub(crate) fn open(_: &Settings, _: Output) -> Result<Box<dyn Backend>> {
    Err(Error::NoEncoder("unsupported platform".into()))
}
