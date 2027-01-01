use std::io::Cursor;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

use pipewire::channel::{channel, Receiver, Sender as Quit};
use pipewire::context::ContextRc;
use pipewire::main_loop::MainLoopRc;
use pipewire::properties::properties;
use pipewire::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{Object, Pod, Value};
use pipewire::spa::sys::{SPA_AUDIO_CHANNEL_FL, SPA_AUDIO_CHANNEL_FR};
use pipewire::spa::utils::{Direction, SpaTypes};
use pipewire::stream::{Stream, StreamBox, StreamFlags, StreamState};
use pipewire::{init, keys};

use crate::speaker::{Pcm, Speaker, SAMPLE_RATE};
use crate::{Error, Result};

type Ready = Sender<Result<()>>;

pub(crate) struct OpenSpeaker {
    quit: Quit<()>,
    thread: Option<JoinHandle<()>>,
}

impl OpenSpeaker {
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn new(speaker: Speaker<'_>, output: Sender<Pcm>) -> Result<OpenSpeaker> {
        let (ready, started) = mpsc::channel();
        let (quit, stopped) = channel();
        let name = match speaker {
            Speaker::Virtual(name) => Some(name.to_owned()),
            Speaker::Existing => None,
        };
        let run = move || {
            if let Err(e) = run(name.as_deref(), output, stopped, ready.clone()) {
                let _ = ready.send(Err(Error::Unavailable(format!("PipeWire: {e}"))));
            }
        };
        let thread = std::thread::Builder::new()
            .name("underplay-speaker".into())
            .spawn(run)
            .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
        let open = OpenSpeaker {
            quit,
            thread: Some(thread),
        };
        let ended = |_| Err(Error::Failed("the speaker thread ended".into()));
        started.recv().unwrap_or_else(ended)?;
        Ok(open)
    }
}

pub(crate) fn is_supported() -> bool {
    init();
    let connect = || {
        let main = MainLoopRc::new(None)?;
        ContextRc::new(&main, None)?.connect_rc(None)
    };
    connect().inspect_err(|e| debug!("PipeWire: {e}")).is_ok()
}

impl Drop for OpenSpeaker {
    fn drop(&mut self) {
        let _ = self.quit.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    virtual_name: Option<&str>,
    output: Sender<Pcm>,
    stopped: Receiver<()>,
    ready: Ready,
) -> std::result::Result<(), pipewire::Error> {
    init();
    let main = MainLoopRc::new(None)?;
    let core = ContextRc::new(&main, None)?.connect_rc(None)?;
    let quit = |main: &MainLoopRc| {
        let main = main.clone();
        move || main.quit()
    };
    let on_stop = quit(&main);
    let _stopped = stopped.attach(main.loop_(), move |()| on_stop());
    let on_error = quit(&main);
    let _errors = core
        .add_listener_local()
        .error(move |_, _, _, why| {
            warn!("PipeWire: {why}");
            on_error();
        })
        .register();

    let (properties, flags) = match virtual_name {
        Some(name) => {
            let properties = properties! {
                *keys::MEDIA_CLASS => "Audio/Sink",
                *keys::NODE_NAME => format!("underplay.{name}"),
                *keys::NODE_DESCRIPTION => name,
                *keys::NODE_VIRTUAL => "true",
                "device.icon-name" => "video-display",
                "priority.session" => "0",
            };
            (properties, StreamFlags::empty())
        }
        None => {
            let properties = properties! {
                *keys::MEDIA_TYPE => "Audio",
                *keys::MEDIA_CATEGORY => "Capture",
                *keys::MEDIA_ROLE => "Screen",
                "stream.capture.sink" => "true",
            };
            (properties, StreamFlags::AUTOCONNECT)
        }
    };
    let name = virtual_name.unwrap_or("underplay speaker");
    let stream = StreamBox::new(&core, name, properties)?;
    let on_removal = quit(&main);
    let _stream = stream
        .add_local_listener_with_user_data((ready, output))
        .state_changed(move |_, (ready, _), _, state| match state {
            StreamState::Paused => drop(ready.send(Ok(()))),
            StreamState::Error(e) => {
                let _ = ready.send(Err(Error::Failed(format!("PipeWire: {e}"))));
                on_removal();
            }
            StreamState::Unconnected => on_removal(),
            _ => {}
        })
        .process(|stream, (_, output)| receive(stream, output))
        .register()?;
    let format = format()?;
    let format = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    let flags = flags | StreamFlags::MAP_BUFFERS;
    stream.connect(Direction::Input, None, flags, &mut [format])?;
    main.run();
    Ok(())
}

#[allow(clippy::disallowed_methods)]
fn receive(stream: &Stream, output: &Sender<Pcm>) {
    while let Some(mut buffer) = stream.dequeue_buffer() {
        let now = Instant::now();
        let Some(data) = buffer.datas_mut().first_mut() else {
            continue;
        };
        let start = data.chunk().offset() as usize;
        let end = start + data.chunk().size() as usize;
        let Some(bytes) = data.data().and_then(|bytes| bytes.get(start..end)) else {
            continue;
        };
        let (samples, _) = bytes.as_chunks::<4>();
        let pair = |&[a, b, c, d]: &[u8; 4]| [[a, b], [c, d]].map(i16::from_le_bytes);
        let samples = samples.iter().map(pair).collect();
        let _ = output.send((samples, now));
    }
}

fn format() -> std::result::Result<Vec<u8>, pipewire::Error> {
    let mut audio = AudioInfoRaw::new();
    audio.set_format(AudioFormat::S16LE);
    audio.set_rate(SAMPLE_RATE);
    audio.set_channels(2);
    let mut position = [0; 64];
    position[..2].copy_from_slice(&[SPA_AUDIO_CHANNEL_FL, SPA_AUDIO_CHANNEL_FR]);
    audio.set_position(position);
    let object = Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: audio.into(),
    });
    let (bytes, _) = PodSerializer::serialize(Cursor::new(Vec::new()), &object)
        .map_err(|_| pipewire::Error::CreationFailed)?;
    Ok(bytes.into_inner())
}
