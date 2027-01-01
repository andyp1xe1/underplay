import QtQuick
import QtQuick.Controls.Basic
import underplay

// Every button, and the only place that says how one looks under the pointer, with the keyboard on it
// and disabled. Qt keeps `hovered` true for disabled buttons.
AbstractButton {
    property color rest: Style.control
    property color over: Style.controlOver
    property bool isDimmed: !enabled
    property real press: down ? 0.96 : 1
    property color fill: enabled && (down || hovered || visualFocus) ? over : rest
    opacity: isDimmed ? Style.dimmed : 1
    Behavior on press { Spring {} }
    Behavior on opacity { Fade {} }
    Behavior on fill { Tint {} }
}
