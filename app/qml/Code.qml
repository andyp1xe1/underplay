import QtQuick
import QtQuick.Controls.Basic
import cordless

Sheet {
    id: dialog
    readonly property int digits: 4

    isShown: App.phase === "code"
    title: App.isPin ? "Enter the code" : "Enter the password"
    line: App.isPin ? App.target + " is showing it" : "AirPlay password of " + App.target
    onIsShownChanged: if (isShown) { field.clear(); field.forceActiveFocus() }
    onClosed: App.turn(false)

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
        }
    }
}
