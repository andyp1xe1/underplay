import QtQuick
import underplay

Rectangle {
    id: card
    readonly property bool isInstalling: App.drivers === "installing"
    implicitHeight: content.implicitHeight + 32
    radius: 12
    color: Style.raised

    Column {
        id: content
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.margins: 16
        spacing: 14
        Column {
            width: parent.width
            spacing: 4
            Text {
                text: "Install missing drivers"
                color: Style.ink
                font.pixelSize: 15
                font.weight: Font.Medium
            }
            Text {
                width: parent.width
                wrapMode: Text.WordWrap
                text: "Enables second screen and virtual speaker. Runs as administrator."
                color: Style.quiet
                font.pixelSize: 13
            }
        }
        Row {
            spacing: 8
            Push {
                isMain: true
                isBusy: card.isInstalling
                isDimmed: App.phase !== "idle"
                enabled: !isBusy && App.phase === "idle"
                text: "Install"
                onClicked: App.install()
            }
            Push {
                enabled: !card.isInstalling
                text: "Not now"
                onClicked: App.hideDrivers()
            }
        }
    }
}
