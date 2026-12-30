import QtQuick
import underplay

// Picture of a switch. The button around it is what the user presses.
Rectangle {
    id: toggle
    property bool isOn: false
    readonly property int gap: Math.round(height / 10)
    implicitWidth: 46
    implicitHeight: 28
    radius: height / 2
    color: isOn ? Style.accent : Style.off
    Behavior on color { ColorAnimation { duration: 180 } }

    Rectangle {
        x: toggle.isOn ? toggle.width - width - toggle.gap : toggle.gap
        y: toggle.gap
        width: height
        height: toggle.height - 2 * toggle.gap
        radius: height / 2
        color: Style.knob
        Behavior on x { NumberAnimation { duration: 180; easing.type: Easing.OutCubic } }
    }
}
