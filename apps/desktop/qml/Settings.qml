import QtQuick
import underplay

Item {
    id: page
    signal forgetting()

    readonly property var says: ({
        "fill": ["Fill the TV", "No black borders. Edges may be cut off"],
        "pointer": ["Show the pointer", "The mouse is visible on the TV"],
        "sound-here": ["Play sound here too", "The TV plays it a little later"],
        "bad-network": ["Weak Wi-Fi", "Fewer gaps, but the TV is further behind"]
    })

    readonly property var states: ({
        "": "Free software under the GPL",
        "ready": "Version " + App.newVersion + " is ready",
        "downloading": "Downloading " + App.percent + "%",
        "stopping": "Cancelling",
        "installing": "Installing " + App.newVersion
    })

    component Small: Push {
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        implicitHeight: 30
        leftPadding: 12
        rightPadding: 12
        font.pixelSize: 13
    }

    Rows {
        id: rows
        x: 18
        y: 10
        width: parent.width - 36
        rowHeight: 58
        model: Object.keys(page.says).map(id => [id, page.says[id][0], "", App.waiting.includes(id) ? "Changes the next time you turn it on" : page.says[id][1]])
        switched: App.settings
        onPicked: id => App.set(id, !App.settings.includes(id))
    }
    Rows {
        id: forget
        x: 18
        y: rows.y + rows.height + 14
        width: parent.width - 36
        enabled: App.areTvsSaved && App.phase === "idle"
        model: [["forget", "Forget saved TVs", "", ""]]
        onPicked: page.forgetting()
    }
    Item {
        x: 18
        width: parent.width - 36
        anchors.top: forget.bottom
        anchors.bottom: parent.bottom
        Glyph {
            x: 6
            anchors.verticalCenter: parent.verticalCenter
            scale: 1.3
            kind: "TV"
            ink: Style.icon
        }
        Column {
            x: 54
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2
            Text {
                text: "Underplay " + App.version
                color: Style.ink
                font.pixelSize: 14
                font.weight: Font.Medium
            }
            Text {
                text: page.states[App.update]
                color: Style.quiet
                font.pixelSize: 13
            }
        }
        Small {
            visible: App.update === "ready"
            enabled: App.phase === "idle"
            isMain: true
            text: "Update"
            onClicked: App.startUpdate()
        }
        Small {
            visible: App.update === "downloading" || App.update === "stopping"
            enabled: App.update === "downloading"
            text: "Cancel"
            onClicked: App.stopUpdate()
        }
        Spinner {
            visible: App.update === "installing"
            anchors.right: parent.right
            anchors.rightMargin: 8
            anchors.verticalCenter: parent.verticalCenter
            ink: Style.ink
        }
        Small {
            visible: App.update === "" && App.licenses !== ""
            text: "Licenses"
            onClicked: Qt.openUrlExternally(App.licenses)
        }
    }
}
