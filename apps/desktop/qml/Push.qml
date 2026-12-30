import QtQuick
import underplay

Tap {
    id: push
    property bool isMain: false
    property bool isBusy: false
    readonly property color ink: isMain ? Style.accentInk : Style.ink
    enabled: !isBusy
    isDimmed: !enabled && !isBusy
    rest: isMain ? Style.accent : Style.control
    over: isMain ? Style.accentOver : Style.controlOver
    implicitHeight: 38
    leftPadding: isBusy ? 40 : 18
    rightPadding: 18
    font.pixelSize: 14
    font.weight: Font.Medium
    contentItem: Text {
        text: push.text
        font: push.font
        color: push.ink
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
    background: Rectangle {
        radius: 9
        color: push.fill
        scale: push.down ? 0.98 : 1
        Spinner {
            visible: push.isBusy
            x: 13
            anchors.verticalCenter: parent.verticalCenter
            scale: 0.8
            ink: push.ink
        }
        Rectangle {
            anchors.fill: parent
            anchors.margins: -3
            radius: 12
            color: "transparent"
            border.width: 2
            border.color: Style.accent
            visible: push.visualFocus
        }
    }
}
