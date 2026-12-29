use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

const FILES: [&str; 13] = [
    "qml/Main.qml",
    "qml/Code.qml",
    "qml/Device.qml",
    "qml/Devices.qml",
    "qml/Drivers.qml",
    "qml/Entry.qml",
    "qml/Glyph.qml",
    "qml/Header.qml",
    "qml/Push.qml",
    "qml/Round.qml",
    "qml/Rows.qml",
    "qml/Sheet.qml",
    "qml/Spinner.qml",
];

fn main() {
    let style = QmlFile::from("qml/Style.qml").singleton(true);
    let module = QmlModule::new("cordless").qml_files(FILES).qml_file(style);
    CxxQtBuilder::new_qml_module(module)
        .files(["src/app.rs"])
        .build();
}
