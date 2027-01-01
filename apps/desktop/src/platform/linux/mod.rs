// Qt uses its GTK 3 theme in GNOME, which reports the wrong colour scheme. The accent colour is not
// known to any of its themes. Both are read from the desktop portal.

mod updates;

use std::future::poll_fn;
use std::pin::pin;
use std::process::ExitCode;

use ashpd::desktop::settings::{ColorScheme, Settings};
use ashpd::desktop::Color;
use ashpd::zbus::Connection;
use futures_core::Stream;

use crate::platform::{Look, Outcome};

pub use updates::{download, lock, update, Download, INSTALLER};

/// None. A desktop with one names its QML file, which offers the same as `Tray.qml`.
pub const TRAY: &str = "";
/// From the folder of the program.
pub const LICENSES: &str = "../share/licenses/underplay";

/// The desktop takes the pointer into the pictures or not when a capture starts.
pub const IS_POINTER_LIVE: bool = false;
pub const NEEDS_DRIVERS: bool = false;

const NAME: &str = "/proc/sys/kernel/hostname";

#[allow(clippy::disallowed_methods)]
pub fn start() -> Option<ExitCode> {
    if std::env::var_os("QT_QPA_PLATFORMTHEME").is_none() {
        std::env::set_var("QT_QPA_PLATFORMTHEME", "xdgdesktopportal");
    }
    if std::env::var_os("QT_WAYLAND_DECORATION").is_none() {
        std::env::set_var("QT_WAYLAND_DECORATION", "adwaita");
    }
    None
}

/// The desktop is asked in `watch`, because its answer takes a while.
pub fn look() -> Look {
    Look::default()
}

/// Every start opens its own window.
pub fn called(_: impl FnMut() + Send + 'static) {}

#[allow(clippy::disallowed_methods)]
pub fn computer_name() -> Option<String> {
    let name = std::fs::read_to_string(NAME).ok()?.trim().to_owned();
    (!name.is_empty() && name != "localhost").then_some(name)
}

/// No drivers are needed.
pub fn install_drivers() -> Outcome {
    Outcome::Failed
}

#[allow(clippy::disallowed_methods)]
pub fn watch(changed: impl FnMut(Look) + Send + 'static) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        if let Ok(runtime) = runtime {
            let _ = runtime.block_on(follow(changed));
        }
    });
}

async fn follow(mut changed: impl FnMut(Look)) -> ashpd::Result<()> {
    let settings = Settings::with_connection(Connection::session().await?).await?;
    let mut changes = pin!(settings.receive_setting_changed().await?);
    loop {
        let scheme = settings.color_scheme().await;
        let is_dark = scheme.is_ok_and(|scheme| scheme == ColorScheme::PreferDark);
        changed(Look {
            is_dark,
            is_bar_dark: is_dark,
            accent: settings.accent_color().await.ok().and_then(hex),
        });
        if poll_fn(|context| changes.as_mut().poll_next(context))
            .await
            .is_none()
        {
            return Ok(());
        }
    }
}

fn hex(colour: Color) -> Option<String> {
    let parts = [colour.red(), colour.green(), colour.blue()];
    let is_set = parts.iter().all(|part| (0.0..=1.0).contains(part));
    let [red, green, blue] = parts.map(|part| (part * 255.0).round() as u8);
    is_set.then(|| format!("#{red:02x}{green:02x}{blue:02x}"))
}
