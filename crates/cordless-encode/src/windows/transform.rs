// Driver behaviour:
// - NVIDIA accepts the rate control only before the media types, others only after.
// - Intel accepts a new bitrate while encoding and ignores it, but reports the option as not
//   modifiable. The encoder is then drained and configured again.
// - `IMFActivate::ActivateObject` returns the same object until `ShutdownObject`.

use std::mem::ManuallyDrop;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Weak};
use std::time::Duration;

use windows::core::{implement, Interface, Ref, Result, GUID, PWSTR};
use windows::Win32::Foundation::{E_NOTIMPL, S_OK};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows_core::IUnknownImpl;

use super::gpu::{some, Card, Device};
use super::{pointer, video_type};
use crate::encoder::{Output, Settings};
use crate::progress::{Limits, Progress, Signal};
use crate::Error;

const LIMITS: Limits = Limits {
    input: Duration::from_millis(500),
    drain: Duration::from_secs(1),
};
const MIN_OUTPUT_BUFFER: u32 = 1 << 20;
const PROFILES: [u32; 2] = [
    eAVEncH264VProfile_High.0 as u32,
    eAVEncH264VProfile_Main.0 as u32,
];
const NAL_IDR: u8 = 5;
const NAL_SPS: u8 = 7;

pub(super) fn encoders(card: &Card) -> Result<Vec<(IMFActivate, String)>> {
    let kind = |subtype| MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype,
    };
    let (mut list, mut count) = (std::ptr::null_mut(), 0);
    let mut found = Vec::new();
    unsafe {
        let mut only = None;
        MFCreateAttributes(&mut only, 1)?;
        let only = some(only)?;
        let luid = std::slice::from_raw_parts(
            (&raw const card.luid).cast::<u8>(),
            size_of_val(&card.luid),
        );
        only.SetBlob(&MFT_ENUM_ADAPTER_LUID, luid)?;
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&kind(MFVideoFormat_NV12)),
            Some(&kind(MFVideoFormat_H264)),
            &only,
            &mut list,
            &mut count,
        )?;
        for i in 0..count as usize {
            if let Some(encoder) = list.add(i).read() {
                let name = name(&encoder).unwrap_or_else(|_| "unnamed encoder".into());
                found.push((encoder, name));
            }
        }
        CoTaskMemFree(Some(list.cast()));
    }
    Ok(found)
}

unsafe fn name(encoder: &IMFActivate) -> Result<String> {
    let (mut text, mut length) = (PWSTR::null(), 0);
    encoder.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut text, &mut length)?;
    let name = String::from_utf16_lossy(text.as_wide());
    CoTaskMemFree(Some(text.0.cast()));
    Ok(name)
}

pub(super) struct Transform {
    activation: IMFActivate,
    transform: IMFTransform,
    codec: ICodecAPI,
    events: IMFMediaEventGenerator,
    callback: IMFAsyncCallback,
    progress: Progress,
    _output: Arc<Output>,
    settings: Settings,
}

impl Transform {
    pub(super) fn new(
        encoder: &IMFActivate,
        device: &Device,
        settings: &Settings,
        output: Output,
    ) -> Result<Transform> {
        unsafe {
            let transform: IMFTransform = encoder.ActivateObject()?;
            let attributes = transform.GetAttributes()?;
            attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            let manager = pointer(&device.manager);
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager)?;

            let codec: ICodecAPI = transform.cast()?;
            set_formats(&transform, &codec, settings)?;
            let (signals, received) = channel();
            let output = Arc::new(output);
            let events: IMFMediaEventGenerator = transform.cast()?;
            let callback = Events {
                transform: transform.clone(),
                events: events.clone(),
                signals,
                output: Arc::downgrade(&output),
            };
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            let started = Transform {
                activation: encoder.clone(),
                transform,
                codec,
                events,
                callback: callback.into(),
                progress: Progress::new(received, LIMITS),
                _output: output,
                settings: settings.clone(),
            };
            started.start_stream()?;
            Ok(started)
        }
    }

    fn start_stream(&self) -> Result<()> {
        unsafe {
            let transform = &self.transform;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            self.events.BeginGetEvent(&self.callback, None)
        }
    }

    pub(super) fn wait_for_input(&mut self) -> crate::Result<()> {
        self.progress.take_input()
    }

    pub(super) fn request_keyframe(&mut self) -> crate::Result<()> {
        let key = &CODECAPI_AVEncVideoForceKeyFrame;
        match set(&self.codec, key, Value::Number(1)) {
            Ok(()) => Ok(()),
            Err(_) => self.restart(),
        }
    }

    pub(super) fn encode(&self, sample: &IMFSample, time: Duration) -> Result<()> {
        unsafe {
            sample.SetSampleTime((time.as_nanos() / 100) as i64)?;
            sample.SetSampleDuration(10_000_000 / i64::from(self.settings.fps))?;
            self.transform.ProcessInput(0, sample, 0)
        }
    }

    pub(super) fn set_bitrate(&mut self, kbps: u32) -> crate::Result<()> {
        self.settings.bitrate_kbps = kbps;
        let key = &CODECAPI_AVEncCommonMeanBitRate;
        let is_modifiable = unsafe { self.codec.IsModifiable(key) } == S_OK;
        if is_modifiable && set(&self.codec, key, Value::Number(kbps * 1000)).is_ok() {
            return Ok(());
        }
        self.restart()
    }

    fn restart(&mut self) -> crate::Result<()> {
        self.drain()?;
        let result = unsafe {
            set_formats(&self.transform, &self.codec, &self.settings)
                .and_then(|()| self.start_stream())
        };
        result.map_err(|e| {
            self.progress.fail(e.to_string());
            Error::Failed(e.to_string())
        })
    }

    fn drain(&mut self) -> crate::Result<()> {
        let transform = &self.transform;
        self.progress.drain(|| unsafe {
            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
        })
    }
}

impl Drop for Transform {
    fn drop(&mut self) {
        if let Err(e) = self.drain() {
            debug!("closing the encoder: {e}");
        }
        let _ = unsafe { self.activation.ShutdownObject() };
    }
}

enum Value {
    Number(u32),
    Flag(bool),
}

fn set(codec: &ICodecAPI, key: &GUID, value: Value) -> Result<()> {
    let value = match value {
        Value::Number(n) => VARIANT::from(n),
        Value::Flag(b) => VARIANT::from(b),
    };
    unsafe { codec.SetValue(key, &value) }
}

fn refused(codec: &ICodecAPI, settings: &Settings) -> Vec<&'static str> {
    let cbr = eAVEncCommonRateControlMode_CBR.0 as u32;
    let bitrate = settings.bitrate_kbps * 1000;
    let options = [
        ("low latency", CODECAPI_AVLowLatencyMode, Value::Flag(true)),
        (
            "constant bitrate",
            CODECAPI_AVEncCommonRateControlMode,
            Value::Number(cbr),
        ),
        (
            "the bitrate",
            CODECAPI_AVEncCommonMeanBitRate,
            Value::Number(bitrate),
        ),
        (
            "the keyframe interval",
            CODECAPI_AVEncMPVGOPSize,
            Value::Number(settings.keyframe_every),
        ),
        (
            "no B-frames",
            CODECAPI_AVEncMPVDefaultBPictureCount,
            Value::Number(0),
        ),
    ];
    let options = options.into_iter();
    options
        .filter_map(|(name, key, value)| set(codec, &key, value).is_err().then_some(name))
        .collect()
}

unsafe fn set_formats(
    transform: &IMFTransform,
    codec: &ICodecAPI,
    settings: &Settings,
) -> Result<()> {
    let before = refused(codec, settings);
    set_output_type(transform, settings)?;
    transform.SetInputType(0, &video_type(&MFVideoFormat_NV12, settings)?, 0)?;
    for name in refused(codec, settings) {
        if before.contains(&name) {
            warn!("the encoder refused {name}");
        }
    }
    Ok(())
}

unsafe fn set_output_type(transform: &IMFTransform, settings: &Settings) -> Result<()> {
    let mut result = Ok(());
    for profile in PROFILES {
        let h264 = video_type(&MFVideoFormat_H264, settings)?;
        h264.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate_kbps * 1000)?;
        h264.SetUINT32(&MF_MT_MPEG2_PROFILE, profile)?;
        result = transform.SetOutputType(0, &h264, 0);
        if result.is_ok() {
            break;
        }
    }
    result
}

#[implement(IMFAsyncCallback)]
struct Events {
    transform: IMFTransform,
    events: IMFMediaEventGenerator,
    signals: Sender<Signal>,
    output: Weak<Output>,
}

impl IMFAsyncCallback_Impl for Events_Impl {
    fn GetParameters(&self, _: *mut u32, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Invoke(&self, result: Ref<IMFAsyncResult>) -> Result<()> {
        let result = unsafe {
            self.events
                .EndGetEvent(result.as_ref())
                .and_then(|event| self.handle(&event))
                .and_then(|drained| {
                    if drained {
                        return Ok(());
                    }
                    let callback: IMFAsyncCallback = self.to_interface();
                    self.events.BeginGetEvent(&callback, None)
                })
        };
        if let Err(e) = result {
            let _ = self.signals.send(Signal::Failed(e.to_string()));
        }
        Ok(())
    }
}

impl Events {
    unsafe fn handle(&self, event: &IMFMediaEvent) -> Result<bool> {
        event.GetStatus()?.ok()?;
        let kind = MF_EVENT_TYPE(event.GetType()? as i32);
        if kind == METransformHaveOutput {
            self.take_output()?;
        } else if kind == METransformNeedInput {
            let _ = self.signals.send(Signal::InputWanted);
        } else if kind == METransformDrainComplete {
            let _ = self.signals.send(Signal::Drained);
        }
        Ok(kind == METransformDrainComplete)
    }

    unsafe fn take_output(&self) -> Result<()> {
        let info = self.transform.GetOutputStreamInfo(0)?;
        let provides =
            MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
        let mut out = MFT_OUTPUT_DATA_BUFFER::default();
        if info.dwFlags & provides as u32 == 0 {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(MIN_OUTPUT_BUFFER))?)?;
            out.pSample = ManuallyDrop::new(Some(sample));
        }
        let mut status = 0;
        let result = self
            .transform
            .ProcessOutput(0, std::slice::from_mut(&mut out), &mut status);
        let sample = ManuallyDrop::take(&mut out.pSample);
        ManuallyDrop::drop(&mut out.pEvents);
        match (result, sample) {
            (Ok(()), Some(sample)) => self.deliver(&sample),
            (Err(e), _) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let offered = self.transform.GetOutputAvailableType(0, 0)?;
                self.transform.SetOutputType(0, &offered, 0)
            }
            (Err(e), _) if e.code() != MF_E_TRANSFORM_NEED_MORE_INPUT => Err(e),
            _ => Ok(()),
        }
    }

    unsafe fn deliver(&self, sample: &IMFSample) -> Result<()> {
        let time = Duration::from_nanos(sample.GetSampleTime()?.max(0) as u64 * 100);
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let h264 = std::slice::from_raw_parts(data, length as usize);
        if let Some(output) = self.output.upgrade() {
            let mut frame = if needs_header(h264) {
                self.header()?
            } else {
                Vec::new()
            };
            frame.extend_from_slice(h264);
            let _ = output.send((frame, time));
        }
        buffer.Unlock()
    }

    unsafe fn header(&self) -> Result<Vec<u8>> {
        let kind = self.transform.GetOutputCurrentType(0)?;
        let mut header = vec![0; kind.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)? as usize];
        kind.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)?;
        Ok(header)
    }
}

fn needs_header(h264: &[u8]) -> bool {
    h264.windows(4)
        .filter(|w| w.starts_with(&[0, 0, 1]))
        .map(|w| w[3] & 0x1f)
        .find(|&kind| kind == NAL_SPS || (1..=NAL_IDR).contains(&kind))
        == Some(NAL_IDR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_keyframes_without_parameter_sets() {
        assert!(needs_header(&[0, 0, 0, 1, 9, 16, 0, 0, 1, 0x65, 1]));
        assert!(!needs_header(&[
            0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 1, 0, 0, 1, 0x65
        ]));
        assert!(!needs_header(&[0, 0, 0, 1, 0x41, 1, 0, 0, 1, 0x65]));
        assert!(!needs_header(&[]));
    }
}
