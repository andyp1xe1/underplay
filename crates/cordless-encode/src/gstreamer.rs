// Encoder settings follow doubletake `internal/airplay/capture.go` (LGPL-3.0-or-later).

use std::str::FromStr;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::encoder::{prove, Backend, Output, Settings};
use crate::frame::{Format, Picture};
use crate::{Error, Result};

// Full-range RGB with BT.709 transfer and primaries. With GStreamer's default, sRGB transfer,
// VA-API converts to the BT.709 one and brightens dark colours.
const RGB: &str = "1:1:5:1";

pub(crate) fn open(settings: &Settings, output: Output) -> Result<Box<dyn Backend>> {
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
        return Some((format!("{scaler} ! video/x-raw(memory:VAMemory)"), VA));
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
    caps: Option<(u32, u32, Format)>,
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
        let p = Pipeline {
            name: name.to_owned(),
            pipeline,
            input,
            encoder,
            caps: None,
        };
        p.pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| p.problem().unwrap_or_else(|| failed(e.to_string())))?;
        Ok(p)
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

    fn encode(&mut self, p: &Picture, time: Duration, keyframe: bool) -> Result<()> {
        if let Some(e) = self.problem() {
            return Err(e);
        }
        let kind = (p.width, p.height, p.format);
        if self.caps != Some(kind) {
            let format = match p.format {
                Format::Bgra => gst_video::VideoFormat::Bgrx,
                Format::Rgba => gst_video::VideoFormat::Rgbx,
            };
            let info = gst_video::VideoColorimetry::from_str(RGB)
                .and_then(|colours| {
                    gst_video::VideoInfo::builder(format, p.width, p.height)
                        .colorimetry(&colours)
                        .build()
                })
                .and_then(|i| i.to_caps())
                .map_err(|e| Error::Failed(e.to_string()))?;
            self.input.set_caps(Some(&info));
            self.caps = Some(kind);
        }
        if keyframe {
            self.encoder.send_event(
                gst_video::UpstreamForceKeyUnitEvent::builder()
                    .all_headers(true)
                    .build(),
            );
        }
        let mut buffer = gst::Buffer::from_slice(p.data.clone());
        if let Some(b) = buffer.get_mut() {
            b.set_pts(gst::ClockTime::try_from(time).ok());
        }
        self.input.push_buffer(buffer).map(|_| ()).map_err(|e| {
            self.problem()
                .unwrap_or_else(|| Error::Failed(e.to_string()))
        })
    }

    fn set_bitrate(&mut self, kbps: u32) -> Result<()> {
        set_bitrate(&self.encoder, kbps)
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

    #[test]
    #[ignore]
    fn keeps_the_brightness_on_real_hardware() {
        const STEPS: usize = 32;
        let (width, height) = (1280, 720);
        let settings = Settings {
            width,
            height,
            fps: 30,
            bitrate_kbps: 20_000,
            keyframe_every: 300,
        };
        let step = width as usize / STEPS;
        let row = (0..width as usize).flat_map(|x| [(x / step * 8) as u8; 4]);
        let greys: Vec<u8> = row.collect::<Vec<u8>>().repeat(height as usize);
        let (output, encoded) = mpsc::channel();
        let mut encoder = open(&settings, output).unwrap();
        let frame = Frame::new(&greys, width, height, Format::Bgra);
        let picture = frame.to_picture((width, height)).unwrap();
        for n in 0..3 {
            let time = Duration::from_millis(33 * n);
            encoder.encode(&picture, time, n == 0).unwrap();
        }
        let sample = decode(encoded.recv_timeout(Duration::from_secs(5)).unwrap().0);
        let info = gst_video::VideoInfo::from_caps(sample.caps().unwrap()).unwrap();
        let data = sample.buffer().unwrap().map_readable().unwrap();
        let line = &data[info.stride()[0] as usize * height as usize / 2..];
        for n in 0..STEPS {
            let wanted = 16 + (n * 8 * 219 + 127) / 255;
            let got = line[n * step + step / 2] as usize;
            assert!(got.abs_diff(wanted) <= 2, "{n}: {got} instead of {wanted}");
        }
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
