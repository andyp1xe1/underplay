import QtQuick
import cordless

Item {
    id: page
    readonly property bool isLocked: App.drivers !== ""

    Drivers {
        id: drivers
        visible: page.isLocked
        x: 18
        y: 10
        width: parent.width - 36
    }
    Rows {
        id: rows
        x: 18
        y: page.isLocked ? drivers.y + drivers.height + 14 : 10
        width: parent.width - 36
        enabled: !page.isLocked
        opacity: enabled ? 1 : 0.38
        height: Math.min(implicitHeight, parent.height - y - 18)
        rowHeight: 58
        model: App.receivers.map(r => [r[0], r[0], r[1], r[1]])
        active: App.phase === "showing" ? App.target : ""
        onPicked: name => App.open(name)
    }
    Column {
        visible: rows.count === 0 && !page.isLocked
        anchors.centerIn: parent
        width: parent.width - 80
        spacing: 8
        Glyph {
            anchors.horizontalCenter: parent.horizontalCenter
            scale: 1.8
            height: 44
            kind: "TV"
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
