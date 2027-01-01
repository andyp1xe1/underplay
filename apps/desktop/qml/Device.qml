import QtQuick
import underplay

Item {
    id: page
    readonly property bool isMine: App.target !== "" && App.target === App.opened
    readonly property string phase: isMine ? App.phase : "idle"
    readonly property bool isShowing: phase === "showing"
    readonly property bool isBusy: phase !== "idle" && !isShowing
    readonly property bool canExtend: App.supported.includes("screen")
    readonly property color glow: isShowing ? Style.accent : Style.off

    readonly property var says: ({
        idle: "Turn on to show",
        connecting: "Connecting",
        approval: "Choose Accept if it asks",
        code: "Waiting for the code",
        checking: "Waiting for the code",
        wrong: "Waiting for the code",
        choosing: App.mode === "second" ? "Opening the screen" : App.mode === "this" ? "Choose the screen" : "Choose the window",
        interrupted: "Connection lost. Trying again",
        stopping: "Stopping",
        showing: App.mode === "second" ? "Drag a window off the right edge" : App.mode === "this" ? "Everything here is visible on the TV" : "Only this window is visible on the TV"
    })

    Row {
        y: 14
        anchors.horizontalCenter: parent.horizontalCenter
        spacing: 8
        Rectangle {
            readonly property bool isLit: App.mode === "this"
            anchors.bottom: parent.bottom
            width: 100
            height: 62
            radius: 12
            color: isLit ? page.glow : "transparent"
            border.width: 2
            border.color: isLit ? page.glow : Style.quiet
            Behavior on color { Tint {} }
            Rectangle {
                x: 16
                y: 15
                width: 48
                height: 31
                radius: 6
                color: page.glow
                opacity: App.mode === "window" ? 1 : 0
                Behavior on opacity { Fade {} }
                Behavior on color { Tint {} }
            }
        }
        Rectangle {
            width: 152
            height: 88
            radius: 12
            color: page.glow
            Behavior on color { Tint {} }
            Spinner {
                anchors.centerIn: parent
                ink: Style.ink
                visible: page.isBusy
            }
        }
    }
    Text {
        y: 116
        width: parent.width
        leftPadding: 18
        rightPadding: 18
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
        text: page.says[page.phase]
        color: page.phase === "interrupted" ? Style.warn : Style.quiet
        font.pixelSize: 14
    }
    Rows {
        id: modes
        x: 18
        y: 150
        width: parent.width - 36
        rowHeight: 52
        model: [["second", "Second screen", "second", page.canExtend ? "" : App.drivers !== "" ? "Driver missing" : "Not supported by this desktop"], ["this", "This screen", "this"], ["window", "One window", "window"]]
        chosen: App.mode
        blocked: page.canExtend ? [] : ["second"]
        onPicked: mode => { if (mode !== App.mode) App.choose(mode) }
    }
    Rows {
        id: switches
        x: 18
        y: modes.y + modes.height + 14
        width: parent.width - 36
        rowHeight: 50
        model: [["virtual-speaker", "Virtual speaker"], ["pointer", "Show pointer"], ["fill", "Fill the TV"]].map(([id, title]) => [id, title, "", App.waiting.includes(id) ? "Changes with the next screen or window" : ""])
        switched: App.settings
        blocked: (App.supported.includes("speaker") ? [] : ["virtual-speaker"]).concat(App.mode === "second" ? ["fill"] : [])
        onPicked: id => App.set(id, !App.settings.includes(id))
    }
    Push {
        y: switches.y + switches.height + 10
        anchors.horizontalCenter: parent.horizontalCenter
        implicitHeight: 36
        text: App.mode === "this" ? "Choose another screen" : "Choose another window"
        visible: page.isShowing && (App.mode === "window" || App.mode === "this" && Application.screens.length > 1)
        onClicked: App.choose(App.mode)
    }
}
