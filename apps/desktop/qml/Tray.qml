import QtQuick
import Qt.labs.platform
import underplay

// The icon in the notification area. `Main` needs `isThere`, `tell`, `opened` and `quit` of a tray, and
// `App.tray` names the one of the system.
//
// Qt 6.12 changes the icon only to pictures that are loaded already, so `picture` loads them first.
SystemTrayIcon {
    id: tray
    readonly property bool isThere: available
    readonly property bool isShowing: App.phase === "showing"
    readonly property color ink: isShowing ? Style.accent : Style.barInk
    readonly property int size: 16 * Screen.devicePixelRatio
    signal opened()
    signal quit()

    function tell(title: string, text: string) {
        showMessage(title, text);
    }

    visible: true
    tooltip: isShowing ? "Showing on " + App.target : "Underplay"
    readonly property Image picture: Image {
        source: "data:image/svg+xml," + encodeURIComponent(
            `<svg xmlns="http://www.w3.org/2000/svg" width="${tray.size}" height="${tray.size}" viewBox="0 0 16 16" stroke="${tray.ink}">`
            + `<rect x="1.5" y="2.5" width="13" height="8" rx="1.5" fill="${tray.isShowing ? tray.ink : "none"}"/>`
            + `<path d="M5 13.5h6" stroke-linecap="round"/></svg>`)
        onStatusChanged: if (status === Image.Ready) tray.icon.source = source
    }

    onActivated: reason => { if (reason !== SystemTrayIcon.Context) opened() }
    onMessageClicked: opened()

    menu: Menu {
        MenuItem {
            enabled: false
            text: App.target !== "" ? App.target : "Underplay"
        }
        MenuSeparator {}
        MenuItem {
            visible: App.phase !== "idle"
            text: tray.isShowing ? "Turn off" : "Cancel"
            onTriggered: App.turn(false)
        }
        MenuItem {
            text: "Open Underplay"
            onTriggered: tray.opened()
        }
        MenuItem {
            text: "Quit"
            onTriggered: tray.quit()
        }
    }
}
