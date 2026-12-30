// Follows Luch `win/convert.rs` (GPL-3.0-or-later).

use std::mem::ManuallyDrop;

use windows::core::{Interface, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;

use super::gpu::{make, some, Device};
use super::video_type;
use crate::encoder::Settings;
use underplay_gpu::Part;

use crate::frame::{shown, with_borders, Fit, Format, Picture, Pixels};

const SURFACES: (u32, u32) = (4, 16);

pub(super) struct Converter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext1,
    surfaces: IMFVideoSampleAllocatorEx,
    size: (u32, u32),
    fps: u32,
    source: Option<Source>,
}

struct Source {
    size: (u32, u32),
    part: Part,
    upload: Option<(Format, ID3D11Texture2D)>,
    formats: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

impl Converter {
    pub(super) fn new(device: &Device, settings: &Settings) -> Result<Converter> {
        unsafe {
            let surfaces: IMFVideoSampleAllocatorEx =
                make(|iid, out| MFCreateVideoSampleAllocatorEx(iid, out))?;
            surfaces.SetDirectXManager(&device.manager)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = some(attributes)?;
            attributes.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)?;
            let nv12 = video_type(&MFVideoFormat_NV12, settings)?;
            surfaces.InitializeSampleAllocatorEx(SURFACES.0, SURFACES.1, &attributes, &nv12)?;
            Ok(Converter {
                device: device.device.clone(),
                context: device.context.clone(),
                video_device: device.device.cast()?,
                video_context: device.context.cast()?,
                surfaces,
                size: (settings.width, settings.height),
                fps: settings.fps,
                source: None,
            })
        }
    }

    pub(super) fn convert(&mut self, picture: &Picture, fit: Fit) -> Result<IMFSample> {
        let (size, part) = match picture {
            Picture::Memory(p) => {
                let (width, height) = (p.width, p.height);
                let whole = Part {
                    x: 0,
                    y: 0,
                    width,
                    height,
                };
                ((width, height), whole)
            }
            Picture::Gpu(p) => ((p.width, p.height), shown(p.part, self.size, fit)),
        };
        let known = self.source.take();
        let mut source = match known.filter(|s| (s.size, s.part) == (size, part)) {
            Some(source) => source,
            None => self.source(size, part)?,
        };
        let texture = match picture {
            Picture::Memory(p) => self.upload(p, &mut source)?,
            Picture::Gpu(p) => p.memory.texture.clone(),
        };
        unsafe {
            let sample = self.surfaces.AllocateSample()?;
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let surface: ID3D11Texture2D = make(|iid, out| buffer.GetResource(iid, out))?;
            let index = buffer.GetSubresourceIndex()?;
            self.draw(&source, &texture, &surface, index)?;
            self.source = Some(source);
            Ok(sample)
        }
    }

    fn upload(&self, picture: &Pixels, source: &mut Source) -> Result<ID3D11Texture2D> {
        let known = source.upload.take().filter(|u| u.0 == picture.format);
        let texture = match known {
            Some((_, texture)) => texture,
            None => self.texture(source.size, picture.format)?,
        };
        let data = picture.data.as_ref().as_ptr().cast();
        let row = picture.width * 4;
        unsafe {
            self.context
                .UpdateSubresource(&texture, 0, None, data, row, 0);
        }
        source.upload = Some((picture.format, texture.clone()));
        Ok(texture)
    }

    unsafe fn draw(
        &self,
        source: &Source,
        texture: &ID3D11Texture2D,
        surface: &ID3D11Texture2D,
        index: u32,
    ) -> Result<()> {
        let input = self.input_view(texture, &source.formats)?;
        let target = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                    MipSlice: 0,
                    FirstArraySlice: index,
                    ArraySize: 1,
                },
            },
        };
        let mut view = None;
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(input)),
            ..Default::default()
        };
        let streams = std::slice::from_ref(&stream);
        let drawn = self
            .video_device
            .CreateVideoProcessorOutputView(surface, &source.formats, &target, Some(&mut view))
            .and_then(|()| some(view))
            .and_then(|view: ID3D11VideoProcessorOutputView| {
                self.video_context
                    .VideoProcessorBlt(&source.processor, &view, 0, streams)
            });
        ManuallyDrop::drop(&mut stream.pInputSurface);
        drawn
    }

    fn source(&self, size: (u32, u32), part: Part) -> Result<Source> {
        let rate = DXGI_RATIONAL {
            Numerator: self.fps,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: size.0,
            InputHeight: size.1,
            OutputFrameRate: rate,
            OutputWidth: self.size.0,
            OutputHeight: self.size.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let shown = self.without_borders((part.width, part.height));
        let cut = RECT {
            left: part.x as i32,
            top: part.y as i32,
            right: (part.x + part.width) as i32,
            bottom: (part.y + part.height) as i32,
        };
        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                RGBA: D3D11_VIDEO_COLOR_RGBA {
                    A: 1.0,
                    ..Default::default()
                },
            },
        };
        unsafe {
            let formats = self.video_device.CreateVideoProcessorEnumerator(&content)?;
            let processor = self.video_device.CreateVideoProcessor(&formats, 0)?;
            let rgb = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
            let yuv = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
            let context = &self.video_context;
            context.VideoProcessorSetStreamColorSpace1(&processor, 0, rgb);
            context.VideoProcessorSetOutputColorSpace1(&processor, yuv);
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&cut));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&shown));
            context.VideoProcessorSetOutputBackgroundColor(&processor, false, &black);
            Ok(Source {
                size,
                part,
                upload: None,
                formats,
                processor,
            })
        }
    }

    fn without_borders(&self, size: (u32, u32)) -> RECT {
        let full = with_borders(size, self.size);
        let scaled = |part: u32, full: u32, output: u32| {
            (u64::from(part) * u64::from(output) / u64::from(full)) as i32 & !1
        };
        let width = scaled(size.0, full.0, self.size.0);
        let height = scaled(size.1, full.1, self.size.1);
        let left = ((self.size.0 as i32 - width) / 2) & !1;
        let top = ((self.size.1 as i32 - height) / 2) & !1;
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn texture(&self, (width, height): (u32, u32), format: Format) -> Result<ID3D11Texture2D> {
        let texture = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: match format {
                Format::Bgra => DXGI_FORMAT_B8G8R8A8_UNORM,
                Format::Rgba => DXGI_FORMAT_R8G8B8A8_UNORM,
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut made = None;
        unsafe {
            self.device
                .CreateTexture2D(&texture, None, Some(&mut made))?;
        }
        some(made)
    }

    fn input_view(
        &self,
        texture: &ID3D11Texture2D,
        formats: &ID3D11VideoProcessorEnumerator,
    ) -> Result<ID3D11VideoProcessorInputView> {
        let input = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let mut view = None;
        unsafe {
            self.video_device.CreateVideoProcessorInputView(
                texture,
                formats,
                &input,
                Some(&mut view),
            )?;
        }
        some(view)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use super::super::gpu::Card;
    use super::super::transform::encoders;
    use super::super::Runtime;
    use super::*;
    use crate::{Frame, GpuPicture};

    const STEPS: usize = 32;
    const OUTPUT: (u32, u32) = (1280, 720);

    fn greys(width: usize, height: usize) -> Vec<u8> {
        let row = (0..width).flat_map(|x| [(x * STEPS / width * 8) as u8; 4]);
        row.collect::<Vec<u8>>().repeat(height)
    }

    unsafe fn middle_row(converter: &Converter, sample: &IMFSample) -> (Vec<u8>, Vec<u8>) {
        let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0).unwrap().cast().unwrap();
        let surface: ID3D11Texture2D = make(|iid, out| buffer.GetResource(iid, out)).unwrap();
        let mut about = D3D11_TEXTURE2D_DESC::default();
        surface.GetDesc(&mut about);
        about.ArraySize = 1;
        about.Usage = D3D11_USAGE_STAGING;
        about.BindFlags = 0;
        about.MiscFlags = 0;
        about.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut copy = None;
        let device = &converter.device;
        device
            .CreateTexture2D(&about, None, Some(&mut copy))
            .unwrap();
        let copy = copy.unwrap();
        let index = buffer.GetSubresourceIndex().unwrap();
        let context = &converter.context;
        context.CopySubresourceRegion(&copy, 0, 0, 0, 0, &surface, index, None);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .unwrap();
        let (stride, height) = (map.RowPitch as usize, about.Height as usize);
        let data = std::slice::from_raw_parts(map.pData.cast::<u8>(), stride * height * 3 / 2);
        let width = OUTPUT.0 as usize;
        let row = |at: usize| data[at * stride..][..width].to_vec();
        let middle = OUTPUT.1 as usize / 2;
        let rows = (row(middle), row(height + middle / 2));
        context.Unmap(&copy, 0);
        rows
    }

    #[test]
    #[ignore]
    fn converts_both_kinds_of_memory_on_real_hardware() {
        let _hardware = crate::hardware();
        let _runtime = Runtime::start().unwrap();
        let settings = Settings {
            width: OUTPUT.0,
            height: OUTPUT.1,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: 15,
        };
        let can_encode = |card: &Card| encoders(card).is_ok_and(|found| !found.is_empty());
        for card in Card::all().unwrap().into_iter().filter(can_encode) {
            let device = card.open().unwrap();
            let mut converter = Converter::new(&device, &settings).unwrap();
            let in_use = Arc::new(());
            for (width, shown) in [(1280, 0..1280), (960, 160..1120), (1280, 0..1280)] {
                let pixels = greys(width as usize, 720);
                let frame = Frame::new(&pixels, width, 720, Format::Bgra);
                let texture = converter.texture((width, 720), Format::Bgra).unwrap();
                let data = pixels.as_ptr().cast();
                unsafe {
                    let context = &converter.context;
                    context.UpdateSubresource(&texture, 0, None, data, width * 4, 0);
                }
                let memory = underplay_gpu::Memory { texture };
                let size = (width, 720);
                let picture = GpuPicture::new(memory, size, Instant::now(), in_use.clone());
                let pictures = [frame.to_picture(OUTPUT, Fit::Whole), Picture::gpu(picture)];
                for picture in pictures {
                    let sample = converter.convert(&picture.unwrap(), Fit::Whole).unwrap();
                    let (luma, colour) = unsafe { middle_row(&converter, &sample) };
                    let step = shown.len() / STEPS;
                    for n in 0..STEPS {
                        let wanted = 16 + (n * 8 * 219 + 127) / 255;
                        let got = luma[shown.start + n * step + step / 2] as usize;
                        assert!(got.abs_diff(wanted) <= 2, "{}: {n}: {got}", card.name);
                    }
                    for x in (0..luma.len()).filter(|&x| x + 4 < shown.start || x > shown.end + 4) {
                        let pixel = (luma[x], colour[x]);
                        assert_eq!(pixel, (16, 128), "{}: {x}", card.name);
                    }
                }
            }
            assert_eq!(Arc::strong_count(&in_use), 1);
            println!("{}", card.name);
        }
    }
}
