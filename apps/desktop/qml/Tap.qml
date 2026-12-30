import QtQuick
import QtQuick.Controls.Basic
import underplay

// Every button, and the only place that says how one looks under the pointer, with the keyboard on it
// and disabled. Qt keeps `hovered` true for disabled buttons.
AbstractButton {
    property color rest: Style.control
    property color over: Style.controlOver
    property bool isDimmed: !enabled
    property color fill: enabled && (down || hovered || visualFocus) ? over : rest
    opacity: isDimmed ? Style.dimmed : 1
    Behavior on opacity { NumberAnimation { duration: 160 } }
    Behavior on fill { ColorAnimation { duration: 90 } }
}
