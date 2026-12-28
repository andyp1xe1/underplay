import QtQuick
import QtQuick.Controls.Basic
import cordless

AbstractButton {
    id: button
    property string sign
    width: 28
    height: 28
    Accessible.name: sign === "close" ? "Close" : "Back"
    background: Rectangle {
        radius: 14
        color: button.hovered || button.visualFocus ? Style.track : Style.round
    }
    contentItem: Canvas {
        property color ink: Style.ink
        onInkChanged: requestPaint()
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
            } else {
                c.moveTo(16, 9);
                c.lineTo(11, 14);
                c.lineTo(16, 19);
            }
            c.stroke();
        }
    }
}
