//! Pictures as apps hand them over.

use crate::{Error, Result};

/// How a pixel is stored: 8 bits per color, in this order in memory.
/// Transparency is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    Bgra,
    Rgba,
}

/// One picture in memory, top row first.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub data: &'a [u8],
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub stride: usize,
    pub format: Format,
}

impl<'a> Frame<'a> {
    /// A picture without gaps between its rows.
    pub fn new(data: &'a [u8], width: u32, height: u32, format: Format) -> Frame<'a> {
        Frame {
            data,
            width,
            height,
            stride: width as usize * 4,
            format,
        }
    }

    /// Copies it, with black borders that give it the shape of `screen`.
    /// The encoder then only scales: graphics chips do not all paint their
    /// borders black.
    pub(crate) fn to_picture(self, screen: (u32, u32)) -> Result<Picture> {
        if !(16..=8192).contains(&self.width) || !(16..=8192).contains(&self.height) {
            return Err(Error::InvalidInput(format!(
                "cannot encode a picture of {}x{}",
                self.width, self.height
            )));
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let row = w * 4;
        if self.stride < row || self.data.len() < self.stride * (h - 1) + row {
            return Err(Error::InvalidInput(
                "the picture's data is too short".into(),
            ));
        }
        // The smallest size of the screen's shape that holds it, but no
        // borders for a difference nobody can see.
        let (sw, sh) = (screen.0 as usize, screen.1 as usize);
        let (mut full_w, mut full_h) = (w.max(h * sw / sh), h.max(w * sh / sw));
        if full_w - w <= w / 200 && full_h - h <= h / 200 {
            (full_w, full_h) = (w, h);
        }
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
        Ok(Picture {
            data: data.into(),
            width: full_w as u32,
            height: full_h as u32,
            format: self.format,
        })
    }
}

/// A picture of our own, cheap to clone.
#[derive(Clone)]
pub(crate) struct Picture {
    pub data: std::sync::Arc<[u8]>,
    pub width: u32,
    pub height: u32,
    pub format: Format,
}

impl Picture {
    pub fn black(width: u32, height: u32) -> Picture {
        Picture {
            data: vec![0; width as usize * height as usize * 4].into(),
            width,
            height,
            format: Format::Bgra,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_packed() {
        let mut data = vec![9u8; 80 * 16];
        for r in data.chunks_mut(80) {
            r[64..].fill(1);
        }
        let mut f = Frame::new(&data, 16, 16, Format::Rgba);
        f.stride = 80;
        let p = f.to_picture((1920, 1920)).unwrap();
        assert_eq!(p.data.len(), 16 * 16 * 4);
        assert!(p.data.iter().all(|&b| b == 9));
    }

    #[test]
    fn other_shapes_get_black_borders() {
        let white = |w: u32, h: u32| {
            let data = vec![255u8; (w * h * 4) as usize];
            Frame::new(&data, w, h, Format::Bgra)
                .to_picture((1920, 1080))
                .unwrap()
        };
        let at = |p: &Picture, x: u32, y: u32| p.data[((y * p.width + x) * 4) as usize];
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
        // The same shape, or as good as.
        let p = white(1280, 720);
        assert_eq!((p.width, p.height), (1280, 720));
        let p = white(1366, 768);
        assert_eq!((p.width, p.height), (1366, 768));
    }

    #[test]
    fn unusable_pictures_are_refused() {
        let data = vec![0u8; 16 * 16 * 4];
        assert!(Frame::new(&data, 16, 16, Format::Bgra)
            .to_picture((1920, 1080))
            .is_ok());
        assert!(Frame::new(&data, 16, 17, Format::Bgra)
            .to_picture((1920, 1080))
            .is_err());
        assert!(Frame::new(&data, 0, 16, Format::Bgra)
            .to_picture((1920, 1080))
            .is_err());
        assert!(Frame::new(&data, u32::MAX, u32::MAX, Format::Bgra)
            .to_picture((1920, 1080))
            .is_err());
    }
}
