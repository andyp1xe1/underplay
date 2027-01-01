#![cfg_attr(windows, windows_subsystem = "windows")]

mod control;
mod logs;
mod platform;
#[cfg(test)]
mod rules;
#[allow(unsafe_code)]
mod window;

use std::process::ExitCode;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};

fn main() -> ExitCode {
    logs::start();
    if let Some(code) = platform::start() {
        return code;
    }
    let (system, processor) = (std::env::consts::OS, std::env::consts::ARCH);
    log::info!(
        "Underplay {} on {system} {processor}",
        env!("CARGO_PKG_VERSION")
    );
    let mut application = QGuiApplication::new();
    QQuickStyle::set_style(&QString::from("Basic"));
    let mut engine = QQmlApplicationEngine::new();
    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from("qrc:/qt/qml/underplay/qml/Main.qml"));
    }
    if let Some(application) = application.as_mut() {
        application.exec();
    }
    ExitCode::SUCCESS
}
