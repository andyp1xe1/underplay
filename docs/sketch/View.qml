import QtQuick
import QtQuick.Layouts
import QtQuick.Controls.Basic

Rectangle {
    id: view
    property string page: "list"        // list, code, showing
    property string tv: ""              // the TV being connected or shown
    property string refused: ""
    property bool noDriver: false
    property bool checking: false
    property string typed: ""
    property var tvs: [["Living Room", "Apple TV", "tv"], ["Hall", "Samsung TV", "tv"], ["MacBook Pro", "Mac", "mac"]]
    property bool dark: true
    property bool live: false
    property color accent: dark ? "#4fb36a" : "#2b7d45"
    readonly property bool connecting: page === "list" && tv !== ""
    readonly property color ink: dark ? "#f4f4f5" : "#1c1c1e"
    readonly property color quiet: dark ? "#a5a5ab" : "#66666c"
    readonly property color raised: dark ? "#303035" : "#ffffff"
    readonly property color hover: dark ? "#3a3a40" : "#ececef"
    readonly property color button: dark ? "#3a3a40" : "#dfdfe4"
    readonly property color pressed: dark ? "#46464d" : "#d2d2d8"
    readonly property color line: dark ? "#3e3e44" : "#e2e2e6"
    readonly property color warn: dark ? "#f0b45a" : "#9a5a00"
    color: dark ? "#242428" : "#f4f4f6"
    implicitWidth: 380; implicitHeight: 420

    function connectTo(name) { refused = ""; tv = name }
    function back() { page = "list"; tv = ""; typed = ""; checking = false }

    component Push: Button {
        id: push
        property bool main: false
        implicitHeight: 38; leftPadding: 18; rightPadding: 18
        font.pixelSize: 14; font.weight: Font.Medium
        contentItem: Text { text: push.text; font: push.font; color: push.main ? (view.dark ? "#0f2417" : "#ffffff") : view.ink; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
        background: Rectangle {
            radius: 9
            color: push.main ? view.accent : push.hovered ? view.pressed : view.button
            Behavior on color { ColorAnimation { duration: 90 } }
            scale: push.down ? 0.98 : 1
            Rectangle { anchors.fill: parent; anchors.margins: -3; radius: 12; color: "transparent"; border { width: 2; color: view.accent } visible: push.visualFocus }
        }
    }
    component Glyph: Item {
        property string kind: "tv"
        property color ink: view.quiet
        implicitWidth: 26; implicitHeight: 24
        Rectangle { x: parent.kind === "mac" ? 3 : 1; y: 3; width: parent.kind === "mac" ? 20 : 24; height: 14; radius: 2.5; color: "transparent"; border { width: 1.8; color: parent.ink } }
        Rectangle { x: parent.kind === "mac" ? 0 : 8; y: 19; width: parent.kind === "mac" ? 26 : 10; height: 2; radius: 1; color: parent.ink }
    }

    // ---- choose
    Item {
        anchors.fill: parent
        opacity: view.page === "list" ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { NumberAnimation { duration: 160 } }
        Column {
            anchors { fill: parent; margins: 18 }
            spacing: 14
            Text { leftPadding: 4; text: "Show on"; color: view.ink; font { pixelSize: 19; weight: Font.DemiBold } }
            Rectangle {
                visible: view.noDriver
                width: parent.width; height: missing.implicitHeight + 28; radius: 12; color: view.raised
                Column {
                    id: missing
                    anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: 16 }
                    spacing: 12
                    Text { width: parent.width; wrapMode: Text.WordWrap; lineHeight: 1.25; color: view.ink; font.pixelSize: 14; text: "Windows needs a driver before it can add a second screen. An administrator installs it once." }
                    Push { text: "Install the driver"; main: true; onClicked: if (view.live) view.noDriver = false }
                }
            }
            Rectangle {
                visible: view.tvs.length > 0
                width: parent.width; height: rows.height; radius: 12; color: view.raised
                Column {
                    id: rows
                    width: parent.width
                    Repeater {
                        model: view.tvs
                        AbstractButton {
                            id: row
                            required property var modelData
                            required property int index
                            readonly property bool mine: view.connecting && view.tv === modelData[0]
                            readonly property bool said: view.refused === modelData[0]
                            width: rows.width; height: 58
                            enabled: !view.connecting && !view.noDriver
                            onClicked: if (view.live) view.connectTo(modelData[0])
                            background: Rectangle {
                                topLeftRadius: row.index === 0 ? 12 : 0; topRightRadius: topLeftRadius
                                bottomLeftRadius: row.index === view.tvs.length - 1 ? 12 : 0; bottomRightRadius: bottomLeftRadius
                                color: row.down || row.hovered || row.visualFocus ? view.hover : view.raised
                                Behavior on color { ColorAnimation { duration: 90 } }
                                Rectangle { visible: row.index > 0; x: 54; width: parent.width - x; height: 1; color: view.line }
                            }
                            contentItem: Item {
                                opacity: view.noDriver || view.connecting && !row.mine ? 0.38 : 1
                                Behavior on opacity { NumberAnimation { duration: 160 } }
                                Glyph { x: 14; anchors.verticalCenter: parent.verticalCenter; kind: row.modelData[2]; visible: !row.mine }
                                Spinner { x: 17; anchors.verticalCenter: parent.verticalCenter; ink: view.ink; visible: row.mine }
                                Column {
                                    x: 54; anchors.verticalCenter: parent.verticalCenter; spacing: 2
                                    Text { text: row.modelData[0]; color: view.ink; font { pixelSize: 15; weight: Font.Medium } }
                                    Text {
                                        text: row.mine ? "Choose Accept if it asks" : row.said ? "Not accepted. Try again" : row.modelData[1]
                                        color: row.said && !row.mine ? view.warn : view.quiet; font.pixelSize: 13
                                    }
                                }
                            }
                            Push {
                                visible: row.mine
                                anchors { right: parent.right; rightMargin: 10; verticalCenter: parent.verticalCenter }
                                implicitHeight: 32; leftPadding: 13; rightPadding: 13
                                text: "Cancel"
                                onClicked: if (view.live) view.back()
                            }
                        }
                    }
                }
            }
        }
        Column {
            visible: view.tvs.length === 0
            anchors.centerIn: parent
            width: parent.width - 80; spacing: 8
            Glyph { anchors.horizontalCenter: parent.horizontalCenter; scale: 1.8; height: 44 }
            Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: "No TVs yet"; color: view.ink; font { pixelSize: 16; weight: Font.DemiBold } }
            Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; lineHeight: 1.25; color: view.quiet; font.pixelSize: 14; text: "They appear here when they are on and in the same Wi-Fi." }
        }
    }

    // ---- code
    Column {
        anchors.centerIn: parent
        width: parent.width - 48; spacing: 18
        opacity: view.page === "code" ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { NumberAnimation { duration: 160 } }
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: "Enter the code on " + view.tv; color: view.ink; elide: Text.ElideRight; font { pixelSize: 19; weight: Font.DemiBold } }
        Row {
            anchors.horizontalCenter: parent.horizontalCenter; spacing: 10
            opacity: view.checking ? 0.45 : 1
            Repeater {
                model: 4
                Rectangle {
                    required property int index
                    readonly property bool here: index === view.typed.length && !view.checking
                    width: 50; height: 60; radius: 10; color: view.raised
                    border { width: here ? 2 : 0; color: view.accent }
                    Text { anchors.centerIn: parent; text: view.typed[parent.index] ?? ""; color: view.ink; font { pixelSize: 26; weight: Font.Medium } }
                }
            }
        }
        Item {
            width: parent.width; height: 38
            Spinner { anchors.centerIn: parent; ink: view.ink; visible: view.checking }
            Push { anchors.horizontalCenter: parent.horizontalCenter; text: "Cancel"; visible: !view.checking; onClicked: if (view.live) view.back() }
        }
    }
    Item {
        focus: view.live && view.page === "code"
        Keys.onPressed: e => {
            if (view.checking) return
            if (e.key === Qt.Key_Backspace) view.typed = view.typed.slice(0, -1)
            else if (e.key === Qt.Key_Escape) view.back()
            else if (/^[0-9]$/.test(e.text) && view.typed.length < 4) { view.typed += e.text; if (view.typed.length === 4) view.checking = true }
        }
    }

    // ---- showing
    Column {
        anchors.centerIn: parent
        width: parent.width - 48; spacing: 20
        opacity: view.page === "showing" ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { NumberAnimation { duration: 200 } }
        Row {
            anchors.horizontalCenter: parent.horizontalCenter; spacing: 8
            Rectangle { anchors.bottom: parent.bottom; width: 96; height: 60; radius: 6; color: "transparent"; border { width: 2; color: view.quiet } }
            Rectangle { width: 144; height: 84; radius: 6; color: view.accent
                Text { anchors.centerIn: parent; width: parent.width - 16; horizontalAlignment: Text.AlignHCenter; elide: Text.ElideRight; text: view.tv; color: view.dark ? "#0f2417" : "#ffffff"; font { pixelSize: 14; weight: Font.DemiBold } } }
        }
        Column {
            width: parent.width; spacing: 6
            Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: "Your second screen"; color: view.ink; font { pixelSize: 19; weight: Font.DemiBold } }
            Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; lineHeight: 1.25; color: view.quiet; font.pixelSize: 14; text: "Start your slide show, or drag a window off the right edge." }
        }
        Push { anchors.horizontalCenter: parent.horizontalCenter; implicitWidth: 140; text: "Stop"; onClicked: if (view.live) view.back() }
    }

    Timer { running: view.live && view.connecting; interval: 2600; onTriggered: {
        if (view.tv === "Hall") { view.refused = "Hall"; view.tv = "" } else view.page = view.tv === "Living Room" ? "code" : "showing" } }
    Timer { running: view.live && view.checking; interval: 1200; onTriggered: { view.checking = false; view.typed = ""; view.page = "showing" } }
}
