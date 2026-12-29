import QtQuick
import QtQuick.Controls.Basic
import cordless

Button {
    id: push
    property bool isMain: false
    property bool isBusy: false
    readonly property color ink: isMain ? Style.onAccent : Style.ink
    enabled: !isBusy
    implicitHeight: 38
    leftPadding: isBusy ? 40 : 18
    rightPadding: 18
    font.pixelSize: 14
    font.weight: Font.Medium
    contentItem: Text {
        text: push.text
        font: push.font
        color: push.ink
        opacity: push.enabled || push.isBusy ? 1 : 0.4
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
    background: Rectangle {
        radius: 9
        color: push.isMain ? Qt.darker(Style.accent, push.hovered ? 1.1 : 1) : push.hovered ? Style.pressed : Style.button
        scale: push.down ? 0.98 : 1
        Behavior on color { ColorAnimation { duration: 90 } }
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
