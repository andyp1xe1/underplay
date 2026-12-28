import QtQuick
import cordless

Item {
    id: page
    readonly property bool isSecond: App.what === "second"

    Column {
        anchors.centerIn: parent
        width: parent.width - 48
        spacing: 20
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 8
            Rectangle {
                anchors.bottom: parent.bottom
                width: 96
                height: 60
                radius: 6
                color: App.what === "this" ? Style.accent : "transparent"
                border.width: 2
                border.color: App.what === "this" ? Style.accent : Style.quiet
                Rectangle {
                    visible: App.what === "window"
                    x: 14
                    y: 14
                    width: 46
                    height: 30
                    radius: 3
                    color: Style.accent
                }
            }
            Rectangle {
                width: 144
                height: 84
                radius: 6
                color: Style.accent
                opacity: App.status === "" ? 1 : 0.4
                Text {
                    anchors.centerIn: parent
                    width: parent.width - 16
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideRight
                    text: App.current
                    color: Style.onAccent
                    font.pixelSize: 14
                    font.weight: Font.DemiBold
                }
            }
        }
        Column {
            width: parent.width
            spacing: 6
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: App.status !== "" ? App.status : page.isSecond ? "Your second screen" : App.what === "this" ? "Showing this screen" : "Showing one window"
                color: App.status !== "" ? Style.warn : Style.ink
                font.pixelSize: 19
                font.weight: Font.DemiBold
            }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                lineHeight: 1.25
                visible: text !== ""
                text: page.isSecond ? "Start your slide show, or drag a window off the right edge." : App.what === "this" ? "Everything on it is visible, notifications too." : ""
                color: Style.quiet
                font.pixelSize: 14
            }
        }
        Push {
            anchors.horizontalCenter: parent.horizontalCenter
            implicitWidth: 140
            text: App.isStopping ? "Stopping" : "Stop"
            enabled: !App.isStopping
            onClicked: App.stop()
        }
    }
}
