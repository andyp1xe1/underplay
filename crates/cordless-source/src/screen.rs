use std::sync::mpsc;
use std::time::Instant;

use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::{platform, Result};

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
    /// Maximum frame rate.
    pub fps: u32,
    /// Includes the mouse pointer in the pictures.
    pub shows_cursor: bool,
    /// [`OpenScreen::remembered`] of an earlier use of the same kind of [`Screen`]. The user is not
    /// asked again if it is still valid.
    pub remembered: Option<String>,
    /// Closes the dialog of [`screen`], or ends the pictures.
    pub cancel: CancellationToken,
}

impl Default for ScreenOptions {
    fn default() -> ScreenOptions {
        ScreenOptions {
            fps: 60,
            shows_cursor: true,
            remembered: None,
            cancel: CancellationToken::new(),
        }
    }
}

/// [`Screen`] in use. Dropping it ends the pictures and removes a virtual screen.
pub struct OpenScreen(platform::screen::OpenScreen);

impl OpenScreen {
    /// Returns the user's permission, to be saved and used in [`ScreenOptions::remembered`]. Each
    /// one can be used once.
    pub fn remembered(&self) -> Option<&str> {
        self.0.remembered.as_deref()
    }
}

/// Picture of a screen, 4 bytes per pixel: blue, green, red, unused. Top row first.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// Pixel data.
    pub data: Vec<u8>,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes per row, including padding.
    pub stride: usize,
    /// Time of arrival from the system.
    pub time: Instant,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// Pictures of a [`Screen`].
///
/// Waits for the next picture; none arrives while nothing changes. Skips to the newest one if the
/// loop is slow. Ends when [`OpenScreen`] is dropped, or when the user or the
/// system ends it.
pub struct Pictures {
    pub(crate) wants: UnboundedSender<()>,
    pub(crate) pictures: mpsc::Receiver<Picture>,
}

impl Iterator for Pictures {
    type Item = Picture;

    fn next(&mut self) -> Option<Picture> {
        self.wants.send(()).ok()?;
        self.pictures.recv().ok()
    }
}

/// Opens a screen.
///
/// On Linux, the desktop asks the user for permission. Blocks until the user has answered.
///
/// # Errors
///
/// - [`Error::Cancelled`](crate::Error::Cancelled) if the user refused or
///   [`ScreenOptions::cancel`] was used.
/// - [`Error::Unavailable`](crate::Error::Unavailable) if the desktop does not support this kind of
///   screen. Not implemented on Windows yet.
pub fn screen(screen: Screen, options: ScreenOptions) -> Result<(OpenScreen, Pictures)> {
    let (open, pictures) = platform::screen::OpenScreen::new(screen, options)?;
    Ok((OpenScreen(open), pictures))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    #[ignore]
    fn a_cancelled_screen_does_not_ask_the_user() {
        for kind in [Screen::Existing, Screen::Window] {
            let options = ScreenOptions::default();
            options.cancel.cancel();
            let error = screen(kind, options).err();
            #[cfg(target_os = "linux")]
            assert_eq!(error, Some(Error::Cancelled));
            #[cfg(not(target_os = "linux"))]
            assert!(matches!(error, Some(Error::Unavailable(_))));
        }
    }
}
