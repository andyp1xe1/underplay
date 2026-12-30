// Qt uses its GTK 3 theme in GNOME, which reports the wrong colour scheme. The accent colour is not
// known to any of its themes. Both are read from the desktop portal.

use std::future::poll_fn;
use std::pin::pin;

use ashpd::desktop::settings::{ColorScheme, Settings};
use ashpd::desktop::Color;
use ashpd::zbus::Connection;
use futures_core::Stream;

use super::app::Look;

#[allow(clippy::disallowed_methods)]
pub fn prepare() {
    if std::env::var_os("QT_QPA_PLATFORMTHEME").is_none() {
        std::env::set_var("QT_QPA_PLATFORMTHEME", "xdgdesktopportal");
    }
    if std::env::var_os("QT_WAYLAND_DECORATION").is_none() {
        std::env::set_var("QT_WAYLAND_DECORATION", "adwaita");
    }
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
        changed(Look {
            is_dark: settings
                .color_scheme()
                .await
                .ok()
                .map(|scheme| scheme == ColorScheme::PreferDark),
            is_bar_dark: None,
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
