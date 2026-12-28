// Driver behaviour:
// - NVIDIA accepts the rate control only before the media types, others only after.
// - Intel accepts a new bitrate while encoding and ignores it, but reports the option as not
//   modifiable. The encoder is then drained and configured again.
// - `IMFActivate::ActivateObject` returns the same object until `ShutdownObject`.

use std::mem::ManuallyDrop;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows::core::{implement, Interface, Ref, Result, GUID, PWSTR};
use windows::Win32::Foundation::{E_NOTIMPL, S_OK};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows_core::IUnknownImpl;

use super::gpu::{some, Device, Gpu};
use super::{pointer, video_type};
use crate::encoder::{lock, Output, Settings};
use crate::Error;

const STALLED: Duration = Duration::from_millis(500);
const DRAIN: Duration = Duration::from_secs(1);
const MIN_OUTPUT_BUFFER: u32 = 1 << 20;
const PROFILES: [u32; 2] = [
    eAVEncH264VProfile_High.0 as u32,
    eAVEncH264VProfile_Main.0 as u32,
];
const NAL_IDR: u8 = 5;
const NAL_SPS: u8 = 7;

pub(super) fn encoders(gpu: &Gpu) -> Result<Vec<(IMFActivate, String)>> {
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
        let luid =
            std::slice::from_raw_parts((&raw const gpu.luid).cast::<u8>(), size_of_val(&gpu.luid));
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

#[derive(Default)]
struct State {
    inputs: u32,
    failed: Option<String>,
    drained: bool,
    closing: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    output: Mutex<Option<Output>>,
}

pub(super) struct Transform {
    activation: IMFActivate,
    transform: IMFTransform,
    codec: ICodecAPI,
    shared: Arc<Shared>,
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
            let shared = Arc::new(Shared {
                output: Mutex::new(Some(output)),
                ..Shared::default()
            });
            let events: IMFMediaEventGenerator = transform.cast()?;
            let callback: IMFAsyncCallback = Events {
                transform: transform.clone(),
                events: events.clone(),
                shared: shared.clone(),
            }
            .into();
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            events.BeginGetEvent(&callback, None)?;
            Ok(Transform {
                activation: encoder.clone(),
                transform,
                codec,
                shared,
                settings: settings.clone(),
            })
        }
    }

    pub(super) fn wait_for_input(&self) -> crate::Result<()> {
        let wait = |s: &mut State| s.inputs == 0 && s.failed.is_none();
        let state = lock(&self.shared.state);
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, STALLED, wait)
            .unwrap_or_else(|e| e.into_inner());
        match &state.failed {
            Some(why) => Err(Error::Failed(why.clone())),
            None if state.inputs == 0 => Err(Error::Failed("no response".into())),
            None => Ok(()),
        }
    }

    pub(super) fn encode(&self, sample: &IMFSample, time: Duration, keyframe: bool) -> Result<()> {
        unsafe {
            if keyframe {
                set(&self.codec, &CODECAPI_AVEncVideoForceKeyFrame, 1u32);
            }
            sample.SetSampleTime((time.as_nanos() / 100) as i64)?;
            sample.SetSampleDuration(10_000_000 / i64::from(self.settings.fps))?;
            let mut state = lock(&self.shared.state);
            state.inputs = state.inputs.saturating_sub(1);
            drop(state);
            self.transform.ProcessInput(0, sample, 0)
        }
    }

    pub(super) fn set_bitrate(&mut self, kbps: u32) {
        self.settings.bitrate_kbps = kbps;
        let bitrate = &CODECAPI_AVEncCommonMeanBitRate;
        let result = unsafe {
            if self.codec.IsModifiable(bitrate) == S_OK {
                set(&self.codec, bitrate, kbps * 1000);
                return;
            }
            self.drain();
            set_formats(&self.transform, &self.codec, &self.settings).and_then(|()| {
                self.transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
            })
        };
        if let Err(e) = result {
            lock(&self.shared.state).failed = Some(e.to_string());
        }
    }

    fn drain(&self) {
        lock(&self.shared.state).drained = false;
        unsafe {
            let transform = &self.transform;
            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
        }
        let wait = |s: &mut State| !s.drained && s.failed.is_none();
        let state = lock(&self.shared.state);
        let (mut state, timeout) = self
            .shared
            .changed
            .wait_timeout_while(state, DRAIN, wait)
            .unwrap_or_else(|e| e.into_inner());
        if timeout.timed_out() {
            state.failed = Some("did not finish its frames".into());
        }
    }
}

impl Drop for Transform {
    fn drop(&mut self) {
        lock(&self.shared.state).closing = true;
        self.drain();
        *lock(&self.shared.output) = None;
        let _ = unsafe { self.activation.ShutdownObject() };
    }
}

fn set(codec: &ICodecAPI, key: &GUID, value: impl Into<VARIANT>) {
    if let Err(e) = unsafe { codec.SetValue(key, &value.into()) } {
        debug!("encoder option {key:?} refused: {e}");
    }
}

fn configure(codec: &ICodecAPI, settings: &Settings) {
    let cbr = eAVEncCommonRateControlMode_CBR.0 as u32;
    set(codec, &CODECAPI_AVLowLatencyMode, true);
    set(codec, &CODECAPI_AVEncCommonRateControlMode, cbr);
    let bitrate = settings.bitrate_kbps * 1000;
    set(codec, &CODECAPI_AVEncCommonMeanBitRate, bitrate);
    set(codec, &CODECAPI_AVEncMPVGOPSize, settings.keyframe_every);
    set(codec, &CODECAPI_AVEncMPVDefaultBPictureCount, 0u32);
}

unsafe fn set_formats(
    transform: &IMFTransform,
    codec: &ICodecAPI,
    settings: &Settings,
) -> Result<()> {
    configure(codec, settings);
    set_output_type(transform, settings)?;
    transform.SetInputType(0, &video_type(&MFVideoFormat_NV12, settings)?, 0)?;
    configure(codec, settings);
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
    shared: Arc<Shared>,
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
                .and_then(|()| {
                    let state = lock(&self.shared.state);
                    if state.drained && state.closing {
                        return Ok(());
                    }
                    let callback: IMFAsyncCallback = self.to_interface();
                    self.events.BeginGetEvent(&callback, None)
                })
        };
        if let Err(e) = result {
            lock(&self.shared.state).failed = Some(e.to_string());
        }
        self.shared.changed.notify_all();
        Ok(())
    }
}

impl Events {
    unsafe fn handle(&self, event: &IMFMediaEvent) -> Result<()> {
        event.GetStatus()?.ok()?;
        let kind = MF_EVENT_TYPE(event.GetType()? as i32);
        if kind == METransformHaveOutput {
            return self.take_output();
        }
        let mut state = lock(&self.shared.state);
        if kind == METransformNeedInput {
            state.inputs += 1;
        } else if kind == METransformDrainComplete {
            state.inputs = 0;
            state.drained = true;
        }
        Ok(())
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
        if let Some(output) = &*lock(&self.shared.output) {
            if needs_header(h264) {
                output(&[&self.header()?, h264].concat(), time);
            } else {
                output(h264, time);
            }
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
