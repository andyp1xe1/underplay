use std::sync::Arc;

use underplay_gpu::Part;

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

/// How a picture is fitted into a video of another shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Fit {
    /// Shows everything, with black borders if needed.
    #[default]
    Whole,
    /// Leaves no borders. Cuts off the edges if needed.
    Fill,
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

    pub(crate) fn to_picture(self, screen: (u32, u32), fit: Fit) -> Result<Picture> {
        self.to_pixels(screen, fit).map(Picture::Memory)
    }

    fn to_pixels(self, screen: (u32, u32), fit: Fit) -> Result<Pixels> {
        check_size((self.width, self.height))?;
        let (w, h) = (self.width as usize, self.height as usize);
        let row = w * 4;
        if self.stride < row || self.data.len() < self.stride * (h - 1) + row {
            return Err(Error::InvalidInput(
                "frame data is shorter than stride * height".into(),
            ));
        }
        let whole = Part {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        };
        let part = shown(whole, screen, fit);
        let (width, height) = with_borders((part.width, part.height), screen);
        let (w, h) = (part.width as usize, part.height as usize);
        let (x, y) = (part.x as usize * 4, part.y as usize);
        let row = w * 4;
        let (full_w, full_h) = (width as usize, height as usize);
        let left = (full_w - w) / 2 * 4;
        let right = (full_w - w) * 4 - left;
        let top = (full_h - h) / 2;
        let mut data = Vec::with_capacity(full_w * full_h * 4);
        data.resize(top * full_w * 4, 0);
        for r in self.data.chunks(self.stride).skip(y).take(h) {
            data.resize(data.len() + left, 0);
            data.extend_from_slice(&r[x..x + row]);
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

pub(crate) fn shown(part: Part, (sw, sh): (u32, u32), fit: Fit) -> Part {
    if fit == Fit::Whole {
        return part;
    }
    let scale = |a: u32, b: u32, c: u32| (u64::from(a) * u64::from(b) / u64::from(c)) as u32;
    let width = part.width.min(scale(part.height, sw, sh).max(1));
    let height = part.height.min(scale(part.width, sh, sw).max(1));
    Part {
        x: part.x + (part.width - width) / 2,
        y: part.y + (part.height - height) / 2,
        width,
        height,
    }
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
        let (width, height, part) = (picture.width, picture.height, picture.part);
        check_size((width, height))?;
        check_size((part.width, part.height))?;
        if part.x + part.width > width || part.y + part.height > height {
            let message = "the part is larger than the picture";
            return Err(Error::InvalidInput(message.into()));
        }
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
        let p = f.to_pixels((1920, 1920), Fit::Whole).unwrap();
        assert_eq!(p.data.as_ref().len(), 16 * 16 * 4);
        assert!(p.data.as_ref().iter().all(|&b| b == 9));
    }

    #[test]
    fn letterboxes_to_the_output_aspect_ratio() {
        let white = |w: u32, h: u32| {
            let data = vec![255u8; (w * h * 4) as usize];
            Frame::new(&data, w, h, Format::Bgra)
                .to_pixels((1920, 1080), Fit::Whole)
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
            .to_pixels((1920, 1080), Fit::Whole)
            .is_ok());
        assert!(Frame::new(&data, 16, 17, Format::Bgra)
            .to_pixels((1920, 1080), Fit::Whole)
            .is_err());
        assert!(Frame::new(&data, 0, 16, Format::Bgra)
            .to_pixels((1920, 1080), Fit::Whole)
            .is_err());
        assert!(Frame::new(&data, u32::MAX, u32::MAX, Format::Bgra)
            .to_pixels((1920, 1080), Fit::Whole)
            .is_err());
    }

    #[test]
    fn fills_the_output_by_cutting_off_the_edges() {
        let numbers: Vec<u8> = (0..80 * 40)
            .flat_map(|n| [(n % 80) as u8, (n / 80) as u8, 0, 0])
            .collect();
        let frame = Frame::new(&numbers, 80, 40, Format::Bgra);
        let p = frame.to_pixels((1000, 1000), Fit::Fill).unwrap();
        assert_eq!((p.width, p.height), (40, 40));
        assert_eq!(p.data.as_ref()[..2], [20, 0]);
        let p = frame.to_pixels((400, 100), Fit::Fill).unwrap();
        assert_eq!((p.width, p.height), (80, 20));
        assert_eq!(p.data.as_ref()[..2], [0, 10]);
    }

    #[test]
    fn a_part_is_cut_from_its_own_middle() {
        let window = Part {
            x: 100,
            y: 50,
            width: 600,
            height: 300,
        };
        assert_eq!(shown(window, (1920, 1080), Fit::Whole), window);
        let filled = shown(window, (1000, 1000), Fit::Fill);
        assert_eq!(
            filled,
            Part {
                x: 250,
                y: 50,
                width: 300,
                height: 300
            }
        );
    }
}
