import QtQuick
import QtQuick.Controls.Basic
import cordless

// Each row is [id, title, glyph, subtitle].
ListView {
    id: list
    property string chosen
    property string active
    property string hint
    property int rowHeight: 50
    signal picked(string id)

    implicitHeight: contentHeight
    interactive: contentHeight > height
    clip: interactive
    boundsBehavior: Flickable.StopAtBounds

    delegate: AbstractButton {
        id: row
        required property var modelData
        required property int index
        readonly property bool isChosen: list.chosen === modelData[0]
        readonly property bool isActive: list.active === modelData[0]
        width: list.width
        height: list.rowHeight
        onClicked: list.picked(modelData[0])
        Accessible.name: modelData[1]
        background: Rectangle {
            topLeftRadius: row.index === 0 ? 12 : 0
            topRightRadius: topLeftRadius
            bottomLeftRadius: row.index === list.count - 1 ? 12 : 0
            bottomRightRadius: bottomLeftRadius
            color: row.down || row.hovered || row.visualFocus ? Style.hover : Style.raised
            Behavior on color { ColorAnimation { duration: 90 } }
            Rectangle {
                visible: row.index > 0
                x: 54
                width: parent.width - x
                height: 1
                color: Style.line
            }
        }
        contentItem: Item {
            Glyph {
                x: 13
                anchors.verticalCenter: parent.verticalCenter
                kind: row.modelData[2]
                ink: row.isChosen ? Style.ink : Style.quiet
            }
            Column {
                x: 54
                width: parent.width - x - 44
                anchors.verticalCenter: parent.verticalCenter
                spacing: 2
                Text {
                    width: parent.width
                    elide: Text.ElideRight
                    text: row.modelData[1]
                    color: Style.ink
                    font.pixelSize: 15
                    font.weight: row.isChosen || row.modelData[3] ? Font.Medium : Font.Normal
                }
                Text {
                    visible: text !== ""
                    width: parent.width
                    elide: Text.ElideRight
                    text: row.isActive ? "Showing" : row.modelData[3] ?? ""
                    color: row.isActive ? Style.accent : Style.quiet
                    font.pixelSize: 13
                }
            }
            Text {
                visible: row.isChosen && list.hint !== ""
                anchors.right: parent.right
                anchors.rightMargin: 42
                anchors.verticalCenter: parent.verticalCenter
                text: list.hint
                color: Style.quiet
                font.pixelSize: 13
            }
            Canvas {
                property color ink: Style.accent
                visible: row.isChosen
                width: 16
                height: 16
                anchors.right: parent.right
                anchors.rightMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                onInkChanged: requestPaint()
                onPaint: {
                    const c = getContext("2d");
                    c.reset();
                    c.strokeStyle = ink;
                    c.lineWidth = 2.4;
                    c.lineCap = "round";
                    c.lineJoin = "round";
                    c.beginPath();
                    c.moveTo(2.5, 8.5);
                    c.lineTo(6.3, 12.3);
                    c.lineTo(13.5, 4);
                    c.stroke();
                }
            }
        }
    }
}
