use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

const PAGES: [&str; 7] = [
    "qml/Main.qml",
    "qml/Choose.qml",
    "qml/Code.qml",
    "qml/Glyph.qml",
    "qml/Push.qml",
    "qml/Showing.qml",
    "qml/Spinner.qml",
];

fn main() {
    let style = QmlFile::from("qml/Style.qml").singleton(true);
    let module = QmlModule::new("cordless").qml_files(PAGES).qml_file(style);
    CxxQtBuilder::new_qml_module(module)
        .files(["src/app.rs"])
        .build();
}
