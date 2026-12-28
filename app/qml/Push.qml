import QtQuick
import QtQuick.Controls.Basic
import cordless

Button {
    id: push
    implicitHeight: 38
    leftPadding: 18
    rightPadding: 18
    font.pixelSize: 14
    font.weight: Font.Medium
    contentItem: Text {
        text: push.text
        font: push.font
        color: Style.ink
        opacity: push.enabled ? 1 : 0.4
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
    background: Rectangle {
        radius: 9
        color: push.hovered ? Style.pressed : Style.button
        scale: push.down ? 0.98 : 1
        Behavior on color { ColorAnimation { duration: 90 } }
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
