// Encoder settings follow doubletake `internal/airplay/capture.go` (LGPL-3.0-or-later).
//
// The first scaler (`crop`) cuts out the part that is shown, the second one (`fit`) draws borders, in
// RGB because AMD's writes them as zeros, which is black only there. Each does nothing while its
// output (`cropped`, `fitted`) is the same as its input.

use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use underplay_gpu::{Layout, Part};

use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use gstreamer_allocators as gst_allocators;
use gstreamer_allocators::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::encoder::{prove, Backend, Output, Settings};
use crate::frame::{shown, with_borders, Fit, Format, Picture};
use crate::{Error, Gpu, GpuPicture, Result};

// Full-range RGB with BT.709 transfer and primaries. With GStreamer's default, sRGB transfer,
// VA-API converts to the BT.709 one and brightens dark colours.
const RGB: &str = "1:1:5:1";

const GPU_MEMORY: &str = "memory:DMABuf";

pub(crate) fn open(
    settings: &Settings,
    _: Option<&Gpu>,
    output: Output,
) -> Result<Box<dyn Backend>> {
    gst::init().map_err(|e| Error::NoEncoder(format!("GStreamer: {e}")))?;
    let mut tried = Vec::new();
    for name in candidates() {
        let start = |output| -> Result<Box<dyn Backend>> {
            Ok(Box::new(Pipeline::new(&name, settings, output)?))
        };
        match prove(settings, start).and_then(|()| start(output.clone())) {
            Ok(encoder) => return Ok(encoder),
            Err(e) => {
                debug!("{name}: {e}");
                tried.push(format!("{name}: {e}"));
            }
        }
    }
    Err(Error::NoEncoder(if tried.is_empty() {
        "GStreamer has no VA-API or NVENC H.264 encoder".into()
    } else {
        tried.join("; ")
    }))
}

fn candidates() -> Vec<String> {
    gst::ElementFactory::factories_with_type(
        gst::ElementFactoryType::VIDEO_ENCODER,
        gst::Rank::NONE,
    )
    .iter()
    .map(|f| f.name().to_string())
    .filter(|n| chain(n).is_some())
    .collect()
}

fn chain(encoder: &str) -> Option<(String, &'static [(&'static str, &'static str)])> {
    const VA: &[(&str, &str)] = &[
        ("rate-control", "cbr"),
        ("b-frames", "0"),
        ("ref-frames", "1"),
        ("target-usage", "6"),
    ];
    const NV: &[(&str, &str)] = &[
        ("rc-mode", "cbr"),
        ("bframes", "0"),
        ("preset", "low-latency-hq"),
        ("zerolatency", "true"),
    ];
    let va = encoder
        .strip_suffix("h264enc")
        .or_else(|| encoder.strip_suffix("h264lpenc"))
        .filter(|p| p.starts_with("va"));
    if let Some(chip) = va {
        let scaler = if chip == "va" {
            "vapostproc".into()
        } else {
            format!("{chip}postproc")
        };
        let front = format!(
            "{scaler} name=crop ! capsfilter name=cropped \
             ! {scaler} name=fit add-borders=true ! capsfilter name=fitted \
             ! {scaler} ! video/x-raw(memory:VAMemory)"
        );
        return Some((front, VA));
    }
    (encoder.starts_with("nv") && encoder.ends_with("h264enc")).then(|| {
        (
            "videoconvertscale add-borders=false ! video/x-raw".into(),
            NV,
        )
    })
}

struct Pipeline {
    name: String,
    pipeline: gst::Pipeline,
    input: gst_app::AppSrc,
    encoder: gst::Element,
    cropped: Option<gst::Element>,
    fitted: Option<gst::Element>,
    layouts: Vec<Layout>,
    size: (u32, u32),
    kind: Option<(Kind, Part)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Memory(u32, u32, Format),
    Gpu(u32, u32, Layout),
}

impl Kind {
    fn of(picture: &Picture) -> Kind {
        match picture {
            Picture::Memory(p) => Kind::Memory(p.width, p.height, p.format),
            Picture::Gpu(p) => Kind::Gpu(p.width, p.height, p.memory.layout),
        }
    }

    fn caps(self) -> std::result::Result<gst::Caps, glib::BoolError> {
        match self {
            Kind::Memory(width, height, format) => {
                let format = match format {
                    Format::Bgra => gst_video::VideoFormat::Bgrx,
                    Format::Rgba => gst_video::VideoFormat::Rgbx,
                };
                let colours = gst_video::VideoColorimetry::from_str(RGB)?;
                gst_video::VideoInfo::builder(format, width, height)
                    .colorimetry(&colours)
                    .build()?
                    .to_caps()
            }
            Kind::Gpu(width, height, layout) => {
                let Layout { fourcc, modifier } = layout;
                let layout = gst_video::dma_drm_fourcc_to_string(fourcc, modifier);
                Ok(gst::Caps::builder("video/x-raw")
                    .features([GPU_MEMORY])
                    .field("format", "DMA_DRM")
                    .field("drm-format", layout)
                    .field("width", width as i32)
                    .field("height", height as i32)
                    .field("framerate", gst::Fraction::new(0, 1))
                    .field("colorimetry", RGB)
                    .build())
            }
        }
    }

    fn whole(self) -> Part {
        let (Kind::Memory(width, height, _) | Kind::Gpu(width, height, _)) = self;
        Part {
            x: 0,
            y: 0,
            width,
            height,
        }
    }
}

fn rgb((width, height): (u32, u32)) -> gst::Caps {
    gst::Caps::builder("video/x-raw")
        .features(["memory:VAMemory"])
        .field("format", "BGRx")
        .field("width", width as i32)
        .field("height", height as i32)
        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
        .build()
}

fn layouts(scaler: &gst::Element) -> Vec<Layout> {
    const READ: [&[u8; 4]; 4] = [b"XR24", b"AR24", b"XB24", b"AB24"];
    let is_input = |t: &gst::PadTemplate| t.direction() == gst::PadDirection::Sink;
    let templates = scaler.pad_template_list().into_iter().filter(is_input);
    let mut names = Vec::new();
    for caps in templates.map(|t| t.caps().to_owned()) {
        let on_gpu = |f: &gst::CapsFeaturesRef| f.contains(GPU_MEMORY);
        for (structure, _) in caps.iter_with_features().filter(|(_, f)| on_gpu(f)) {
            match structure.get::<gst::List>("drm-format") {
                Ok(list) => names.extend(list.iter().filter_map(|v| v.get::<String>().ok())),
                Err(_) => names.extend(structure.get::<String>("drm-format")),
            }
        }
    }
    let layouts = names
        .iter()
        .filter_map(|name| gst_video::dma_drm_fourcc_from_str(name).ok());
    let mut layouts: Vec<_> = layouts
        .map(|(fourcc, modifier)| Layout { fourcc, modifier })
        .collect();
    let rank = |l: &Layout| {
        READ.iter()
            .position(|f| u32::from_le_bytes(**f) == l.fourcc)
    };
    layouts.retain(|l| rank(l).is_some());
    layouts.sort_by_key(rank);
    layouts
}

pub(crate) fn reads(gpu: &Gpu, picture: &GpuPicture) -> bool {
    gpu.layouts.contains(&picture.memory.layout)
}

struct Held(Arc<GpuPicture>);

impl AsRef<[u8]> for Held {
    fn as_ref(&self) -> &[u8] {
        let Held(_picture) = self;
        &[]
    }
}

#[allow(unsafe_code)]
fn wrap(picture: &Arc<GpuPicture>) -> std::result::Result<gst::Buffer, String> {
    let allocator = gst_allocators::DmaBufAllocator::new();
    let (mut offsets, mut strides) = (Vec::new(), Vec::new());
    let held = gst::Buffer::from_slice(Held(picture.clone()));
    let mut buffer = gst::Buffer::new();
    let content = buffer.make_mut();
    let mut start = 0;
    for plane in &picture.memory.planes {
        let mut file = File::from(plane.file.try_clone().map_err(|e| e.to_string())?);
        let size = file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())? as usize;
        let memory = unsafe { allocator.alloc_dmabuf(file, size) };
        content.append_memory(memory.map_err(|e| e.to_string())?);
        offsets.push(start + plane.offset);
        strides.push(plane.stride);
        start += size;
    }
    gst_video::VideoMeta::add_full(
        content,
        gst_video::VideoFrameFlags::empty(),
        gst_video::VideoFormat::DmaDrm,
        picture.width,
        picture.height,
        &offsets,
        &strides,
    )
    .map_err(|e| e.to_string())?;
    gst::ParentBufferMeta::add(content, &held);
    Ok(buffer)
}

impl Pipeline {
    fn new(name: &str, s: &Settings, output: Output) -> Result<Pipeline> {
        let failed = |e: String| Error::Failed(e);
        let (front, properties) = chain(name).ok_or_else(|| failed("unknown encoder".into()))?;
        let text = format!(
            "appsrc name=in is-live=true format=time max-buffers=2 \
             ! {front},format=NV12,width={},height={},pixel-aspect-ratio=1/1,colorimetry=bt709 \
             ! {name} name=enc ! h264parse config-interval=-1 \
             ! video/x-h264,stream-format=byte-stream,alignment=au \
             ! appsink name=out sync=false",
            s.width, s.height
        );
        let pipeline = gst::parse::launch(&text)
            .map_err(|e| failed(e.to_string()))?
            .downcast::<gst::Pipeline>()
            .map_err(|_| failed("not a pipeline".into()))?;
        let part = |n: &str| pipeline.by_name(n).ok_or_else(|| failed(format!("no {n}")));
        let encoder = part("enc")?;
        for (key, value) in properties {
            if encoder.find_property(key).is_some() {
                encoder.set_property_from_str(key, value);
            }
        }
        set_first(&encoder, &["key-int-max", "gop-size"], s.keyframe_every)?;
        set_bitrate(&encoder, s.bitrate_kbps)?;
        let input = part("in")?
            .downcast::<gst_app::AppSrc>()
            .map_err(|_| failed("no input".into()))?;
        let sink = part("out")?
            .downcast::<gst_app::AppSink>()
            .map_err(|_| failed("no output".into()))?;
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let time = sample
                        .segment()
                        .and_then(|s| s.downcast_ref::<gst::ClockTime>())
                        .and_then(|s| s.to_running_time(buffer.pts()?))
                        .ok_or(gst::FlowError::Error)?;
                    let data = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                    let _ = output.send((data.to_vec(), time.into()));
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let pipeline_part = |name| pipeline.by_name(name);
        let p = Pipeline {
            name: name.to_owned(),
            input,
            encoder,
            cropped: pipeline_part("cropped"),
            fitted: pipeline_part("fitted"),
            layouts: pipeline_part("fit").as_ref().map_or_else(Vec::new, layouts),
            size: (s.width, s.height),
            kind: None,
            pipeline,
        };
        p.pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| p.problem().unwrap_or_else(|| failed(e.to_string())))?;
        Ok(p)
    }

    fn expect(&mut self, kind: Kind, part: Part) -> std::result::Result<(), glib::BoolError> {
        let caps = kind.caps()?;
        let size = (part.width, part.height);
        let is_cropped = part != kind.whole();
        let cropped = if is_cropped { rgb(size) } else { caps.clone() };
        let has_borders = with_borders(size, self.size) != size;
        let fitted = if has_borders {
            rgb(self.size)
        } else {
            cropped.clone()
        };
        for (filter, caps) in [(&self.cropped, cropped), (&self.fitted, fitted)] {
            if let Some(filter) = filter {
                filter.set_property("caps", caps);
            }
        }
        self.input.set_caps(Some(&caps));
        self.kind = Some((kind, part));
        Ok(())
    }

    fn problem(&self) -> Option<Error> {
        let bus = self.pipeline.bus()?;
        let message = bus.pop_filtered(&[gst::MessageType::Error])?;
        match message.view() {
            gst::MessageView::Error(e) => Some(Error::Failed(e.error().to_string())),
            _ => None,
        }
    }
}

fn set_first(encoder: &gst::Element, names: &[&str], value: u32) -> Result<()> {
    let mut names = names.iter();
    let name = names.find(|name| encoder.find_property(name).is_some());
    let name = name.ok_or_else(|| Error::Failed("missing encoder option".into()))?;
    encoder.set_property_from_str(name, &value.to_string());
    Ok(())
}

fn set_bitrate(encoder: &gst::Element, kbps: u32) -> Result<()> {
    set_first(encoder, &["bitrate"], kbps)
}

impl Backend for Pipeline {
    fn name(&self) -> &str {
        &self.name
    }

    fn encode(&mut self, p: &Picture, fit: Fit, time: Duration, keyframe: bool) -> Result<()> {
        if let Some(e) = self.problem() {
            return Err(e);
        }
        let kind = Kind::of(p);
        let part = match p {
            Picture::Memory(_) => kind.whole(),
            Picture::Gpu(p) => shown(p.part, self.size, fit),
        };
        if self.kind != Some((kind, part)) {
            self.expect(kind, part)
                .map_err(|e| Error::Failed(e.to_string()))?;
        }
        if keyframe {
            self.encoder.send_event(
                gst_video::UpstreamForceKeyUnitEvent::builder()
                    .all_headers(true)
                    .build(),
            );
        }
        let mut buffer = match p {
            Picture::Memory(p) => gst::Buffer::from_slice(p.data.clone()),
            Picture::Gpu(p) => wrap(p).map_err(Error::Failed)?,
        };
        if let Some(b) = buffer.get_mut() {
            b.set_pts(gst::ClockTime::try_from(time).ok());
            if part != kind.whole() {
                let rectangle = (part.x, part.y, part.width, part.height);
                gst_video::VideoCropMeta::add(b, rectangle);
            }
        }
        self.input.push_buffer(buffer).map(|_| ()).map_err(|e| {
            self.problem()
                .unwrap_or_else(|| Error::Failed(e.to_string()))
        })
    }

    fn set_bitrate(&mut self, kbps: u32) -> Result<()> {
        set_bitrate(&self.encoder, kbps)
    }

    fn gpu(&self) -> Option<Gpu> {
        let layouts = self.layouts.clone();
        (!layouts.is_empty()).then_some(Gpu { layouts })
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Frame;
    use std::sync::mpsc;

    fn decode(h264: Vec<u8>) -> gst::Sample {
        let text = "appsrc name=in caps=video/x-h264,stream-format=byte-stream,alignment=au \
                    ! h264parse ! vah264dec ! vapostproc ! video/x-raw,format=NV12 \
                    ! appsink name=out sync=false";
        let pipeline = gst::parse::launch(text).unwrap();
        let pipeline = pipeline.downcast::<gst::Pipeline>().unwrap();
        let part = |name| pipeline.by_name(name).unwrap();
        let input = part("in").downcast::<gst_app::AppSrc>().unwrap();
        let output = part("out").downcast::<gst_app::AppSink>().unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        input.push_buffer(gst::Buffer::from_slice(h264)).unwrap();
        input.end_of_stream().unwrap();
        let sample = output.pull_sample().unwrap();
        pipeline.set_state(gst::State::Null).unwrap();
        sample
    }

    const STEPS: usize = 32;

    fn greys(width: usize, height: usize) -> Vec<u8> {
        let row = (0..width).flat_map(|x| [(x * STEPS / width * 8) as u8; 4]);
        row.collect::<Vec<u8>>().repeat(height)
    }

    fn check(h264: Vec<u8>, picture: std::ops::Range<usize>) {
        let sample = decode(h264);
        let info = gst_video::VideoInfo::from_caps(sample.caps().unwrap()).unwrap();
        let data = sample.buffer().unwrap().map_readable().unwrap();
        let middle = info.height() as usize / 2;
        let luma = &data[info.stride()[0] as usize * middle..];
        let colour = &data[info.offset()[1] + info.stride()[1] as usize * (middle / 2)..];
        let step = picture.len() / STEPS;
        for n in 0..STEPS {
            let wanted = 16 + (n * 8 * 219 + 127) / 255;
            let got = luma[picture.start + n * step + step / 2] as usize;
            assert!(got.abs_diff(wanted) <= 2, "{n}: {got} instead of {wanted}");
        }
        for x in (0..info.width() as usize).filter(|x| !picture.contains(x)) {
            let is_edge = x.abs_diff(picture.start).min(x.abs_diff(picture.end)) < 16;
            let black = luma[x].abs_diff(16) <= 1 && colour[x].abs_diff(128) <= 1;
            assert!(black || is_edge, "{x}: {} {}", luma[x], colour[x]);
        }
    }

    fn settings(width: u32, height: u32) -> Settings {
        Settings {
            width,
            height,
            fps: 30,
            bitrate_kbps: 20_000,
            keyframe_every: 300,
        }
    }

    fn in_graphics_memory(
        layout: Layout,
        (width, height): (u32, u32),
        owner: impl Send + Sync + 'static,
    ) -> GpuPicture {
        let memory = Kind::Memory(width, height, Format::Bgra).caps().unwrap();
        let text = format!(
            "appsrc name=in format=time caps=\"{memory}\" ! vapostproc \
             ! video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format={} ! appsink name=out",
            gst_video::dma_drm_fourcc_to_string(layout.fourcc, layout.modifier)
        );
        let pipeline = gst::parse::launch(&text).unwrap();
        let pipeline = pipeline.downcast::<gst::Pipeline>().unwrap();
        let part = |name| pipeline.by_name(name).unwrap();
        let input = part("in").downcast::<gst_app::AppSrc>().unwrap();
        let output = part("out").downcast::<gst_app::AppSink>().unwrap();
        let callbacks = gst_app::AppSinkCallbacks::builder();
        let callbacks = callbacks.propose_allocation(|_, query| {
            query.add_allocation_meta::<gst_video::VideoMeta>(None);
            true
        });
        output.set_callbacks(callbacks.build());
        pipeline.set_state(gst::State::Playing).unwrap();
        let pixels = greys(width as usize, height as usize);
        let mut buffer = gst::Buffer::from_slice(pixels);
        buffer.make_mut().set_pts(gst::ClockTime::ZERO);
        input.push_buffer(buffer).unwrap();
        let sample = output.pull_sample().unwrap();
        let buffer = sample.buffer().unwrap();
        let meta = buffer.meta::<gst_video::VideoMeta>().unwrap();
        let file = buffer.peek_memory(0);
        let file = file.downcast_memory_ref::<gst_allocators::DmaBufMemory>();
        let plane = underplay_gpu::Plane {
            file: duplicate(file.unwrap().fd()),
            offset: meta.offset()[0],
            stride: meta.stride()[0],
        };
        let memory = underplay_gpu::Memory {
            layout,
            planes: vec![plane],
        };
        let owner = (sample.clone(), owner);
        pipeline.set_state(gst::State::Null).unwrap();
        GpuPicture::new(memory, (width, height), std::time::Instant::now(), owner)
    }

    #[allow(unsafe_code)]
    fn duplicate(file: std::os::fd::RawFd) -> std::os::fd::OwnedFd {
        let file = unsafe { std::os::fd::BorrowedFd::borrow_raw(file) };
        file.try_clone_to_owned().unwrap()
    }

    fn encode(
        encoder: &mut dyn Backend,
        encoded: &mpsc::Receiver<(Vec<u8>, Duration)>,
        p: &Picture,
        fit: Fit,
        at: u64,
    ) -> Vec<u8> {
        encoder
            .encode(p, fit, Duration::from_millis(at), true)
            .unwrap();
        encoded.recv_timeout(Duration::from_secs(5)).unwrap().0
    }

    #[test]
    #[ignore]
    fn keeps_the_brightness_on_real_hardware() {
        let _hardware = crate::hardware();
        let (output, encoded) = mpsc::channel();
        let mut encoder = open(&settings(1280, 720), None, output).unwrap();
        let pixels = greys(1280, 720);
        let picture =
            Frame::new(&pixels, 1280, 720, Format::Bgra).to_picture((1280, 720), Fit::Whole);
        let h264 = encode(encoder.as_mut(), &encoded, &picture.unwrap(), Fit::Whole, 0);
        check(h264, 0..1280);
    }

    #[test]
    #[ignore]
    fn encodes_graphics_memory_on_real_hardware() {
        let _hardware = crate::hardware();
        let (output, encoded) = mpsc::channel();
        let mut encoder = open(&settings(1280, 720), None, output).unwrap();
        let Some(gpu) = encoder.gpu() else {
            return println!("{} does not read graphics memory", encoder.name());
        };
        let in_use = Arc::new(());
        let mut at = 0;
        for layout in gpu.layouts {
            for (size, shown) in [
                ((1280, 720), 0..1280),
                ((960, 720), 160..1120),
                ((1280, 720), 0..1280),
            ] {
                let picture = in_graphics_memory(layout, size, in_use.clone());
                let picture = Picture::gpu(picture).unwrap();
                at += 33;
                check(
                    encode(encoder.as_mut(), &encoded, &picture, Fit::Whole, at),
                    shown,
                );
            }
        }
        for (fit, size) in [(Fit::Whole, (640, 360)), (Fit::Fill, (640, 400))] {
            let layout = encoder.gpu().unwrap().layouts[0];
            let mut picture = in_graphics_memory(layout, (1280, 720), in_use.clone());
            let steps = 16;
            picture.part = Part {
                x: 1280 / STEPS as u32 * 8,
                y: 100,
                width: size.0,
                height: size.1,
            };
            at += 33;
            let picture = Picture::gpu(picture).unwrap();
            let h264 = encode(encoder.as_mut(), &encoded, &picture, fit, at);
            let sample = decode(h264);
            let info = gst_video::VideoInfo::from_caps(sample.caps().unwrap()).unwrap();
            let data = sample.buffer().unwrap().map_readable().unwrap();
            let luma = &data[info.stride()[0] as usize * 360..];
            for n in 0..steps {
                let wanted = 16 + ((n + 8) * 8 * 219 + 127) / 255;
                let got = luma[n * 80 + 40] as usize;
                assert!(
                    got.abs_diff(wanted) <= 2,
                    "{fit:?} {n}: {got} instead of {wanted}"
                );
            }
        }
        drop(encoder);
        assert_eq!(Arc::strong_count(&in_use), 1);
    }

    #[test]
    fn scaler_matches_the_encoder_device() {
        assert!(chain("vah264enc").unwrap().0.starts_with("vapostproc "));
        let second = chain("varenderD129h264enc").unwrap().0;
        assert!(second.starts_with("varenderD129postproc "));
        assert!(chain("vah264lpenc").is_some());
        assert!(chain("nvh264enc").is_some());
        for other in ["openh264enc", "x264enc", "vah265enc", "vp8enc"] {
            assert!(chain(other).is_none(), "{other}");
        }
    }
}
