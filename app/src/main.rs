#![cfg_attr(windows, windows_subsystem = "windows")]

#[allow(unsafe_code)]
mod app;
mod devices;
mod drivers;
#[cfg_attr(windows, path = "instance/windows.rs")]
#[cfg_attr(not(windows), path = "instance/other.rs")]
#[cfg_attr(windows, allow(unsafe_code))]
mod instance;
#[cfg(test)]
mod looks;
#[cfg_attr(target_os = "linux", path = "style/linux.rs")]
#[cfg_attr(windows, path = "style/windows.rs")]
#[cfg_attr(not(any(target_os = "linux", windows)), path = "style/other.rs")]
#[cfg_attr(windows, allow(unsafe_code))]
mod style;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};

fn main() {
    #[cfg(windows)]
    if let Some(code) = drivers::act_as_administrator() {
        std::process::exit(code);
    }
    if !instance::is_first() {
        return;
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
