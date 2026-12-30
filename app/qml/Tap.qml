import QtQuick
import QtQuick.Controls.Basic

// Every button, and the only place that says how a disabled one looks.
// Qt keeps `hovered` true for disabled buttons.
AbstractButton {
    readonly property bool isOver: enabled && hovered
    property bool isDimmed: !enabled
    opacity: isDimmed ? 0.38 : 1
    Behavior on opacity { NumberAnimation { duration: 160 } }
}
