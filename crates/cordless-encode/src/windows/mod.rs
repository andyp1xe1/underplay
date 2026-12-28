// Encoder selection and setup follow RustPlay `media/video/encoder.rs` and Luch `win/mf.rs`
// (GPL-3.0-or-later).
//
// COM and Media Foundation are started and stopped on the same thread, and stopped after their
// objects are released: `Encoder` is not `Send`, and `_runtime` is its last field.

mod convert;
mod gpu;
mod transform;

use std::time::Duration;

use windows::core::{Interface, GUID};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::encoder::{prove, Backend, Output, Settings};
use crate::frame::{Fit, Picture};
use crate::{Error, Gpu, GpuPicture, Result};
use convert::Converter;
use gpu::Card;
use transform::Transform;

pub(crate) fn reads(gpu: &Gpu, picture: &GpuPicture) -> bool {
    let owner = unsafe { picture.memory.texture.GetDevice() };
    owner.is_ok_and(|device| device == gpu.device)
}

pub(crate) fn open(
    settings: &Settings,
    gpu: Option<&Gpu>,
    output: Output,
) -> Result<Box<dyn Backend>> {
    let _runtime = Runtime::start().map_err(|e| Error::NoEncoder(e.to_string()))?;
    let cards = match gpu {
        Some(gpu) => Card::of(gpu).map(|card| vec![card]),
        None => Card::all(),
    };
    let cards = cards.map_err(|e| Error::NoEncoder(e.to_string()))?;
    let mut tried = Vec::new();
    for card in cards {
        let encoders = match transform::encoders(&card) {
            Ok(found) if !found.is_empty() => found,
            Ok(_) => {
                tried.push(format!("{}: no H.264 encoder", card.name));
                continue;
            }
            Err(e) => {
                tried.push(format!("{}: {e}", card.name));
                continue;
            }
        };
        for (encoder, name) in encoders {
            let name = format!("{name}, {}", card.name);
            let start = |output| -> Result<Box<dyn Backend>> {
                Ok(Box::new(Encoder::new(
                    &encoder, &card, &name, settings, output,
                )?))
            };
            match prove(settings, start).and_then(|()| start(output.clone())) {
                Ok(encoder) => return Ok(encoder),
                Err(e) => {
                    debug!("{name}: {e}");
                    tried.push(format!("{name}: {e}"));
                }
            }
        }
    }
    Err(Error::NoEncoder(tried.join("; ")))
}

struct Runtime;

impl Runtime {
    fn start() -> windows::core::Result<Runtime> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            MFStartup(MF_VERSION, MFSTARTUP_LITE).inspect_err(|_| CoUninitialize())?;
        }
        Ok(Runtime)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

struct Encoder {
    name: String,
    gpu: Gpu,
    converter: Converter,
    transform: Transform,
    _runtime: Runtime,
}

impl Encoder {
    fn new(
        encoder: &IMFActivate,
        card: &Card,
        name: &str,
        settings: &Settings,
        output: Output,
    ) -> Result<Encoder> {
        let failed = |step: &'static str| {
            move |e: windows::core::Error| Error::Failed(format!("{step}: {e}"))
        };
        let runtime = Runtime::start().map_err(failed("Media Foundation"))?;
        let device = card.open().map_err(failed("Direct3D 11"))?;
        let transform =
            Transform::new(encoder, &device, settings, output).map_err(failed("encoder setup"))?;
        let converter = Converter::new(&device, settings).map_err(failed("converter setup"))?;
        Ok(Encoder {
            name: name.to_owned(),
            gpu: Gpu {
                device: device.device,
            },
            converter,
            transform,
            _runtime: runtime,
        })
    }
}

impl Backend for Encoder {
    fn name(&self) -> &str {
        &self.name
    }

    fn encode(
        &mut self,
        picture: &Picture,
        fit: Fit,
        time: Duration,
        keyframe: bool,
    ) -> Result<()> {
        if keyframe {
            self.transform.request_keyframe()?;
        }
        self.transform.wait_for_input()?;
        let sample = self
            .converter
            .convert(picture, fit)
            .map_err(|e| Error::Failed(format!("colour conversion: {e}")))?;
        self.transform
            .encode(&sample, time)
            .map_err(|e| Error::Failed(format!("encoding: {e}")))
    }

    fn set_bitrate(&mut self, kbps: u32) -> Result<()> {
        self.transform.set_bitrate(kbps)
    }

    fn gpu(&self) -> Option<Gpu> {
        Some(self.gpu.clone())
    }
}

fn pack(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

fn video_type(subtype: &GUID, settings: &Settings) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(settings.width, settings.height))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(settings.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

fn pointer(object: &impl Interface) -> usize {
    object.as_raw() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn reports_every_encoder() {
        let _hardware = crate::hardware();
        let _runtime = Runtime::start().unwrap();
        let settings = Settings {
            width: 1920,
            height: 1080,
            fps: 30,
            bitrate_kbps: 6000,
            keyframe_every: 15,
        };
        let (output, _encoded) = std::sync::mpsc::channel();
        for card in Card::all().unwrap() {
            println!("{}", card.name);
            for (encoder, name) in transform::encoders(&card).unwrap() {
                let proof = prove(&settings, |output| {
                    Ok(Box::new(Encoder::new(
                        &encoder, &card, &name, &settings, output,
                    )?))
                });
                println!("  {name}: {proof:?}");
            }
        }
        drop(open(&settings, None, output).unwrap());
    }
}
