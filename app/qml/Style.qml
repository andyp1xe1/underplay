pragma Singleton
import QtQuick
import cordless

// Colours are named by their job. `Over` is the same one under the pointer.
QtObject {
    readonly property bool isDark: Qt.platform.os === "linux" ? App.isDark : Application.styleHints.colorScheme === Qt.Dark
    readonly property real dimmed: 0.38

    readonly property color back: isDark ? "#242428" : "#f4f4f6"
    readonly property color raised: isDark ? "#303035" : "#ffffff"
    readonly property color raisedOver: isDark ? "#3a3a40" : "#ececef"
    readonly property color overlay: isDark ? "#2c2c31" : "#fafafb"
    readonly property color shade: isDark ? "#a0000000" : "#66000000"

    readonly property color control: isDark ? "#3a3a40" : "#e2e2e7"
    readonly property color controlOver: isDark ? "#46464d" : "#d2d2d8"
    readonly property color accent: App.accent !== "" ? App.accent : Qt.platform.os === "windows" ? palette.accent : "#3584e4"
    readonly property color accentOver: Qt.darker(accent, 1.1)
    readonly property color off: isDark ? "#4a4a51" : "#cfcfd5"
    readonly property color knob: "#ffffff"
    readonly property color line: isDark ? "#3e3e44" : "#e2e2e6"

    readonly property color ink: isDark ? "#f4f4f5" : "#1c1c1e"
    readonly property color barInk: App.isBarDark ? "#ffffff" : "#1b1b1b"
    readonly property color quiet: isDark ? "#a5a5ab" : "#66666c"
    readonly property color accentInk: luminance(accent) > 0.3 ? "#16181a" : "#ffffff"
    readonly property color bad: isDark ? "#ff7a70" : "#c4281c"
    readonly property color warn: isDark ? "#f0b45a" : "#9a5a00"

    readonly property SystemPalette palette: SystemPalette {}

    function luminance(c: color): real {
        const linear = v => v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
        return 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    }
}
