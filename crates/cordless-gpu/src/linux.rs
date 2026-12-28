use std::os::fd::OwnedFd;

/// What an encoder reads without a copy. Passed to the source of the pictures.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Gpu {
    /// Supported layouts, best first. Empty if the encoder reads none.
    pub layouts: Vec<Layout>,
}

/// Arrangement of the pixels, as defined by the Linux DRM subsystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Pixel format, e.g. `u32::from_le_bytes(*b"XR24")`.
    pub fourcc: u32,
    /// Format modifier.
    pub modifier: u64,
}

/// DMA-BUF.
#[derive(Debug)]
pub struct Memory {
    /// Arrangement of the pixels.
    pub layout: Layout,
    /// Planes in the order of the format.
    pub planes: Vec<Plane>,
}

/// Part of a [`Memory`].
#[derive(Debug)]
pub struct Plane {
    /// DMA-BUF that contains the plane.
    pub file: OwnedFd,
    /// Start of the plane in bytes.
    pub offset: usize,
    /// Bytes per row.
    pub stride: i32,
}
