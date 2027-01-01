// Colours and dimming come from `Style`, the look of buttons from `Tap`, and movement from `Spring`,
// `Fade` and `Tint`. QML takes a property named like `onAccent` for a signal handler and leaves it at
// its default. Only `platform` asks which system it runs on, and only `window` and `main` use Qt.

use std::path::{Path, PathBuf};

const APP: &str = env!("CARGO_MANIFEST_DIR");
const SYSTEMS: [&str; 4] = ["windows", "unix", "target_os", "target_family"];
// Hides the console, and must be in the root of the crate.
const NO_CONSOLE: &str = "windows_subsystem";
const TIMED: [&str; 5] = [
    "Spring.qml",
    "Fade.qml",
    "Tint.qml",
    "Spinner.qml",
    "Entry.qml",
];
const COLOUR_FUNCTIONS: [&str; 7] = [
    "Qt.rgba",
    "Qt.hsla",
    "Qt.hsva",
    "Qt.darker",
    "Qt.lighter",
    "Qt.alpha",
    "Qt.tint",
];

fn problem_in_qml(file: &str, line: &str) -> Option<&'static str> {
    let is_handler = line.split_once("property ").is_some_and(|(_, rest)| {
        let name = rest.split_whitespace().nth(1).unwrap_or_default();
        name.strip_prefix("on")
            .is_some_and(|n| n.starts_with(char::is_uppercase))
    });
    let is_colour = line.contains("\"#") || COLOUR_FUNCTIONS.iter().any(|f| line.contains(f));
    let is_faded = line
        .split_once("opacity:")
        .is_some_and(|(_, value)| value.contains("0."));
    if line.contains("Qt.platform") {
        Some("belongs in platform")
    } else if is_handler {
        Some("named like a signal handler")
    } else if file != "Style.qml" && (is_colour || is_faded || line.contains("isDark")) {
        Some("belongs in Style")
    } else if file != "Tap.qml" && line.contains("hovered") {
        Some("belongs in Tap")
    } else if !TIMED.contains(&file) && line.contains("duration:") {
        Some("belongs in Spring, Fade or Tint")
    } else {
        None
    }
}

fn problem_in_rust(file: &str, line: &str) -> Option<&'static str> {
    let is_qt = line.contains("cxx_qt") && !["window.rs", "main.rs"].contains(&file);
    if is_qt {
        return Some("belongs in window");
    }
    let is_allowed = file.starts_with("platform") || line.contains(NO_CONSOLE);
    let asks = line.contains("cfg") && SYSTEMS.iter().any(|system| line.contains(system));
    (asks && !is_allowed).then_some("belongs in platform")
}

#[allow(clippy::disallowed_methods)]
fn files(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).unwrap();
    let paths = entries.map(|entry| entry.unwrap().path());
    paths
        .flat_map(|path| match path.is_dir() {
            true => files(&path),
            false => vec![path],
        })
        .collect()
}

#[allow(clippy::disallowed_methods)]
fn problems(folder: &str, problem: fn(&str, &str) -> Option<&'static str>) -> Vec<String> {
    let folder = Path::new(APP).join(folder);
    let mut problems = Vec::new();
    for path in files(&folder) {
        let name = path.strip_prefix(&folder).unwrap().to_str().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for (i, line) in text.lines().enumerate() {
            problems.extend(problem(name, line).map(|what| format!("{name}:{}: {what}", i + 1)));
        }
    }
    problems
}

#[test]
fn everything_is_in_its_place() {
    let mut all = problems("qml", problem_in_qml);
    all.extend(problems("src", |file, line| {
        (file != "rules.rs").then(|| problem_in_rust(file, line))?
    }));
    assert!(all.is_empty(), "{all:#?}");
}

#[test]
fn finds_problems() {
    let handler = "readonly property color onAccent: ink";
    assert!(problem_in_qml("Style.qml", handler).is_some());
    for line in [
        "color: \"#ffffff\"",
        "color: Qt.darker(Style.accent, 1.1)",
        "opacity: readOnly ? 0.55 : 1",
        "color: row.hovered ? a : b",
        "Behavior on x { NumberAnimation { duration: 90 } }",
        "active: Qt.platform.os === \"windows\"",
    ] {
        assert!(problem_in_qml("Rows.qml", line).is_some(), "{line}");
    }
    assert!(problem_in_qml("Rows.qml", "color: Style.ink").is_none());
    for line in ["#[cfg(windows)]", "if cfg!(target_os = \"linux\") {"] {
        assert!(problem_in_rust("control/mod.rs", line).is_some(), "{line}");
        assert!(problem_in_rust("platform/mod.rs", line).is_none(), "{line}");
    }
    assert!(problem_in_rust("control/devices.rs", "#[cfg(feature = \"fake\")]").is_none());
    let qt = "use cxx_qt_lib::QString;";
    assert!(problem_in_rust("control/mod.rs", qt).is_some());
    assert!(problem_in_rust("window.rs", qt).is_none());
}
