// The PipeWire loop runs inside tokio, on the thread of the screen: tokio waits for its file
// descriptor together with the portal and the cancellation. tokio gets its own duplicate, which
// stays open and unchanged as `AsyncFd::register_with_interest` requires.
//
// A buffer of PipeWire is lent until its picture is dropped. PipeWire removes all buffers when the
// format changes. They must not be returned after that, so they are forgotten.

use std::cell::{Cell, RefCell};
use std::mem::forget;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use ashpd::zbus::{self, Connection};
use pipewire::buffer::Buffer;
use pipewire::context::ContextRc;
use pipewire::loop_::Timeout;
use pipewire::main_loop::MainLoopRc;
use pipewire::properties::properties;
use pipewire::spa::buffer::meta::MetaVideoCrop;
use pipewire::spa::buffer::{ChunkFlags, Data, DataType};
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::video::{VideoFormat, VideoInfoRaw};
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{
    object, property, ChoiceValue, Object, Pod, Property, PropertyFlags, Value,
};
use pipewire::spa::sys::{
    SPA_DATA_DmaBuf, SPA_META_VideoCrop, SPA_PARAM_BUFFERS_buffers, SPA_PARAM_BUFFERS_dataType,
    SPA_PARAM_META_size, SPA_PARAM_META_type,
};
use pipewire::spa::utils::{
    Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Id, Rectangle, SpaTypes,
};
use pipewire::stream::{Stream, StreamBox, StreamFlags, StreamState};
use pipewire::{init, keys};
use tokio::io::unix::AsyncFd;
use tokio::io::Interest;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use underplay_gpu::{GpuPicture, Layout, Memory, Part, Plane};

use super::lent::{Lent, Loan};
use crate::latest::Latest;
use crate::screen::{runtime, Ready, Screen, ScreenOptions};
use crate::{Error, Result};

const NO_SERVICE: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
const BUFFERS: i32 = 8;
const MIN_BUFFERS: i32 = 4;
const MAX_BUFFERS: i32 = 16;

// The encoder does not accept smaller pictures.
const MIN_WINDOW: u32 = 16;

pub(crate) async fn run(
    screen: Screen,
    options: ScreenOptions,
    cancel: &CancellationToken,
    mut wanted: UnboundedReceiver<()>,
    _: watch::Receiver<bool>,
    output: Sender<GpuPicture>,
    ready: &Ready,
) -> Result<()> {
    let kind = match screen {
        Screen::Virtual { .. } => SourceType::VIRTUAL,
        Screen::Existing => SourceType::MONITOR,
        Screen::Window => SourceType::WINDOW,
    };
    let (portal, is_offered) = portal(kind).await?;
    if !is_offered {
        let message = format!("the desktop does not support {screen:?}");
        return Err(Error::Unavailable(message));
    }
    let session = portal.create_session(Default::default()).await;
    let session = session.map_err(portal_error)?;
    let asked = cancel.run_until_cancelled(ask(&portal, &session, kind, &options));
    let result = match asked.await {
        None => Err(Error::Cancelled),
        Some(Err(e)) => Err(e),
        Some(Ok(chosen)) => {
            let mut closed = session.receive_closed().await.map_err(portal_error)?;
            let closed = std::future::poll_fn(move |cx| {
                futures_core::Stream::poll_next(std::pin::Pin::new(&mut closed), cx)
            });
            tokio::select! {
                () = cancel.cancelled() => Ok(()),
                _ = closed => Ok(()),
                result = receive(chosen, screen, &options, &mut wanted, output, ready) => result,
            }
        }
    };
    let _ = session.close().await;
    result
}

async fn portal(kind: SourceType) -> Result<(Screencast, bool)> {
    let bus = Connection::session().await.map_err(bus_error)?;
    let portal = Screencast::with_connection(bus).await;
    let portal = portal.map_err(portal_error)?;
    let kinds = portal.available_source_types().await;
    let is_offered = kinds.map_err(portal_error)?.contains(kind);
    Ok((portal, is_offered))
}

#[allow(clippy::disallowed_methods)]
pub(crate) fn is_virtual_supported() -> Result<bool> {
    let ask = || match runtime().and_then(|runtime| runtime.block_on(portal(SourceType::VIRTUAL))) {
        Ok((_, is_offered)) => Ok(is_offered),
        Err(Error::Unavailable(why)) => {
            debug!("screen: {why}");
            Ok(false)
        }
        Err(error) => Err(error),
    };
    let ended = |_| {
        Err(Error::Failed(
            "the screen capability thread panicked".into(),
        ))
    };
    std::thread::spawn(ask).join().unwrap_or_else(ended)
}

struct Chosen {
    node: u32,
    remembered: Option<String>,
    pipewire: OwnedFd,
}

async fn ask(
    portal: &Screencast,
    session: &Session<Screencast>,
    kind: SourceType,
    options: &ScreenOptions,
) -> Result<Chosen> {
    let cursor = match options.pointer {
        true => CursorMode::EMBEDDED,
        false => CursorMode::HIDDEN,
    };
    let sources = SelectSourcesOptions::default()
        .set_sources(kind)
        .set_cursor_mode(cursor)
        .set_persist_mode(PersistMode::ExplicitlyRevoked)
        .set_restore_token(options.remembered.as_deref());
    let selected = portal.select_sources(session, sources).await;
    selected.map_err(portal_error)?;
    let answer = portal.start(session, None, Default::default()).await;
    let answer = answer.and_then(|answer| answer.response());
    let answer = answer.map_err(portal_error)?;
    let screen = answer.streams().first();
    let screen = screen.ok_or_else(|| Error::Failed("the desktop returned no screen".into()))?;
    let pipewire = portal
        .open_pipe_wire_remote(session, Default::default())
        .await
        .map_err(portal_error)?;
    Ok(Chosen {
        node: screen.pipe_wire_node_id(),
        remembered: answer.restore_token().map(str::to_owned),
        pipewire,
    })
}

fn bus_error(e: zbus::Error) -> Error {
    Error::Unavailable(format!("the desktop's message bus: {e}"))
}

fn portal_error(e: ashpd::Error) -> Error {
    let has_no_portal = match &e {
        ashpd::Error::Zbus(zbus::Error::MethodError(name, ..)) => name.as_str() == NO_SERVICE,
        ashpd::Error::Zbus(zbus::Error::FDO(e)) => {
            matches!(**e, zbus::fdo::Error::ServiceUnknown(_))
        }
        ashpd::Error::PortalNotFound(_) => true,
        _ => false,
    };
    match e {
        _ if has_no_portal => Error::Unavailable("the desktop has no screen sharing portal".into()),
        ashpd::Error::Response(ResponseError::Cancelled) => Error::Cancelled,
        e => Error::Failed(format!("screen sharing portal: {e}")),
    }
}

fn pipewire_error(e: impl std::fmt::Display) -> Error {
    Error::Failed(format!("PipeWire: {e}"))
}

async fn receive(
    chosen: Chosen,
    screen: Screen,
    options: &ScreenOptions,
    wanted: &mut UnboundedReceiver<()>,
    output: Sender<GpuPicture>,
    ready: &Ready,
) -> Result<()> {
    init();
    let main = MainLoopRc::new(None).map_err(pipewire_error)?;
    let context = ContextRc::new(&main, None).map_err(pipewire_error)?;
    let core = context.connect_fd_rc(chosen.pipewire, None);
    let core = core.map_err(pipewire_error)?;
    let properties = properties! {
        *keys::MEDIA_TYPE => "Video",
        *keys::MEDIA_CATEGORY => "Capture",
        *keys::MEDIA_ROLE => "Screen",
    };
    let stream = StreamBox::new(&core, "underplay screen", properties).map_err(pipewire_error)?;
    let state = Rc::new(State::default());
    let (on_state, on_format, on_removal) = (state.clone(), state.clone(), state.clone());
    let _listener = stream
        .add_local_listener::<()>()
        .state_changed(move |_, _, _, new| match new {
            StreamState::Error(e) => *on_state.error.borrow_mut() = Some(e),
            StreamState::Unconnected => on_state.has_ended.set(true),
            _ => {}
        })
        .param_changed(move |stream, _, id, param| {
            if let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) {
                let mut format = VideoInfoRaw::new();
                if format.parse(param).is_ok() {
                    *on_format.format.borrow_mut() = Some(format);
                    request_buffers(stream);
                }
            }
        })
        .remove_buffer(move |_, _, _| on_removal.buffers_are_gone.set(true))
        .register()
        .map_err(pipewire_error)?;
    let formats = options.gpu.layouts.iter();
    let formats = formats.filter_map(|layout| format(screen, options.fps, *layout));
    let formats: Vec<_> = formats.map(serialize).collect::<Result<_>>()?;
    let mut formats: Vec<_> = formats.iter().filter_map(|f| Pod::from_bytes(f)).collect();
    let flags = StreamFlags::AUTOCONNECT;
    let connected = stream.connect(Direction::Input, Some(chosen.node), flags, &mut formats);
    connected.map_err(pipewire_error)?;

    let events = events(main.loop_().fd()).map_err(pipewire_error)?;
    let (mut lent, mut returned) = Lent::new();
    let mut latest = Latest::default();
    let mut remembered = Some(chosen.remembered);
    loop {
        while main.loop_().iterate(Timeout::Finite(Duration::ZERO)) > 0 {}
        if state.buffers_are_gone.take() {
            lent.take_all().for_each(forget);
            latest.take().into_iter().for_each(forget);
        }
        if let Some(e) = state.error.take() {
            let message = format!("the encoder cannot read the desktop's pictures: {e}");
            return Err(Error::Unavailable(message));
        }
        if state.has_ended.get() {
            return Ok(());
        }
        let format = *state.format.borrow();
        if let Some(remembered) = remembered.take_if(|_| format.is_some()) {
            let _ = ready.send(Ok(remembered));
        }
        let mut next = newest_picture(&stream).and_then(|picture| latest.put(picture));
        if next.is_none() {
            next = tokio::select! {
                want = wanted.recv() => match want {
                    None => return Ok(()),
                    Some(()) => latest.want(),
                },
                id = returned.recv() => {
                    id.and_then(|id| lent.take_back(id));
                    None
                }
                ready = events.readable() => {
                    ready.map_err(pipewire_error)?.clear_ready();
                    None
                }
            };
        }
        if let Some(((mut buffer, time), format)) = next.zip(format) {
            if let Some(memory) = memory(&mut buffer, &format) {
                let size = (format.size().width, format.size().height);
                let part = window(&buffer, size);
                let loan: Loan = lent.lend(buffer);
                let mut picture = GpuPicture::new(memory, size, time, loan);
                picture.part = part.unwrap_or(picture.part);
                let _ = output.send(picture);
            }
        }
    }
}

#[derive(Default)]
struct State {
    format: RefCell<Option<VideoInfoRaw>>,
    buffers_are_gone: Cell<bool>,
    has_ended: Cell<bool>,
    error: RefCell<Option<String>>,
}

#[allow(unsafe_code)]
fn events(pipewire: BorrowedFd<'_>) -> std::io::Result<AsyncFd<OwnedFd>> {
    let own = pipewire.try_clone_to_owned()?;
    Ok(unsafe { AsyncFd::register_with_interest(own, Interest::READABLE) }?)
}

fn with_picture(mut update: Buffer<'_>) -> Option<Buffer<'_>> {
    let chunk = update.datas_mut().first_mut()?.chunk();
    let has_picture = chunk.size() > 0 && !chunk.flags().contains(ChunkFlags::CORRUPTED);
    has_picture.then_some(update)
}

#[allow(clippy::disallowed_methods)]
fn newest_picture(stream: &Stream) -> Option<(Buffer<'_>, Instant)> {
    let updates = std::iter::from_fn(|| stream.dequeue_buffer());
    let newest = updates.filter_map(with_picture).last()?;
    Some((newest, Instant::now()))
}

fn memory(buffer: &mut Buffer<'_>, format: &VideoInfoRaw) -> Option<Memory> {
    let layout = Layout {
        fourcc: FORMATS.iter().find(|f| f.1 == format.format())?.0,
        modifier: format.modifier(),
    };
    let planes = buffer.datas_mut().iter().map(plane);
    let planes = planes.collect::<Option<_>>()?;
    Some(Memory { layout, planes })
}

fn window(buffer: &Buffer<'_>, (width, height): (u32, u32)) -> Option<Part> {
    let crop = buffer.find_meta::<MetaVideoCrop>()?.meta_region();
    let (from, size) = (crop.position(), crop.size());
    let (x, y) = (from.x.max(0) as u32, from.y.max(0) as u32);
    let part = Part {
        x,
        y,
        width: size.width.min(width.checked_sub(x)?),
        height: size.height.min(height.checked_sub(y)?),
    };
    (part.width >= MIN_WINDOW && part.height >= MIN_WINDOW).then_some(part)
}

#[allow(unsafe_code)]
fn plane(data: &Data) -> Option<Plane> {
    if data.type_() != DataType::DmaBuf {
        return None;
    }
    let file = unsafe { BorrowedFd::borrow_raw(data.fd() as _) };
    Some(Plane {
        file: file.try_clone_to_owned().ok()?,
        offset: data.chunk().offset() as usize,
        stride: data.chunk().stride(),
    })
}

const FORMATS: [(u32, VideoFormat); 4] = [
    (u32::from_le_bytes(*b"XR24"), VideoFormat::BGRx),
    (u32::from_le_bytes(*b"AR24"), VideoFormat::BGRA),
    (u32::from_le_bytes(*b"XB24"), VideoFormat::RGBx),
    (u32::from_le_bytes(*b"AB24"), VideoFormat::RGBA),
];

fn format(screen: Screen, fps: u32, layout: Layout) -> Option<Object> {
    let square = |side| Rectangle {
        width: side,
        height: side,
    };
    let (least, usual, most_pixels) = match screen {
        Screen::Virtual { width, height } => {
            let size = Rectangle { width, height };
            (size, size, size)
        }
        _ => (square(1), square(1080), square(16_384)),
    };
    let per_second = |num| Fraction { num, denom: 1 };
    let (any, most) = (per_second(0), per_second(fps.max(1)));
    let pixels = FORMATS.iter().find(|f| f.0 == layout.fourcc)?.1;
    let mut format = object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(FormatProperties::VideoFormat, Id, pixels),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            usual,
            least,
            most_pixels
        ),
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            most,
            any,
            most
        ),
    );
    format.properties.push(Property {
        key: FormatProperties::VideoModifier.as_raw(),
        flags: PropertyFlags::MANDATORY,
        value: Value::Long(layout.modifier as i64),
    });
    Some(format)
}

fn request_buffers(stream: &Stream) {
    let property = |key, choice| Property {
        key,
        flags: PropertyFlags::empty(),
        value: Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), choice))),
    };
    let graphics_memory = ChoiceEnum::Flags {
        default: 1 << SPA_DATA_DmaBuf,
        flags: Vec::new(),
    };
    let count = ChoiceEnum::Range {
        default: BUFFERS,
        min: MIN_BUFFERS,
        max: MAX_BUFFERS,
    };
    let buffers = serialize(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            property(SPA_PARAM_BUFFERS_dataType, graphics_memory),
            property(SPA_PARAM_BUFFERS_buffers, count),
        ],
    });
    let single = |key, value| Property {
        key,
        flags: PropertyFlags::empty(),
        value,
    };
    let crop = serialize(Object {
        type_: SpaTypes::ObjectParamMeta.as_raw(),
        id: ParamType::Meta.as_raw(),
        properties: vec![
            single(SPA_PARAM_META_type, Value::Id(Id(SPA_META_VideoCrop))),
            single(
                SPA_PARAM_META_size,
                Value::Int(size_of::<MetaVideoCrop>() as i32),
            ),
        ],
    });
    let requests = [buffers, crop].into_iter().flatten().collect::<Vec<_>>();
    let mut requests: Vec<_> = requests.iter().filter_map(|r| Pod::from_bytes(r)).collect();
    if let Err(e) = stream.update_params(&mut requests) {
        warn!("PipeWire: {e}");
    }
}

fn serialize(object: Object) -> Result<Vec<u8>> {
    let output = std::io::Cursor::new(Vec::new());
    let (bytes, _) = PodSerializer::serialize(output, &Value::Object(object))
        .map_err(|_| pipewire_error("cannot describe the format"))?;
    Ok(bytes.into_inner())
}
