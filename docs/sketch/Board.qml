import QtQuick
import QtQuick.Window
Window {
    id: w
    width: 1270; height: 1440; visible: true
    component Shot: Column { property alias label: t.text; default property alias body: b.data; spacing: 8
        Text { id: t; color: "#141416"; font { pixelSize: 15; weight: Font.DemiBold } }
        Item { id: b; width: 380; height: 420 } }
    Rectangle { anchors.fill: parent; color: "#c9c9ce" }
    Grid { anchors.centerIn: parent; columns: 3; spacing: 30
        Shot { label: "1. Choose"; View {} }
        Shot { label: "2. Connecting"; View { tv: "Living Room" } }
        Shot { label: "3. Only if the TV shows a code"; View { page: "code"; tv: "Living Room"; typed: "48" } }
        Shot { label: "4. Showing"; View { page: "showing"; tv: "Living Room" } }
        Shot { label: "Not accepted"; View { refused: "Hall" } }
        Shot { label: "Nothing found"; View { tvs: [] } }
        Shot { label: "Light, Windows blue"; View { dark: false; accent: "#0067c0"; tv: "Hall" } }
        Shot { label: "Light, Windows blue"; View { dark: false; accent: "#0067c0"; page: "showing"; tv: "Hall" } }
        Shot { label: "Driver missing (Windows)"; View { dark: false; accent: "#0067c0"; noDriver: true } }
    }
    Timer { interval: 900; running: true; onTriggered: w.contentItem.grabToImage(r => { r.saveToFile("board.png"); Qt.quit() }) }
}
