// Colours and dimming come from `Style`, and the look of buttons from `Tap`. QML takes a property
// named like `onAccent` for a signal handler and leaves it at its default.

const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/qml");
const COLOUR_FUNCTIONS: [&str; 7] = [
    "Qt.rgba",
    "Qt.hsla",
    "Qt.hsva",
    "Qt.darker",
    "Qt.lighter",
    "Qt.alpha",
    "Qt.tint",
];

fn problem(file: &str, line: &str) -> Option<&'static str> {
    let is_handler = line.split_once("property ").is_some_and(|(_, rest)| {
        let name = rest.split_whitespace().nth(1).unwrap_or_default();
        name.strip_prefix("on")
            .is_some_and(|n| n.starts_with(char::is_uppercase))
    });
    let is_colour = line.contains("\"#") || COLOUR_FUNCTIONS.iter().any(|f| line.contains(f));
    let is_faded = line
        .split_once("opacity:")
        .is_some_and(|(_, value)| value.contains("0."));
    if is_handler {
        Some("named like a signal handler")
    } else if file != "Style.qml" && (is_colour || is_faded || line.contains("isDark")) {
        Some("belongs in Style")
    } else if file != "Tap.qml" && line.contains("hovered") {
        Some("belongs in Tap")
    } else {
        None
    }
}

#[test]
#[allow(clippy::disallowed_methods)]
fn looks_come_from_one_place() {
    let mut problems = Vec::new();
    for file in std::fs::read_dir(FOLDER).unwrap() {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        for (i, line) in std::fs::read_to_string(file.path())
            .unwrap()
            .lines()
            .enumerate()
        {
            if let Some(what) = problem(&name, line) {
                problems.push(format!("{name}:{}: {what}", i + 1));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn finds_problems() {
    let handler = "readonly property color onAccent: ink";
    assert!(problem("Style.qml", handler).is_some());
    for line in [
        "color: \"#ffffff\"",
        "color: Qt.darker(Style.accent, 1.1)",
        "opacity: readOnly ? 0.55 : 1",
        "color: row.hovered ? a : b",
    ] {
        assert!(problem("Rows.qml", line).is_some(), "{line}");
    }
    assert!(problem("Rows.qml", "color: Style.ink").is_none());
}
