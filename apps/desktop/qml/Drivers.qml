import QtQuick
import underplay

Rectangle {
    id: card
    readonly property bool isInstalling: App.drivers === "installing"
    height: content.implicitHeight + 32
    radius: 12
    color: Style.raised

    Column {
        id: content
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.margins: 16
        spacing: 12
        Text {
            width: parent.width
            wrapMode: Text.WordWrap
            lineHeight: 1.25
            text: "Windows needs two drivers to use a TV as a screen and speaker. An administrator installs them once."
            color: Style.ink
            font.pixelSize: 14
        }
        Text {
            visible: App.drivers === "failed"
            width: parent.width
            wrapMode: Text.WordWrap
            text: "They could not be installed."
            color: Style.bad
            font.pixelSize: 13
        }
        Push {
            isMain: true
            isBusy: card.isInstalling
            text: card.isInstalling ? "Installing" : App.drivers === "failed" ? "Try again" : "Install the drivers"
            onClicked: App.install()
        }
    }
}
