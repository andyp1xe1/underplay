// `Awake` keeps the display on: Windows captures only 3 to 4 pictures per second while it is asleep.
//
// Pictures are COM objects and may outlive the capture and its thread. COM is started once and
// ends with the process.

use std::sync::mpsc::Sender;
use std::time::Instant;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use underplay_gpu::{Gpu, GpuPicture, Memory, Part};
use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};

use super::choice;
use super::driver::{failed, start_com};
use super::virtual_screen::VirtualScreen;
use crate::latest::Latest;
use crate::screen::{Ready, Screen, ScreenOptions};
use crate::{Error, Result};

const FRAMES: i32 = 6;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub(crate) async fn run(
    screen: Screen,
    options: ScreenOptions,
    cancel: &CancellationToken,
    wanted: UnboundedReceiver<()>,
    cursor: watch::Receiver<bool>,
    output: Sender<GpuPicture>,
    ready: &Ready,
) -> Result<()> {
    start_com().map_err(failed)?;
    let _awake = Awake::start();
    let added = match screen {
        Screen::Virtual { width, height } => {
            Some(VirtualScreen::add((width, height), options.fps)?)
        }
        _ => None,
    };
    let item = item(screen, added.as_ref(), cancel).await?;
    let capture = Capture::start(item, &options).map_err(failed)?;
    let _ = ready.send(Ok(None));
    let pictures = deliver(capture, wanted, cursor, output);
    match &added {
        Some(added) => tokio::select! {
            () = pictures => {}
            () = added.stay() => {}
            () = cancel.cancelled() => {}
        },
        None => drop(cancel.run_until_cancelled(pictures).await),
    }
    Ok(())
}

async fn item(
    screen: Screen,
    added: Option<&VirtualScreen>,
    cancel: &CancellationToken,
) -> Result<GraphicsCaptureItem> {
    match (screen, added) {
        (_, Some(added)) => {
            let monitor = cancel.run_until_cancelled(added.monitor()).await;
            choice::monitor(monitor.ok_or(Error::Cancelled)??).map_err(failed)
        }
        (Screen::Window, None) => choice::window(cancel).await,
        (_, None) => choice::existing_screen(cancel).await,
    }
}

async fn deliver(
    mut capture: Capture,
    mut wanted: UnboundedReceiver<()>,
    mut cursor: watch::Receiver<bool>,
    output: Sender<GpuPicture>,
) {
    let mut latest = Latest::default();
    loop {
        let next = tokio::select! {
            want = wanted.recv() => match want {
                None => return,
                Some(()) => latest.want(),
            },
            event = capture.events.recv() => match event {
                None | Some(Event::Closed) => return,
                Some(Event::Arrived) => capture.newest().and_then(|picture| latest.put(picture)),
            },
            Ok(()) = cursor.changed() => {
                capture.show_cursor(*cursor.borrow_and_update());
                None
            }
        };
        if let Some(picture) = next {
            let _ = output.send(picture);
        }
    }
}

struct Awake;

impl Awake {
    fn start() -> Awake {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
        }
        Awake
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

enum Event {
    Arrived,
    Closed,
}

struct Capture {
    events: UnboundedReceiver<Event>,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    device: IDirect3DDevice,
    size: SizeInt32,
    _item: GraphicsCaptureItem,
}

impl Capture {
    fn start(item: GraphicsCaptureItem, options: &ScreenOptions) -> windows::core::Result<Capture> {
        let device = device(&options.gpu)?;
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, FORMAT, FRAMES, size)?;
        let (on_arrival, events) = unbounded_channel();
        let on_close = on_arrival.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = on_arrival.send(Event::Arrived);
            Ok(())
        }))?;
        item.Closed(&TypedEventHandler::new(move |_, _| {
            let _ = on_close.send(Event::Closed);
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        if let Err(e) = session.SetIsBorderRequired(false) {
            debug!("the capture has a border: {e}");
        }
        session.SetIsCursorCaptureEnabled(options.shows_cursor)?;
        session.StartCapture()?;
        Ok(Capture {
            events,
            pool,
            session,
            device,
            size,
            _item: item,
        })
    }

    fn show_cursor(&self, is_shown: bool) {
        if let Err(e) = self.session.SetIsCursorCaptureEnabled(is_shown) {
            warn!("screen capture: {e}");
        }
    }

    #[allow(clippy::disallowed_methods)]
    fn newest(&mut self) -> Option<GpuPicture> {
        let frames = std::iter::from_fn(|| self.pool.TryGetNextFrame().ok().map(Frame));
        let newest = frames.last()?;
        match self.picture(newest, Instant::now()) {
            Ok(picture) => Some(picture),
            Err(e) => {
                warn!("screen capture: {e}");
                None
            }
        }
    }

    fn picture(&mut self, frame: Frame, time: Instant) -> windows::core::Result<GpuPicture> {
        let surface: IDirect3DDxgiInterfaceAccess = frame.0.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { surface.GetInterface()? };
        let (full, shown) = (self.size, frame.0.ContentSize()?);
        if shown != full && shown.Width > 0 && shown.Height > 0 {
            self.size = shown;
            self.pool.Recreate(&self.device, FORMAT, FRAMES, shown)?;
        }
        let size = (full.Width as u32, full.Height as u32);
        let part = Part {
            x: 0,
            y: 0,
            width: size.0.min(shown.Width.max(1) as u32),
            height: size.1.min(shown.Height.max(1) as u32),
        };
        let mut picture = GpuPicture::new(Memory { texture }, size, time, frame);
        picture.part = part;
        Ok(picture)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn device(gpu: &Gpu) -> windows::core::Result<IDirect3DDevice> {
    let device: IDXGIDevice = gpu.device.cast()?;
    unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device)?.cast() }
}

struct Frame(Direct3D11CaptureFrame);

impl Drop for Frame {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
