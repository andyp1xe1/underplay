use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};

/// Graphics card of an encoder. Passed to the source of the pictures.
#[derive(Debug, Clone)]
pub struct Gpu {
    /// Device that must own the pictures. Protected for use from multiple threads.
    pub device: ID3D11Device,
}

/// Texture on [`Gpu::device`].
#[derive(Debug)]
pub struct Memory {
    /// 8-bit BGRA texture, usable as a render target.
    pub texture: ID3D11Texture2D,
}
