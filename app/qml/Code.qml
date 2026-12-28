import QtQuick
import QtQuick.Controls.Basic
import cordless

Rectangle {
    id: dialog
    readonly property bool isShown: App.phase === "code"
    readonly property int digits: 4

    color: Style.isDark ? "#a0000000" : "#66000000"
    opacity: isShown ? 1 : 0
    visible: opacity > 0
    Behavior on opacity { NumberAnimation { duration: 160 } }
    onIsShownChanged: if (isShown) { field.clear(); field.forceActiveFocus() }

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
        scale: dialog.isShown ? 1 : 0.94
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
                    text: App.isPin ? "Enter the code" : "Enter the password"
                    color: Style.ink
                    font.pixelSize: 16
                    font.weight: Font.DemiBold
                }
                Text {
                    width: parent.width
                    leftPadding: 30
                    rightPadding: 30
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideMiddle
                    text: App.isPin ? App.target + " is showing it" : "AirPlay password of " + App.target
                    color: Style.quiet
                    font.pixelSize: 13
                }
            }
            Item {
                width: parent.width
                height: 58
                Row {
                    visible: App.isPin
                    anchors.horizontalCenter: parent.horizontalCenter
                    spacing: 9
                    Repeater {
                        model: dialog.digits
                        Rectangle {
                            required property int index
                            width: 48
                            height: 58
                            radius: 10
                            color: Style.field
                            border.width: index === field.text.length ? 2 : 0
                            border.color: Style.accent
                            Text {
                                anchors.centerIn: parent
                                text: field.text[parent.index] ?? ""
                                color: Style.ink
                                font.pixelSize: 25
                                font.weight: Font.Medium
                            }
                        }
                    }
                }
                TextField {
                    id: field
                    anchors.centerIn: parent
                    width: App.isPin ? 220 : parent.width - 48
                    height: App.isPin ? 58 : 42
                    opacity: App.isPin ? 0 : 1
                    color: Style.ink
                    font.pixelSize: 16
                    echoMode: App.isPin ? TextInput.Normal : TextInput.Password
                    maximumLength: App.isPin ? dialog.digits : 128
                    validator: RegularExpressionValidator { regularExpression: App.isPin ? /[0-9]*/ : /.*/ }
                    background: Rectangle {
                        radius: 9
                        color: Style.field
                        border.width: 2
                        border.color: Style.accent
                    }
                    onTextEdited: if (App.isPin && text.length === dialog.digits) App.enter(text)
                    onAccepted: if (text !== "") App.enter(text)
                    Keys.onEscapePressed: App.turn(false)
                }
            }
        }
        Round {
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 9
            sign: "close"
            onClicked: App.turn(false)
        }
    }
}
