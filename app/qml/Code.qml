import QtQuick
import QtQuick.Controls.Basic
import cordless

Item {
    id: page
    readonly property int digits: 4

    onVisibleChanged: if (visible) { field.clear(); field.forceActiveFocus() }

    function send() {
        if (field.text !== "" && !App.isChecking)
            App.enter(field.text);
    }

    Column {
        anchors.centerIn: parent
        width: parent.width - 48
        spacing: 18
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            text: (App.isPin ? "Enter the code on " : "Enter the password of ") + App.current
            color: Style.ink
            font.pixelSize: 19
            font.weight: Font.DemiBold
        }
        Item {
            width: parent.width
            height: 60
            opacity: App.isChecking ? 0.45 : 1
            Row {
                visible: App.isPin
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 10
                Repeater {
                    model: page.digits
                    Rectangle {
                        required property int index
                        width: 50
                        height: 60
                        radius: 10
                        color: Style.raised
                        border.width: index === field.text.length && !App.isChecking ? 2 : 0
                        border.color: Style.accent
                        Text {
                            anchors.centerIn: parent
                            text: field.text[parent.index] ?? ""
                            color: Style.ink
                            font.pixelSize: 26
                            font.weight: Font.Medium
                        }
                    }
                }
            }
            TextField {
                id: field
                anchors.centerIn: parent
                width: App.isPin ? 230 : parent.width
                height: App.isPin ? 60 : 42
                opacity: App.isPin ? 0 : 1
                enabled: !App.isChecking
                color: Style.ink
                font.pixelSize: 16
                echoMode: App.isPin ? TextInput.Normal : TextInput.Password
                maximumLength: App.isPin ? page.digits : 128
                validator: RegularExpressionValidator { regularExpression: App.isPin ? /[0-9]*/ : /.*/ }
                background: Rectangle {
                    radius: 9
                    color: Style.raised
                    border.width: 2
                    border.color: Style.accent
                }
                onTextEdited: if (App.isPin && text.length === page.digits) page.send()
                onAccepted: page.send()
            }
        }
        Item {
            width: parent.width
            height: 38
            Spinner {
                anchors.centerIn: parent
                ink: Style.ink
                visible: App.isChecking
            }
            Push {
                anchors.horizontalCenter: parent.horizontalCenter
                text: "Cancel"
                visible: !App.isChecking
                enabled: !App.isStopping
                onClicked: App.stop()
            }
        }
    }
}
