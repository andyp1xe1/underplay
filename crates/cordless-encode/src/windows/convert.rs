// Follows Luch `win/convert.rs` (GPL-3.0-or-later).

use std::mem::ManuallyDrop;

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;

use super::gpu::{make, some, Device};
use super::video_type;
use crate::encoder::Settings;
use crate::frame::{Format, Picture};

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
    kind: (u32, u32, Format),
    texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorInputView,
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

    pub(super) fn convert(&mut self, picture: &Picture) -> Result<IMFSample> {
        let kind = (picture.width, picture.height, picture.format);
        let source = match self.source.take().filter(|s| s.kind == kind) {
            Some(source) => source,
            None => self.source(kind)?,
        };
        unsafe {
            let data = picture.data.as_ptr().cast();
            let row = picture.width * 4;
            self.context
                .UpdateSubresource(&source.texture, 0, None, data, row, 0);
            let sample = self.surfaces.AllocateSample()?;
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let surface: ID3D11Texture2D = make(|iid, out| buffer.GetResource(iid, out))?;
            self.draw(&source, &surface, buffer.GetSubresourceIndex()?)?;
            self.source = Some(source);
            Ok(sample)
        }
    }

    unsafe fn draw(&self, source: &Source, surface: &ID3D11Texture2D, index: u32) -> Result<()> {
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
            pInputSurface: ManuallyDrop::new(Some(source.view.clone())),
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

    fn source(&self, kind: (u32, u32, Format)) -> Result<Source> {
        let (width, height, format) = kind;
        let rate = DXGI_RATIONAL {
            Numerator: self.fps,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: width,
            InputHeight: height,
            OutputFrameRate: rate,
            OutputWidth: self.size.0,
            OutputHeight: self.size.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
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
        let (mut made, mut view) = (None, None);
        unsafe {
            let formats = self.video_device.CreateVideoProcessorEnumerator(&content)?;
            let processor = self.video_device.CreateVideoProcessor(&formats, 0)?;
            let rgb = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
            let yuv = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
            let context = &self.video_context;
            context.VideoProcessorSetStreamColorSpace1(&processor, 0, rgb);
            context.VideoProcessorSetOutputColorSpace1(&processor, yuv);
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            self.device
                .CreateTexture2D(&texture, None, Some(&mut made))?;
            let texture: ID3D11Texture2D = some(made)?;
            self.video_device.CreateVideoProcessorInputView(
                &texture,
                &formats,
                &input,
                Some(&mut view),
            )?;
            Ok(Source {
                kind,
                texture,
                view: some(view)?,
                formats,
                processor,
            })
        }
    }
}
