import QtQuick
import underplay

// Lines and corners have the proportions of the icon: a corner is twice as wide as the line.

Item {
    id: glyph
    property string kind
    property color ink: Style.quiet
    property real size: 1
    width: 28 * size
    height: 22 * size

    component Frame: Rectangle {
        color: "transparent"
        radius: 3.4 * glyph.size
        border.width: 1.7 * glyph.size
        border.color: glyph.ink
    }
    component Solid: Rectangle {
        radius: 3.4 * glyph.size
        color: glyph.ink
    }

    Item {
        visible: glyph.kind === "TV" || glyph.kind === "Apple TV"
        Frame { x: 2 * glyph.size; y: 1 * glyph.size; width: 24 * glyph.size; height: 15.4 * glyph.size }
        Solid { x: 8 * glyph.size; y: 19.8 * glyph.size; width: 12 * glyph.size; height: 1.7 * glyph.size }
    }
    Item {
        visible: glyph.kind === "Mac"
        Frame { x: 4 * glyph.size; y: 2 * glyph.size; width: 20 * glyph.size; height: 14 * glyph.size }
        Solid { x: 1 * glyph.size; y: 18.5 * glyph.size; width: 26 * glyph.size; height: 1.8 * glyph.size }
    }
    Item {
        visible: glyph.kind === "second"
        Frame { x: 0; y: 7 * glyph.size; width: 12 * glyph.size; height: 10 * glyph.size }
        Solid { x: 14 * glyph.size; y: 3 * glyph.size; width: 14 * glyph.size; height: 14 * glyph.size }
    }
    Item {
        visible: glyph.kind === "this"
        Solid { x: 3 * glyph.size; y: 3 * glyph.size; width: 22 * glyph.size; height: 15 * glyph.size }
    }
    Item {
        visible: glyph.kind === "window"
        Frame { x: 2 * glyph.size; y: 2 * glyph.size; width: 24 * glyph.size; height: 17 * glyph.size }
        Solid { x: 6.5 * glyph.size; y: 6.5 * glyph.size; width: 11 * glyph.size; height: 8 * glyph.size; radius: 1.7 * glyph.size }
    }
}
