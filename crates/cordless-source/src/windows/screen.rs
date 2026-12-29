// `Awake` keeps the display on: Windows captures only 3 to 4 pictures per second while it is asleep.
//
// Pictures are COM objects and may outlive the capture and its thread. COM is started once and
// ends with the process.

use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use std::time::Instant;

use cordless_gpu::{Gpu, GpuPicture, Memory};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio_util::sync::CancellationToken;
use windows::core::{factory, Interface};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Graphics::Direct3D11::{ID3D11Texture2D, D3D11_TEXTURE2D_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use super::driver::failed;
use super::virtual_screen::VirtualScreen;
use crate::latest::Latest;
use crate::screen::{Ready, Screen, ScreenOptions};
use crate::{Error, Result};

const FRAMES: i32 = 6;

pub(crate) async fn run(
    screen: Screen,
    options: ScreenOptions,
    cancel: &CancellationToken,
    wanted: UnboundedReceiver<()>,
    output: Sender<GpuPicture>,
    ready: &Ready,
) -> Result<()> {
    let Screen::Virtual { width, height } = screen else {
        let message = "existing screens and windows are not implemented on Windows";
        return Err(Error::Unavailable(message.into()));
    };
    start_com().map_err(failed)?;
    let _awake = Awake::start();
    let added = VirtualScreen::add((width, height), options.fps)?;
    let monitor = cancel.run_until_cancelled(added.monitor()).await;
    let monitor = monitor.ok_or(Error::Cancelled)??;
    let capture = Capture::start(monitor, &options).map_err(failed)?;
    let _ = ready.send(Ok(None));
    let pictures = deliver(capture, &added, wanted, output);
    cancel.run_until_cancelled(pictures).await;
    Ok(())
}

async fn deliver(
    mut capture: Capture,
    added: &VirtualScreen,
    mut wanted: UnboundedReceiver<()>,
    output: Sender<GpuPicture>,
) {
    let mut keep_alive = added.keep_alive_interval();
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
            _ = keep_alive.tick() => {
                added.keep_alive();
                None
            }
        };
        if let Some(picture) = next {
            let _ = output.send(picture);
        }
    }
}

fn start_com() -> windows::core::Result<()> {
    static STARTED: OnceLock<windows::core::Result<()>> = OnceLock::new();
    let start = || unsafe { CoIncrementMTAUsage() }.map(drop);
    STARTED.get_or_init(start).clone()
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
    _screen: GraphicsCaptureItem,
}

impl Capture {
    fn start(monitor: HMONITOR, options: &ScreenOptions) -> windows::core::Result<Capture> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let screen: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(monitor)? };
        let device = device(&options.gpu)?;
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let size = screen.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, format, FRAMES, size)?;
        let (on_arrival, events) = unbounded_channel();
        let on_close = on_arrival.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = on_arrival.send(Event::Arrived);
            Ok(())
        }))?;
        screen.Closed(&TypedEventHandler::new(move |_, _| {
            let _ = on_close.send(Event::Closed);
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&screen)?;
        if let Err(e) = session.SetIsBorderRequired(false) {
            debug!("the captured screen has a border: {e}");
        }
        session.SetIsCursorCaptureEnabled(options.shows_cursor)?;
        session.StartCapture()?;
        Ok(Capture {
            events,
            pool,
            session,
            _screen: screen,
        })
    }

    #[allow(clippy::disallowed_methods)]
    fn newest(&mut self) -> Option<GpuPicture> {
        let frames = std::iter::from_fn(|| self.pool.TryGetNextFrame().ok().map(Frame));
        let newest = frames.last()?;
        match picture(newest, Instant::now()) {
            Ok(picture) => Some(picture),
            Err(e) => {
                warn!("screen capture: {e}");
                None
            }
        }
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

fn picture(frame: Frame, time: Instant) -> windows::core::Result<GpuPicture> {
    let surface: IDirect3DDxgiInterfaceAccess = frame.0.Surface()?.cast()?;
    let mut about = D3D11_TEXTURE2D_DESC::default();
    let texture: ID3D11Texture2D = unsafe {
        let texture: ID3D11Texture2D = surface.GetInterface()?;
        texture.GetDesc(&mut about);
        texture
    };
    let size = (about.Width, about.Height);
    Ok(GpuPicture::new(Memory { texture }, size, time, frame))
}
