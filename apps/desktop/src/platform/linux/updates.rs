// None of the packages updates itself.

use std::fs::File;
use std::io::{self, Empty, ErrorKind, Read};
use std::path::Path;

use crate::platform::Outcome;

pub const INSTALLER: Option<&str> = None;

pub struct Download(Empty);

impl Download {
    pub fn size(&self) -> u64 {
        0
    }
}

impl Read for Download {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

pub fn download(_: &str) -> io::Result<Download> {
    Err(ErrorKind::Unsupported.into())
}

pub fn lock(_: &Path) -> io::Result<File> {
    Err(ErrorKind::Unsupported.into())
}

pub fn update(_: &Path) -> Outcome {
    Outcome::Failed
}
