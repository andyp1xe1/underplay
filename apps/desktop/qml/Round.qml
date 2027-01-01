import QtQuick
import underplay

Tap {
    id: button
    property string sign
    property bool isMarked: false
    width: 28
    height: 28
    Accessible.name: ({ close: "Close", back: "Back", settings: "Settings", about: "About" })[sign]
    background: Rectangle {
        radius: 14
        color: button.fill
        scale: button.press
        Rectangle {
            visible: button.isMarked
            x: 20
            y: -1
            width: 9
            height: 9
            radius: 4.5
            color: Style.accent
            border.width: 1
            border.color: Style.back
        }
    }
    contentItem: Canvas {
        property color ink: Style.ink
        readonly property string sign: button.sign
        onInkChanged: requestPaint()
        onSignChanged: requestPaint()
        onPaint: {
            const c = getContext("2d");
            c.reset();
            c.strokeStyle = ink;
            c.lineWidth = 1.8;
            c.lineCap = "round";
            c.lineJoin = "round";
            c.beginPath();
            if (button.sign === "close") {
                c.moveTo(10, 10);
                c.lineTo(18, 18);
                c.moveTo(18, 10);
                c.lineTo(10, 18);
            } else if (button.sign === "settings") {
                for (const [y, knob] of [[11, 16], [17, 12]]) {
                    c.moveTo(8, y);
                    c.lineTo(knob - 2.2, y);
                    c.moveTo(knob + 2.2, y);
                    c.lineTo(20, y);
                    c.moveTo(knob + 2.2, y);
                    c.arc(knob, y, 2.2, 0, 2 * Math.PI);
                }
            } else if (button.sign === "about") {
                c.lineWidth = 1.6;
                c.arc(14, 14, 6.6, 0, 2 * Math.PI);
                c.moveTo(14, 13.6);
                c.lineTo(14, 17);
                c.moveTo(14, 11);
                c.lineTo(14, 11.1);
            } else {
                c.moveTo(16, 9);
                c.lineTo(11, 14);
                c.lineTo(16, 19);
            }
            c.stroke();
        }
    }
}
