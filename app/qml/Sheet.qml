import QtQuick
import cordless

Rectangle {
    id: sheet
    property bool isShown: false
    property string title
    property string line
    property bool isWrong: false
    default property alias extra: content.data
    signal closed()

    color: Style.isDark ? "#a0000000" : "#66000000"
    opacity: isShown ? 1 : 0
    visible: opacity > 0
    Behavior on opacity { NumberAnimation { duration: 160 } }
    Keys.onEscapePressed: closed()

    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
    }
    Rectangle {
        anchors.centerIn: parent
        width: 296
        height: content.implicitHeight + 52
        radius: 14
        color: Style.sheet
        scale: sheet.isShown ? 1 : 0.94
        Behavior on scale { NumberAnimation { duration: 180; easing.type: Easing.OutCubic } }

        Column {
            id: content
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            spacing: 20
            Column {
                width: parent.width
                spacing: 5
                Text {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    text: sheet.title
                    color: Style.ink
                    font.pixelSize: 16
                    font.weight: Font.DemiBold
                }
                Text {
                    width: parent.width
                    leftPadding: 30
                    rightPadding: 30
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    text: sheet.line
                    color: sheet.isWrong ? Style.bad : Style.quiet
                    font.pixelSize: 13
                }
            }
        }
        Round {
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 9
            sign: "close"
            onClicked: sheet.closed()
        }
    }
}
