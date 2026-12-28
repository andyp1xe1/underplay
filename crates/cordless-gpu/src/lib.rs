//! Pictures in graphics memory, passed between libraries without a copy.
//!
//! | Platform | [`Memory`] | [`Gpu`] |
//! |---|---|---|
//! | Linux | DMA-BUF | Layouts that the encoder reads |
//! | Windows | Direct3D 11 texture | Direct3D 11 device of the encoder |
//!
//! `cordless-encode` and `cordless-source` re-export [`Gpu`] and [`GpuPicture`]. Applications need
//! this crate only to pass on pictures that they draw themselves.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "unsupported.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

use std::fmt::{Debug, Formatter};
use std::time::Instant;

pub use platform::*;

/// Picture in graphics memory. Dropping it returns the memory to its owner.
pub struct GpuPicture {
    /// Pixels.
    pub memory: Memory,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Capture time.
    pub time: Instant,
    _owner: Box<dyn Send + Sync>,
}

impl GpuPicture {
    /// Wraps `memory`. `owner` is dropped when the picture is no longer in use, and the memory must
    /// not change before.
    pub fn new(
        memory: Memory,
        (width, height): (u32, u32),
        time: Instant,
        owner: impl Send + Sync + 'static,
    ) -> GpuPicture {
        GpuPicture {
            memory,
            width,
            height,
            time,
            _owner: Box::new(owner),
        }
    }
}

impl Debug for GpuPicture {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "GpuPicture({}x{})", self.width, self.height)
    }
}
