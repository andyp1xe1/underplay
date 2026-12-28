import QtQuick
import QtQuick.Controls.Basic
import cordless

Item {
    id: page
    readonly property bool isBusy: App.current !== ""

    Column {
        anchors.fill: parent
        anchors.margins: 18
        spacing: 16

        Rectangle {
            width: parent.width
            height: 40
            radius: 11
            color: Style.button
            opacity: page.isBusy ? 0.5 : 1
            Row {
                anchors.fill: parent
                anchors.margins: 3
                Repeater {
                    model: [["second", "Second screen"], ["this", "This screen"], ["window", "One window"]]
                    AbstractButton {
                        id: choice
                        required property var modelData
                        readonly property bool isChosen: App.what === modelData[0]
                        width: parent.width / 3
                        height: parent.height
                        enabled: !page.isBusy
                        onClicked: App.what = modelData[0]
                        background: Rectangle {
                            radius: 8
                            color: choice.isChosen ? (Style.isDark ? "#5a5a62" : "#ffffff") : choice.hovered ? Style.pressed : "transparent"
                            border.width: choice.visualFocus ? 2 : 0
                            border.color: Style.accent
                        }
                        contentItem: Text {
                            text: choice.modelData[1]
                            color: choice.isChosen ? Style.ink : Style.quiet
                            font.pixelSize: 13
                            font.weight: Font.Medium
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                        }
                    }
                }
            }
        }

        Text {
            leftPadding: 4
            text: "Show on"
            color: Style.ink
            font.pixelSize: 19
            font.weight: Font.DemiBold
            visible: rows.count > 0
        }

        ListView {
            id: rows
            width: parent.width
            height: Math.min(contentHeight, page.height - y - 36)
            clip: contentHeight > height
            boundsBehavior: Flickable.StopAtBounds
            model: App.receivers
            delegate: AbstractButton {
                id: row
                required property var modelData
                required property int index
                readonly property string name: modelData[0]
                readonly property bool isMine: App.current === name
                readonly property bool hasFailed: App.failed === name && !isMine
                width: rows.width
                height: 58
                enabled: !page.isBusy
                onClicked: App.show(name)
                background: Rectangle {
                    topLeftRadius: row.index === 0 ? 12 : 0
                    topRightRadius: topLeftRadius
                    bottomLeftRadius: row.index === rows.count - 1 ? 12 : 0
                    bottomRightRadius: bottomLeftRadius
                    color: row.down || row.hovered || row.visualFocus ? Style.hover : Style.raised
                    Behavior on color { ColorAnimation { duration: 90 } }
                    Rectangle {
                        visible: row.index > 0
                        x: 54
                        width: parent.width - x
                        height: 1
                        color: Style.line
                    }
                }
                contentItem: Item {
                    opacity: page.isBusy && !row.isMine ? 0.38 : 1
                    Behavior on opacity { NumberAnimation { duration: 160 } }
                    Glyph {
                        x: 14
                        anchors.verticalCenter: parent.verticalCenter
                        kind: row.modelData[1]
                        visible: !row.isMine
                    }
                    Spinner {
                        x: 17
                        anchors.verticalCenter: parent.verticalCenter
                        ink: Style.ink
                        visible: row.isMine
                    }
                    Column {
                        x: 54
                        width: parent.width - x - (row.isMine ? 96 : 14)
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 2
                        Text {
                            width: parent.width
                            elide: Text.ElideRight
                            text: row.name
                            color: Style.ink
                            font.pixelSize: 15
                            font.weight: Font.Medium
                        }
                        Text {
                            width: parent.width
                            elide: Text.ElideRight
                            text: row.isMine ? (App.isStopping ? "Stopping" : App.status) : row.hasFailed ? App.problem : row.modelData[1]
                            color: row.hasFailed ? Style.warn : Style.quiet
                            font.pixelSize: 13
                        }
                    }
                }
                Push {
                    visible: row.isMine
                    enabled: !App.isStopping
                    anchors.right: parent.right
                    anchors.rightMargin: 10
                    anchors.verticalCenter: parent.verticalCenter
                    implicitHeight: 32
                    leftPadding: 13
                    rightPadding: 13
                    text: "Cancel"
                    onClicked: App.stop()
                }
            }
        }
    }

    Column {
        visible: rows.count === 0
        anchors.centerIn: parent
        width: parent.width - 80
        spacing: 8
        Glyph {
            anchors.horizontalCenter: parent.horizontalCenter
            scale: 1.8
            height: 44
        }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            text: "No TVs yet"
            color: Style.ink
            font.pixelSize: 16
            font.weight: Font.DemiBold
        }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            lineHeight: 1.25
            text: "They appear here when they are on and in the same Wi-Fi."
            color: Style.quiet
            font.pixelSize: 14
        }
    }
}
