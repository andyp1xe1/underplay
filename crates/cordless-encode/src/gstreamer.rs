//! Linux: hardware encoders through GStreamer. AMD and Intel use VA-API,
//! NVIDIA uses NVENC.
//!
//! The encoder settings follow doubletake
//! (<https://github.com/omarroth/doubletake>, LGPL-3.0-or-later),
//! `internal/airplay/capture.go`.

use std::sync::{mpsc, Arc};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::encoder::{Backend, Output, Settings};
use crate::frame::{Format, Picture};
use crate::{Error, Result};

/// How long an encoder may take for its first picture before the next one
/// is tried.
const PROOF_TIME: Duration = Duration::from_secs(3);

/// Opens the first encoder that really produces video.
pub(crate) fn open(settings: &Settings, output: Output) -> Result<Box<dyn Backend>> {
    gst::init().map_err(|e| Error::NoEncoder(format!("GStreamer: {e}")))?;
    let mut tried = Vec::new();
    for name in candidates() {
        match prove(&name, settings).and_then(|()| Pipeline::new(&name, settings, output.clone())) {
            Ok(p) => return Ok(Box::new(p)),
            Err(e) => {
                debug!("{name}: {e}");
                tried.push(format!("{name}: {e}"));
            }
        }
    }
    Err(Error::NoEncoder(if tried.is_empty() {
        "GStreamer has no encoder for this graphics chip".into()
    } else {
        tried.join("; ")
    }))
}

/// Hardware H.264 encoders we can set up, best first. GStreamer has one per
/// graphics chip (`vah264enc`, `varenderD129h264enc`).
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

/// The elements in front of an encoder (which fit the picture into the
/// output) and its settings.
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
    // Not tried on a real NVIDIA chip yet.
    (encoder.starts_with("nv") && encoder.ends_with("h264enc")).then(|| {
        (
            "videoconvertscale add-borders=false ! video/x-raw".into(),
            NV,
        )
    })
}

/// Checks that `name` really encodes: drivers often list encoders that fail
/// when used.
fn prove(name: &str, settings: &Settings) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let output: Output = Arc::new(move |h264, _| {
        let _ = tx.send(h264.starts_with(&[0, 0, 0, 1]) || h264.starts_with(&[0, 0, 1]));
    });
    let mut p = Pipeline::new(name, settings, output)?;
    let black = Picture::black(settings.width, settings.height);
    for i in 0..3 {
        p.encode(&black, Duration::from_millis(33 * i), i == 0)?;
    }
    match rx.recv_timeout(PROOF_TIME) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::Failed("its output is not H.264".into())),
        Err(_) => Err(p
            .problem()
            .unwrap_or_else(|| Error::Failed("no output".into()))),
    }
}

struct Pipeline {
    name: String,
    pipeline: gst::Pipeline,
    input: gst_app::AppSrc,
    encoder: gst::Element,
    /// Size and format of the pictures going in.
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
            // Drivers and versions differ in what they offer.
            if encoder.find_property(key).is_some() {
                encoder.set_property_from_str(key, value);
            }
        }
        for key in ["key-int-max", "gop-size"] {
            if encoder.find_property(key).is_some() {
                encoder.set_property_from_str(key, &s.keyframe_every.to_string());
            }
        }
        set_bitrate(&encoder, s.bitrate_kbps);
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
                    // Encoders shift the timestamps and say so in the segment.
                    let time = sample
                        .segment()
                        .and_then(|s| s.downcast_ref::<gst::ClockTime>())
                        .and_then(|s| s.to_running_time(buffer.pts()?))
                        .ok_or(gst::FlowError::Error)?;
                    let data = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                    output(&data, time.into());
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

    /// An error GStreamer reported.
    fn problem(&self) -> Option<Error> {
        let bus = self.pipeline.bus()?;
        let message = bus.pop_filtered(&[gst::MessageType::Error])?;
        match message.view() {
            gst::MessageView::Error(e) => Some(Error::Failed(e.error().to_string())),
            _ => None,
        }
    }
}

fn set_bitrate(encoder: &gst::Element, kbps: u32) {
    if encoder.find_property("bitrate").is_some() {
        encoder.set_property_from_str("bitrate", &kbps.to_string());
    }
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
            let info = gst_video::VideoInfo::builder(format, p.width, p.height)
                .build()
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

    fn set_bitrate(&mut self, kbps: u32) {
        set_bitrate(&self.encoder, kbps);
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
    use std::sync::Mutex;

    #[test]
    fn every_graphics_chip_gets_its_own_scaler() {
        assert!(chain("vah264enc").unwrap().0.starts_with("vapostproc "));
        let second = chain("varenderD129h264enc").unwrap().0;
        assert!(second.starts_with("varenderD129postproc "));
        assert!(chain("vah264lpenc").is_some());
        assert!(chain("nvh264enc").is_some());
        for other in ["openh264enc", "x264enc", "vah265enc", "vp8enc"] {
            assert!(chain(other).is_none(), "{other}");
        }
    }

    /// Encodes on this computer's graphics chip and checks the H.264. Needs
    /// one, so it only runs when asked for:
    /// `cargo test -p cordless-encode -- --ignored`. With `CORDLESS_DUMP`
    /// set, it writes the video to that file.
    #[test]
    #[ignore]
    fn encodes_on_real_hardware() {
        type Encoded = Vec<(Vec<u8>, Duration)>;
        let got: Arc<Mutex<Encoded>> = Arc::default();
        let settings = Settings {
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: 4000,
            keyframe_every: 300,
        };
        let out = got.clone();
        let output: Output = Arc::new(move |d, t| out.lock().unwrap().push((d.to_vec(), t)));
        let mut e = open(&settings, output).unwrap();
        println!("{}", e.name());
        for i in 0..60u64 {
            // The size changes half way, and a keyframe is asked for.
            let (w, h) = if i < 30 { (800, 600) } else { (1920, 1080) };
            let red_and_blue: Vec<u8> = (0..w * h)
                .flat_map(|n| {
                    if n % w < w / 2 {
                        [0, 0, 200, 0]
                    } else {
                        [200, 0, 0, 0]
                    }
                })
                .collect();
            let p = crate::Frame::new(&red_and_blue, w, h, Format::Bgra)
                .to_picture((1280, 720))
                .unwrap();
            e.encode(&p, Duration::from_millis(33 * i), i == 0 || i == 45)
                .unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(300));
        drop(e);
        let got = got.lock().unwrap();
        if let Some(file) = std::env::var_os("CORDLESS_DUMP") {
            let video: Vec<u8> = got.iter().flat_map(|g| g.0.clone()).collect();
            std::fs::write(file, video).unwrap();
        }
        let types = |d: &[u8]| -> Vec<u8> {
            d.windows(4)
                .filter(|w| w[..3] == [0, 0, 1])
                .map(|w| w[3] & 0x1f)
                .collect()
        };
        assert_eq!(got.len(), 60);
        assert!(got
            .iter()
            .enumerate()
            .all(|(i, g)| g.1.as_millis() as u64 == 33 * i as u64));
        let keys: Vec<usize> = (0..60).filter(|&i| types(&got[i].0).contains(&5)).collect();
        assert!(keys.contains(&0) && keys.contains(&45), "{keys:?}");
        for k in keys {
            let t = types(&got[k].0);
            assert!(t.contains(&7) && t.contains(&8), "no SPS or PPS: {t:?}");
        }
    }
}
