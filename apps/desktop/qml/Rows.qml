import QtQuick
import underplay

// Each row is [id, title, glyph, subtitle]. With `switched`, each has a switch, and those are on. Those
// in `blocked` cannot be used, and the one in `busy` is being done. `opens` is what a click leads to, "outside" for other programs and "more"
// for a dialog. With `action`, the chosen row has a button with this text instead of its checkmark.
ListView {
    id: list
    property string chosen
    property string active
    property var switched
    property var blocked: []
    property string busy
    property bool joinsAbove: false
    property bool joinsBelow: false
    property string opens
    property string action
    property color ink: Style.quiet
    property int rowHeight: 50
    signal picked(string id)
    signal acted()

    implicitHeight: contentHeight
    interactive: contentHeight > height
    clip: interactive
    boundsBehavior: Flickable.StopAtBounds

    Rectangle {
        z: -1
        width: list.width
        height: list.height
        topLeftRadius: list.atYBeginning && !list.joinsAbove ? 12 : 0
        topRightRadius: topLeftRadius
        bottomLeftRadius: list.atYEnd && !list.joinsBelow ? 12 : 0
        bottomRightRadius: bottomLeftRadius
        color: Style.raised
        parent: list
    }

    delegate: Tap {
        id: row
        required property var modelData
        required property int index
        readonly property bool isChosen: list.chosen === modelData[0]
        readonly property bool isActive: list.active === modelData[0]
        readonly property int inset: modelData[2] ? 54 : 16
        width: list.width
        height: list.rowHeight
        readonly property bool isBusy: list.busy === modelData[0]
        enabled: !isBusy && !list.blocked.includes(modelData[0])
        isDimmed: !enabled && !isBusy
        rest: Style.raised
        over: Style.raisedOver
        onClicked: list.picked(modelData[0])
        Accessible.name: modelData[1]
        Accessible.role: list.switched ? Accessible.CheckBox : Accessible.Button
        Accessible.checked: toggle.isOn
        background: Rectangle {
            topLeftRadius: row.index === 0 && !list.joinsAbove ? 12 : 0
            topRightRadius: topLeftRadius
            bottomLeftRadius: row.index === list.count - 1 && !list.joinsBelow ? 12 : 0
            bottomRightRadius: bottomLeftRadius
            color: row.fill
            Rectangle {
                visible: row.index > 0 || list.joinsAbove
                x: row.inset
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
                ink: row.isChosen ? Style.ink : list.ink
            }
            Column {
                x: row.inset
                width: parent.width - x - (list.switched ? 60 : 44)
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
            Push {
                visible: row.isChosen && list.action !== ""
                isSmall: true
                text: list.action
                anchors.right: parent.right
                anchors.rightMargin: 14
                anchors.verticalCenter: parent.verticalCenter
                onClicked: list.acted()
            }
            Spinner {
                visible: row.isBusy
                anchors.right: parent.right
                anchors.rightMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                ink: Style.ink
            }
            Toggle {
                id: toggle
                visible: list.switched !== undefined
                isOn: list.switched?.includes(row.modelData[0]) ?? false
                width: 36
                height: 22
                anchors.right: parent.right
                anchors.rightMargin: 14
                anchors.verticalCenter: parent.verticalCenter
            }
            Canvas {
                property color ink: Style.quiet
                visible: list.opens !== ""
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
                    c.lineWidth = 1.7;
                    c.lineCap = "round";
                    c.lineJoin = "round";
                    c.beginPath();
                    if (list.opens === "more") {
                        c.moveTo(7, 3);
                        c.lineTo(12, 8);
                        c.lineTo(7, 13);
                        c.stroke();
                        return;
                    }
                    c.moveTo(7, 2.5);
                    c.lineTo(3.6, 2.5);
                    c.arcTo(1.5, 2.5, 1.5, 4.6, 2.1);
                    c.lineTo(1.5, 12.4);
                    c.arcTo(1.5, 14.5, 3.6, 14.5, 2.1);
                    c.lineTo(11.4, 14.5);
                    c.arcTo(13.5, 14.5, 13.5, 12.4, 2.1);
                    c.lineTo(13.5, 9);
                    c.moveTo(7.5, 8.5);
                    c.lineTo(14.5, 1.5);
                    c.moveTo(10, 1.5);
                    c.lineTo(14.5, 1.5);
                    c.lineTo(14.5, 6);
                    c.stroke();
                }
            }
            Canvas {
                property color ink: Style.accent
                scale: row.isChosen && list.action === "" ? 1 : 0
                visible: scale > 0
                Behavior on scale { Spring {} }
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
