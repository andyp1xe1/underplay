#![cfg_attr(windows, windows_subsystem = "windows")]

#[allow(unsafe_code)]
mod app;
mod devices;
mod drivers;
mod platform;
#[cfg(test)]
mod rules;

use std::process::ExitCode;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};

fn main() -> ExitCode {
    if let Some(code) = platform::start() {
        return code;
    }
    let mut application = QGuiApplication::new();
    QQuickStyle::set_style(&QString::from("Basic"));
    let mut engine = QQmlApplicationEngine::new();
    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from("qrc:/qt/qml/cordless/qml/Main.qml"));
    }
    if let Some(application) = application.as_mut() {
        application.exec();
    }
    ExitCode::SUCCESS
}
