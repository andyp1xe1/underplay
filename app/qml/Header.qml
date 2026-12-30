import QtQuick
import cordless

Item {
    id: header
    signal dragged()
    signal closed()
    height: 52

    DragHandler {
        target: null
        onActiveChanged: if (active) header.dragged()
    }
    Round {
        visible: App.opened !== ""
        x: 12
        anchors.verticalCenter: parent.verticalCenter
        sign: "back"
        onClicked: App.back()
    }
    Text {
        anchors.centerIn: parent
        width: parent.width - 220
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
        text: App.opened !== "" ? App.opened : "Cordless"
        color: Style.ink
        font.pixelSize: 15
        font.weight: Font.DemiBold
    }
    Row {
        anchors.right: parent.right
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        spacing: 12
        Tap {
            id: toggle
            width: 46
            height: 28
            enabled: App.drivers === ""
            onClicked: App.turn(!App.isOn)
            Accessible.role: Accessible.CheckBox
            Accessible.name: "Show"
            Accessible.checked: App.isOn
            background: Rectangle {
                radius: 14
                color: !toggle.enabled ? "transparent" : App.isOn ? Style.accent : Style.track
                border.width: toggle.enabled ? 0 : 2
                border.color: Style.track
                Behavior on color { ColorAnimation { duration: 180 } }
                Rectangle {
                    visible: toggle.visualFocus
                    anchors.fill: parent
                    anchors.margins: -3
                    radius: 17
                    color: "transparent"
                    border.width: 2
                    border.color: Style.accent
                }
            }
            contentItem: Item {
                Rectangle {
                    x: App.isOn ? 21 : 3
                    y: 3
                    width: 22
                    height: 22
                    radius: 11
                    color: toggle.enabled ? "#ffffff" : Style.track
                    scale: toggle.enabled ? 1 : 0.73
                    Behavior on scale { NumberAnimation { duration: 180; easing.type: Easing.OutCubic } }
                    Behavior on x { NumberAnimation { duration: 180; easing.type: Easing.OutCubic } }
                }
            }
        }
        Round {
            sign: "close"
            onClicked: header.closed()
        }
    }
}
