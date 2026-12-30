import QtQuick
import cordless

Tap {
    id: button
    property string sign
    width: 28
    height: 28
    Accessible.name: ({ close: "Close", back: "Back", settings: "Settings" })[sign]
    background: Rectangle {
        radius: 14
        color: button.fill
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
            } else {
                c.moveTo(16, 9);
                c.lineTo(11, 14);
                c.lineTo(16, 19);
            }
            c.stroke();
        }
    }
}
