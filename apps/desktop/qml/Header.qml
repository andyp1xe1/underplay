import QtQuick
import underplay

Item {
    id: header
    signal dragged()
    signal closed()
    signal asked()
    height: 52

    DragHandler {
        target: null
        onActiveChanged: if (active) header.dragged()
    }
    Round {
        x: 12
        anchors.verticalCenter: parent.verticalCenter
        isMarked: App.page === "tvs" && App.update === "ready"
        sign: App.page === "tvs" ? "settings" : "back"
        onClicked: App.page === "tvs" ? App.openSettings() : App.back()
    }
    Round {
        visible: App.page === "tvs"
        x: 48
        anchors.verticalCenter: parent.verticalCenter
        sign: "about"
        onClicked: header.asked()
    }
    Text {
        anchors.centerIn: parent
        width: parent.width - 220
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
        text: App.page === "tv" ? App.opened : App.page === "settings" ? "Settings" : "Underplay"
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
            visible: App.page !== "settings"
            width: 46
            height: 28
            enabled: App.drivers !== "installing" && App.update !== "installing"
            onClicked: App.turn(!App.isOn)
            Accessible.role: Accessible.CheckBox
            Accessible.name: "Show"
            Accessible.checked: App.isOn
            background: Rectangle {
                visible: toggle.visualFocus
                anchors.fill: parent
                anchors.margins: -3
                radius: 17
                color: "transparent"
                border.width: 2
                border.color: Style.accent
            }
            contentItem: Toggle { isOn: App.isOn }
        }
        Round {
            sign: "close"
            onClicked: header.closed()
        }
    }
}
