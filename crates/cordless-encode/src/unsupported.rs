use crate::encoder::{Backend, Output, Settings};
use crate::{Error, Gpu, Result};

pub(crate) fn open(_: &Settings, _: Option<&Gpu>, _: Output) -> Result<Box<dyn Backend>> {
    Err(Error::NoEncoder("unsupported platform".into()))
}
