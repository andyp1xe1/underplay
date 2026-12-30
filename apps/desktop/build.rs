use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

const FILES: [&str; 17] = [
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
    "qml/Settings.qml",
    "qml/Sheet.qml",
    "qml/Spinner.qml",
    "qml/Tap.qml",
    "qml/Toggle.qml",
    "qml/Tray.qml",
];

fn main() {
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon_with_id("icon/underplay.ico", "IDI_ICON1")
        .set("ProductName", "Underplay")
        .set("FileDescription", "Underplay")
        .compile()
        .expect("the icon is added with rc.exe");
    let style = QmlFile::from("qml/Style.qml").singleton(true);
    let module = QmlModule::new("underplay").qml_files(FILES).qml_file(style);
    CxxQtBuilder::new_qml_module(module)
        .files(["src/window.rs"])
        .build();
}
