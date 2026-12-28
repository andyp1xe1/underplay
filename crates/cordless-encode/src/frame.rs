use std::sync::Arc;

use crate::{Error, GpuPicture, Result};

/// Pixel format, 8 bits per channel in memory order. Alpha is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    /// Blue, green, red, alpha.
    Bgra,
    /// Red, green, blue, alpha.
    Rgba,
}

/// Frame in memory, top row first.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    /// Pixel data.
    pub data: &'a [u8],
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes per row, including padding.
    pub stride: usize,
    /// Pixel format.
    pub format: Format,
}

impl<'a> Frame<'a> {
    /// Creates a frame without row padding.
    pub fn new(data: &'a [u8], width: u32, height: u32, format: Format) -> Frame<'a> {
        Frame {
            data,
            width,
            height,
            stride: width as usize * 4,
            format,
        }
    }

    pub(crate) fn to_picture(self, screen: (u32, u32)) -> Result<Picture> {
        self.to_pixels(screen).map(Picture::Memory)
    }

    fn to_pixels(self, screen: (u32, u32)) -> Result<Pixels> {
        check_size((self.width, self.height))?;
        let (w, h) = (self.width as usize, self.height as usize);
        let row = w * 4;
        if self.stride < row || self.data.len() < self.stride * (h - 1) + row {
            return Err(Error::InvalidInput(
                "frame data is shorter than stride * height".into(),
            ));
        }
        let (width, height) = with_borders((self.width, self.height), screen);
        let (full_w, full_h) = (width as usize, height as usize);
        let left = (full_w - w) / 2 * 4;
        let right = (full_w - w) * 4 - left;
        let top = (full_h - h) / 2;
        let mut data = Vec::with_capacity(full_w * full_h * 4);
        data.resize(top * full_w * 4, 0);
        for r in self.data.chunks(self.stride).take(h) {
            data.resize(data.len() + left, 0);
            data.extend_from_slice(&r[..row]);
            data.resize(data.len() + right, 0);
        }
        data.resize(full_w * full_h * 4, 0);
        Ok(Pixels {
            data: Bytes(Arc::new(data)),
            width,
            height,
            format: self.format,
        })
    }
}

fn check_size((width, height): (u32, u32)) -> Result<()> {
    if (16..=8192).contains(&width) && (16..=8192).contains(&height) {
        return Ok(());
    }
    let message = format!("unsupported picture size {width}x{height}");
    Err(Error::InvalidInput(message))
}

pub(crate) fn with_borders((w, h): (u32, u32), (sw, sh): (u32, u32)) -> (u32, u32) {
    let scale = |a: u32, b: u32, c: u32| (u64::from(a) * u64::from(b) / u64::from(c)) as u32;
    let (full_w, full_h) = (w.max(scale(h, sw, sh)), h.max(scale(w, sh, sw)));
    let is_close = full_w - w <= w / 200 && full_h - h <= h / 200;
    if is_close {
        (w, h)
    } else {
        (full_w, full_h)
    }
}

#[derive(Clone)]
pub(crate) struct Bytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

pub(crate) struct Pixels {
    pub data: Bytes,
    pub width: u32,
    pub height: u32,
    pub format: Format,
}

pub(crate) enum Picture {
    Memory(Pixels),
    Gpu(Arc<GpuPicture>),
}

impl Picture {
    pub(crate) fn gpu(picture: GpuPicture) -> Result<Picture> {
        check_size((picture.width, picture.height))?;
        Ok(Picture::Gpu(Arc::new(picture)))
    }

    pub(crate) fn black(width: u32, height: u32) -> Picture {
        Picture::Memory(Pixels {
            data: Bytes(Arc::new(vec![0; width as usize * height as usize * 4])),
            width,
            height,
            format: Format::Bgra,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_row_padding() {
        let mut data = vec![9u8; 80 * 16];
        for r in data.chunks_mut(80) {
            r[64..].fill(1);
        }
        let mut f = Frame::new(&data, 16, 16, Format::Rgba);
        f.stride = 80;
        let p = f.to_pixels((1920, 1920)).unwrap();
        assert_eq!(p.data.as_ref().len(), 16 * 16 * 4);
        assert!(p.data.as_ref().iter().all(|&b| b == 9));
    }

    #[test]
    fn letterboxes_to_the_output_aspect_ratio() {
        let white = |w: u32, h: u32| {
            let data = vec![255u8; (w * h * 4) as usize];
            Frame::new(&data, w, h, Format::Bgra)
                .to_pixels((1920, 1080))
                .unwrap()
        };
        let at = |p: &Pixels, x: u32, y: u32| p.data.as_ref()[((y * p.width + x) * 4) as usize];
        let p = white(800, 600);
        assert_eq!((p.width, p.height), (1066, 600));
        assert_eq!(
            [0, 132, 133, 932, 933, 1065].map(|x| at(&p, x, 300)),
            [0, 0, 255, 255, 0, 0]
        );
        let p = white(1000, 500);
        assert_eq!((p.width, p.height), (1000, 562));
        assert_eq!(
            [0, 30, 31, 530, 531, 561].map(|y| at(&p, 500, y)),
            [0, 0, 255, 255, 0, 0]
        );
        let p = white(1280, 720);
        assert_eq!((p.width, p.height), (1280, 720));
        let p = white(1366, 768);
        assert_eq!((p.width, p.height), (1366, 768));
    }

    #[test]
    fn rejects_invalid_frames() {
        let data = vec![0u8; 16 * 16 * 4];
        assert!(Frame::new(&data, 16, 16, Format::Bgra)
            .to_pixels((1920, 1080))
            .is_ok());
        assert!(Frame::new(&data, 16, 17, Format::Bgra)
            .to_pixels((1920, 1080))
            .is_err());
        assert!(Frame::new(&data, 0, 16, Format::Bgra)
            .to_pixels((1920, 1080))
            .is_err());
        assert!(Frame::new(&data, u32::MAX, u32::MAX, Format::Bgra)
            .to_pixels((1920, 1080))
            .is_err());
    }
}
