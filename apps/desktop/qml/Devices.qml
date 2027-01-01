import QtQuick
import underplay

Flickable {
    id: page
    contentHeight: content.height + 28
    boundsBehavior: Flickable.StopAtBounds
    clip: true

    Column {
        id: content
        x: 18
        y: 10
        width: parent.width - 36
        spacing: 14
        Drivers {
            id: drivers
            visible: App.drivers !== "" && !App.areDriversHidden
            width: parent.width
        }
        Rows {
            id: rows
            visible: count > 0
            width: parent.width
            rowHeight: 58
            model: App.receivers.map(r => [r[0], r[0], r[1], r[1]])
            active: App.phase === "showing" ? App.target : ""
            onPicked: name => App.open(name)
        }
    }
    Column {
        readonly property real start: App.drivers !== "" && !App.areDriversHidden ? drivers.height + 10 : 0
        visible: rows.count === 0
        x: 40
        y: start + (page.height - start - height) / 2
        width: page.width - 80
        spacing: 8
        Glyph {
            anchors.horizontalCenter: parent.horizontalCenter
            size: 1.8
            height: 40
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
