#![cfg_attr(windows, windows_subsystem = "windows")]

#[allow(unsafe_code)]
mod app;
mod devices;
mod drivers;
#[cfg(test)]
mod looks;
#[cfg_attr(target_os = "linux", path = "style/linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "style/other.rs")]
mod style;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};

fn main() {
    #[cfg(windows)]
    if let Some(code) = drivers::install_as_administrator() {
        std::process::exit(code);
    }
    style::prepare();
    let mut application = QGuiApplication::new();
    QQuickStyle::set_style(&QString::from("Basic"));
    let mut engine = QQmlApplicationEngine::new();
    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from("qrc:/qt/qml/cordless/qml/Main.qml"));
    }
    if let Some(application) = application.as_mut() {
        application.exec();
    }
}
