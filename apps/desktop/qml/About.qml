import QtQuick
import underplay

Sheet {
    id: about
    readonly property var links: ({
        "website": ["Website", App.website],
        "problem": ["Report a problem", App.website && App.website + "/issues/new?body=" + encodeURIComponent("\n\nVersion " + App.version)],
        "log": ["Open log", App.log],
        "licenses": ["Licenses", App.licenses]
    })
    onIsShownChanged: if (isShown) forceActiveFocus()
    onClosed: isShown = false

    Column {
        width: parent.width
        spacing: 4
        Glyph {
            anchors.horizontalCenter: parent.horizontalCenter
            size: 3
            height: 72
            kind: "TV"
            ink: Style.icon
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Underplay"
            color: Style.ink
            font.pixelSize: 22
            font.weight: Font.Bold
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: App.author
            color: Style.ink
            font.pixelSize: 14
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Version " + App.version
            color: Style.quiet
            font.pixelSize: 13
        }
    }
    Rows {
        x: 16
        width: parent.width - 32
        rowHeight: 44
        opens: "outside"
        model: Object.keys(about.links).filter(id => about.links[id][1]).map(id => [id, about.links[id][0], "", ""])
        onPicked: id => Qt.openUrlExternally(about.links[id][1])
    }
}
