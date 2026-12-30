import QtQuick
import underplay

// Lines and corners have the proportions of the icon: a corner is twice as wide as the line.

Item {
    id: glyph
    property string kind
    property color ink: Style.quiet
    width: 28
    height: 22

    component Frame: Rectangle {
        color: "transparent"
        radius: 3.4
        border.width: 1.7
        border.color: glyph.ink
    }
    component Solid: Rectangle {
        radius: 3.4
        color: glyph.ink
    }

    Item {
        visible: glyph.kind === "TV" || glyph.kind === "Apple TV"
        Frame { x: 2; y: 1; width: 24; height: 15.4 }
        Solid { x: 8; y: 19.8; width: 12; height: 1.7 }
    }
    Item {
        visible: glyph.kind === "Mac"
        Frame { x: 4; y: 2; width: 20; height: 14 }
        Solid { x: 1; y: 18.5; width: 26; height: 1.8 }
    }
    Item {
        visible: glyph.kind === "second"
        Frame { x: 0; y: 7; width: 12; height: 10 }
        Solid { x: 14; y: 3; width: 14; height: 14 }
    }
    Item {
        visible: glyph.kind === "this"
        Solid { x: 3; y: 3; width: 22; height: 15 }
    }
    Item {
        visible: glyph.kind === "window"
        Frame { x: 2; y: 2; width: 24; height: 17 }
        Solid { x: 6.5; y: 6.5; width: 11; height: 8; radius: 1.7 }
    }
}
