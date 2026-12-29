// The dialog of Windows shows screens and windows together. It belongs to a window of this process,
// but Explorer draws it, and cancelling the operation or ending the process leaves it open. Our window
// owns only its `ProxyModalWindow`. The dialog is the new `ApplicationFrameWindow` of Explorer; those
// of applications belong to another process.

use std::future::IntoFuture;
use std::pin::pin;
use std::time::Duration;

use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use windows::core::{factory, w, Interface, BOOL, PCWSTR};
use windows::Graphics::Capture::{GraphicsCaptureItem, GraphicsCapturePicker};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetDesktopWindow, GetForegroundWindow, GetWindow, GetWindowThreadProcessId,
    IsWindowVisible, PostMessageW, GW_OWNER, WM_CLOSE,
};

use super::driver::failed;
use crate::{Error, Result};

const PROXY: PCWSTR = w!("ProxyModalWindow");
const FRAME: PCWSTR = w!("ApplicationFrameWindow");
const CLOSE_TRIES: u32 = 20;
const CLOSE_PAUSE: Duration = Duration::from_millis(100);

pub(super) fn monitor(monitor: HMONITOR) -> windows::core::Result<GraphicsCaptureItem> {
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    unsafe { interop.CreateForMonitor(monitor) }
}

pub(super) async fn existing_screen(cancel: &CancellationToken) -> Result<GraphicsCaptureItem> {
    match monitors()[..] {
        [only] => monitor(only).map_err(failed),
        _ => window(cancel).await,
    }
}

pub(super) async fn window(cancel: &CancellationToken) -> Result<GraphicsCaptureItem> {
    let dialog = GraphicsCapturePicker::new().map_err(failed)?;
    let parent: IInitializeWithWindow = dialog.cast().map_err(failed)?;
    let owner = unsafe {
        match GetForegroundWindow() {
            none if none.is_invalid() => GetDesktopWindow(),
            window => window,
        }
    };
    unsafe { parent.Initialize(owner) }.map_err(failed)?;
    let others: Vec<HWND> = windows(FRAME).collect();
    let choice = dialog.PickSingleItemAsync().map_err(failed)?;
    let mut choice = pin!(choice.into_future());
    if let Some(chosen) = cancel.run_until_cancelled(&mut choice).await {
        return chosen.map_err(|e| match e.code().is_ok() {
            true => Error::Cancelled,
            false => failed(e),
        });
    }
    for _ in 0..CLOSE_TRIES {
        close(owner, &others);
        if timeout(CLOSE_PAUSE, &mut choice).await.is_ok() {
            break;
        }
    }
    Err(Error::Cancelled)
}

fn close(owner: HWND, others: &[HWND]) {
    let is_ours = |w: &HWND| unsafe { GetWindow(*w, GW_OWNER) }.is_ok_and(|o| o == owner);
    let Some(proxy) = windows(PROXY).find(is_ours) else {
        return;
    };
    let explorer = process(proxy);
    let is_dialog = |w: &HWND| process(*w) == explorer && !others.contains(w);
    let dialog = windows(FRAME).find(is_dialog);
    if dialog.is_some() {
        let _ = unsafe { PostMessageW(dialog, WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

fn process(window: HWND) -> u32 {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

fn windows(class: PCWSTR) -> impl Iterator<Item = HWND> {
    let next = move |last| unsafe { FindWindowExW(None, last, class, PCWSTR::null()) }.ok();
    std::iter::successors(next(None), move |last| next(Some(*last)))
        .filter(|w| unsafe { IsWindowVisible(*w) }.as_bool())
}

fn monitors() -> Vec<HMONITOR> {
    let mut found = Vec::new();
    let list = LPARAM(&raw mut found as isize);
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), list) };
    found
}

unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    (*(list.0 as *mut Vec<HMONITOR>)).push(monitor);
    true.into()
}
