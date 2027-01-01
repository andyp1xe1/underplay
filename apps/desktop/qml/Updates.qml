import QtQuick
import underplay

Rectangle {
    id: card
    property bool joinsAbove: false
    readonly property var says: ({
        "checking": "Checking",
        "unknown": "Could not check",
        "newest": "You have the newest version",
        "ready": "Version " + App.newVersion + " is ready",
        "downloading": "Downloading " + App.percent + "%",
        "stopping": "Cancelling",
        "installing": "Installing version " + App.newVersion
    })

    component Button: Push {
        anchors.right: parent.right
        anchors.rightMargin: 14
        anchors.verticalCenter: parent.verticalCenter
        isSmall: true
    }

    height: 58
    topLeftRadius: joinsAbove ? 0 : 12
    topRightRadius: topLeftRadius
    bottomLeftRadius: 12
    bottomRightRadius: 12
    color: Style.raised

    Rectangle {
        visible: card.joinsAbove
        x: 16
        width: parent.width - x
        height: 1
        color: Style.line
    }
    Column {
        x: 16
        anchors.verticalCenter: parent.verticalCenter
        spacing: 2
        Text {
            text: "Updates"
            color: Style.ink
            font.pixelSize: 15
            font.weight: Font.Medium
        }
        Text {
            text: card.says[App.update] ?? ""
            color: Style.quiet
            font.pixelSize: 13
        }
    }
    Button {
        visible: ["checking", "unknown", "newest"].includes(App.update)
        enabled: App.update !== "checking"
        text: "Check"
        onClicked: App.check()
    }
    Button {
        visible: App.update === "ready"
        enabled: App.phase === "idle"
        isMain: true
        text: "Update"
        onClicked: App.startUpdate()
    }
    Button {
        visible: ["downloading", "stopping"].includes(App.update)
        enabled: App.update === "downloading"
        text: "Cancel"
        onClicked: App.stopUpdate()
    }
    Spinner {
        visible: App.update === "installing"
        anchors.right: parent.right
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter
        ink: Style.ink
    }
}
