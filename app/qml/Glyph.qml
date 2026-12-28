import QtQuick
import cordless

Item {
    id: glyph
    property string kind: "TV"
    readonly property bool isMac: kind === "Mac"
    implicitWidth: 26
    implicitHeight: 24
    Rectangle {
        x: glyph.isMac ? 3 : 1
        y: 3
        width: glyph.isMac ? 20 : 24
        height: 14
        radius: 2.5
        color: "transparent"
        border.width: 1.8
        border.color: Style.quiet
    }
    Rectangle {
        x: glyph.isMac ? 0 : 8
        y: 19
        width: glyph.isMac ? 26 : 10
        height: 2
        radius: 1
        color: Style.quiet
    }
}
