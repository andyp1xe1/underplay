// Process loopback of WASAPI, set up as in RustPlay. It captures what programs play before the volume
// of the speaker is applied, and goes on when another speaker is selected.
//
// The `PROPVARIANT` of the activation is never dropped: that would free its blob, which is on the
// stack.

use std::mem::{size_of, ManuallyDrop};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_FAIL, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::BLOB;
use windows::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};
use windows::Win32::System::Variant::VT_BLOB;
use windows_core::{implement, Interface, Ref, Result, HRESULT};

use super::driver::{start_com, Event};
use crate::speaker::{Pcm, SAMPLE_RATE};

// Everything except one process is captured. None has this number, so nothing is left out. Windows
// refuses 0.
const NO_PROCESS: u32 = u32::MAX;
const FRAME_BYTES: u16 = 4;
const FLAGS: u32 = AUDCLNT_STREAMFLAGS_LOOPBACK
    | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

pub(super) struct ExistingSpeaker {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    filled: Event,
}

impl ExistingSpeaker {
    pub(super) fn new() -> Result<ExistingSpeaker> {
        start_com()?;
        let client = activate()?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * u32::from(FRAME_BYTES),
            nBlockAlign: FRAME_BYTES,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let filled = Event::automatic()?;
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, FLAGS, 0, 0, &format, None)?;
            client.SetEventHandle(*filled.0)?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(ExistingSpeaker {
                client,
                capture,
                filled,
            })
        }
    }

    pub(super) fn run(self, output: &Sender<Pcm>, stop: &Event) -> Result<()> {
        let events = [*stop.0, *self.filled.0];
        while unsafe { WaitForMultipleObjects(&events, false, INFINITE) } != WAIT_OBJECT_0 {
            if let Some(sound) = self.read()? {
                let _ = output.send(sound);
            }
        }
        Ok(())
    }

    #[allow(clippy::disallowed_methods)]
    fn read(&self) -> Result<Option<Pcm>> {
        let mut samples: Vec<[i16; 2]> = Vec::new();
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let count = frames as usize;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    samples.resize(samples.len() + count, [0; 2]);
                } else {
                    samples.extend_from_slice(std::slice::from_raw_parts(data.cast(), count));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        let length = Duration::from_secs(samples.len() as u64) / SAMPLE_RATE;
        let start = Instant::now().checked_sub(length);
        Ok(start
            .filter(|_| !samples.is_empty())
            .map(|start| (samples, start)))
    }
}

impl Drop for ExistingSpeaker {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(Arc<Event>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _: Ref<'_, IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        self.0.set();
        Ok(())
    }
}

fn activate() -> Result<IAudioClient> {
    let mut parameters = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: NO_PROCESS,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    let variant = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&raw mut parameters).cast(),
                    },
                },
                ..Default::default()
            }),
        },
    });
    let done = Arc::new(Event::new()?);
    let handler: IActivateAudioInterfaceCompletionHandler = Activated(done.clone()).into();
    let (mut result, mut client) = (HRESULT(0), None);
    unsafe {
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*variant),
            &handler,
        )?;
        WaitForMultipleObjects(&[*done.0], false, INFINITE);
        operation.GetActivateResult(&mut result, &mut client)?;
    }
    result.ok()?;
    client.ok_or(E_FAIL)?.cast()
}
