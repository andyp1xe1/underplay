use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use tokio::runtime::{Builder, Runtime};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use underplay_gpu::{Gpu, GpuPicture};

use crate::{platform, Error, Result};

/// Source of pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Screen {
    /// Extra screen that exists only for this process. It shows only what the user puts there.
    Virtual {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
    },
    /// Screen chosen by the user. Everything on it is visible, including notifications.
    Existing,
    /// Window chosen by the user. The size of the pictures changes with it.
    Window,
}

/// Options of [`screen`].
#[derive(Debug, Clone)]
pub struct ScreenOptions {
    /// What the encoder reads, e.g. from `Encoder::gpu` of `underplay-encode`.
    pub gpu: Gpu,
    /// Maximum frame rate.
    pub fps: u32,
    /// Includes the mouse pointer in the pictures.
    pub pointer: bool,
    /// [`OpenScreen::remembered`] of an earlier use of the same kind of [`Screen`]. The user is not
    /// asked again if it is still valid.
    pub remembered: Option<String>,
    /// Closes the dialog of [`screen`], or ends the pictures.
    pub cancel: CancellationToken,
}

impl ScreenOptions {
    /// Returns the default options: 60 frames per second, with the mouse pointer.
    pub fn new(gpu: Gpu) -> ScreenOptions {
        ScreenOptions {
            gpu,
            fps: 60,
            pointer: true,
            remembered: None,
            cancel: CancellationToken::new(),
        }
    }
}

/// [`Screen`] in use. Dropping it ends the pictures and removes a virtual screen.
pub struct OpenScreen {
    remembered: Option<String>,
    pointer: watch::Sender<bool>,
    cancel: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl OpenScreen {
    /// Returns the user's permission, to be saved and used in [`ScreenOptions::remembered`]. Each
    /// one can be used once. `None` if the system does not ask for permission.
    pub fn remembered(&self) -> Option<&str> {
        self.remembered.as_deref()
    }

    /// Changes [`ScreenOptions::pointer`]. Does nothing unless [`supported`](crate::supported)
    /// includes [`Capability::LivePointer`](crate::Capability::LivePointer).
    pub fn set_pointer(&self, is_shown: bool) {
        self.pointer.send_replace(is_shown);
    }
}

impl Drop for OpenScreen {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) type Ready = Sender<Result<Option<String>>>;

/// Pictures of a [`Screen`].
///
/// Waits for the next picture; none arrives while nothing changes. Skips to the newest one if the
/// loop is slow. The system has few pictures, so each must be dropped soon. Ends when [`OpenScreen`] is dropped, or when the user or the
/// system ends it.
pub struct Pictures {
    wants: UnboundedSender<()>,
    pictures: mpsc::Receiver<GpuPicture>,
}

impl Iterator for Pictures {
    type Item = GpuPicture;

    fn next(&mut self) -> Option<GpuPicture> {
        self.wants.send(()).ok()?;
        self.pictures.recv().ok()
    }
}

/// Opens a screen.
///
/// Blocks until the user has answered if the system asks. Linux asks for every kind of screen,
/// Windows for a window and, if there are several screens, for an existing one. Its dialog belongs to
/// the window that has the focus.
///
/// # Errors
///
/// - [`Error::Cancelled`](crate::Error::Cancelled) if the user refused or
///   [`ScreenOptions::cancel`] was used.
/// - [`Error::Unavailable`](crate::Error::Unavailable) if the desktop does not support this kind of
///   screen, or its pictures cannot be read by the encoder.
///   On Windows, [`Screen::Virtual`] requires the driver SudoVDA.
#[allow(clippy::disallowed_methods)]
pub fn screen(screen: Screen, options: ScreenOptions) -> Result<(OpenScreen, Pictures)> {
    let cancel = options.cancel.child_token();
    let runtime = runtime()?;
    let (pointer, shows_pointer) = watch::channel(options.pointer);
    let (wants, wanted) = unbounded_channel();
    let (output, pictures) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    let cancelled = cancel.clone();
    let run = move || {
        let run = platform::screen::run(
            screen,
            options,
            &cancelled,
            wanted,
            shows_pointer,
            output,
            &ready,
        );
        if let Err(e) = runtime.block_on(run) {
            debug!("screen: {e}");
            let _ = ready.send(Err(e));
        }
    };
    let thread = std::thread::Builder::new()
        .name("underplay-screen".into())
        .spawn(run)
        .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
    let mut open = OpenScreen {
        remembered: None,
        pointer,
        cancel,
        thread: Some(thread),
    };
    let ended = |_| Err(Error::Failed("the screen thread ended".into()));
    open.remembered = started.recv().unwrap_or_else(ended)?;
    Ok((open, Pictures { wants, pictures }))
}

pub(crate) fn runtime() -> Result<Runtime> {
    let runtime = Builder::new_current_thread().enable_all().build();
    runtime.map_err(|e| Error::Failed(format!("cannot start tokio: {e}")))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    #[ignore]
    fn the_desktop_tells_what_it_supports() {
        assert!(crate::supported()
            .unwrap()
            .contains(&crate::Capability::VirtualScreen));
    }

    #[test]
    #[ignore]
    fn a_cancelled_screen_does_not_ask_the_user() {
        for kind in [Screen::Existing, Screen::Window] {
            let options = ScreenOptions::new(Gpu::default());
            options.cancel.cancel();
            assert_eq!(screen(kind, options).err(), Some(Error::Cancelled));
        }
    }
}
