import QtQuick
import QtQuick.Shapes
// Qt's BusyIndicator is not visibly animated at this size.
Shape {
    id: s
    property color ink: "#888888"
    width: 20; height: 20
    preferredRendererType: Shape.CurveRenderer
    ShapePath {
        strokeColor: s.ink; strokeWidth: 2.2; fillColor: "transparent"; capStyle: ShapePath.RoundCap
        PathAngleArc { centerX: 10; centerY: 10; radiusX: 8; radiusY: 8; startAngle: 0; sweepAngle: 260 }
    }
    RotationAnimation on rotation { from: 0; to: 360; duration: 900; loops: Animation.Infinite; running: s.visible }
}
