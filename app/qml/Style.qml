pragma Singleton
import QtQuick
import cordless

QtObject {
    readonly property bool isDark: Qt.platform.os === "linux" ? App.isDark : Application.styleHints.colorScheme === Qt.Dark
    readonly property color accent: App.accent !== "" ? App.accent : Qt.platform.os === "windows" ? palette.accent : "#3584e4"
    readonly property color accentInk: luminance(accent) > 0.3 ? "#16181a" : "#ffffff"
    readonly property color back: isDark ? "#242428" : "#f4f4f6"
    readonly property color raised: isDark ? "#303035" : "#ffffff"
    readonly property color hover: isDark ? "#3a3a40" : "#ececef"
    readonly property color button: isDark ? "#3a3a40" : "#dfdfe4"
    readonly property color pressed: isDark ? "#46464d" : "#d2d2d8"
    readonly property color field: isDark ? "#3a3a40" : "#ececef"
    readonly property color sheet: isDark ? "#2c2c31" : "#fafafb"
    readonly property color round: isDark ? "#36363b" : "#e4e4e8"
    readonly property color track: isDark ? "#4a4a51" : "#cfcfd5"
    readonly property color unlit: isDark ? "#46464d" : "#d0d0d6"
    readonly property color line: isDark ? "#3e3e44" : "#e2e2e6"
    readonly property color ink: isDark ? "#f4f4f5" : "#1c1c1e"
    readonly property color quiet: isDark ? "#a5a5ab" : "#66666c"
    readonly property color bad: isDark ? "#ff7a70" : "#c4281c"
    readonly property color warn: isDark ? "#f0b45a" : "#9a5a00"
    readonly property SystemPalette palette: SystemPalette {}

    function luminance(c: color): real {
        const linear = v => v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
        return 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    }
}
