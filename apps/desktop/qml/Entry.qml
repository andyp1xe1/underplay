import QtQuick
import QtQuick.Templates as T
import underplay

// Text field that accepts `pattern`. With `digits`, each one has its own box.
T.TextField {
    id: field
    property int digits: 0
    property var pattern: /.+/
    property bool isWrong: false
    readonly property bool hasBoxes: digits > 0
    readonly property color edge: isWrong ? Style.bad : Style.accent
    signal entered(string text)

    function reject() {
        isWrong = true;
        shake.restart();
    }
    function submit() {
        if (acceptableInput && !readOnly) entered(text);
    }

    implicitWidth: background.implicitWidth
    implicitHeight: hasBoxes ? 58 : 42
    leftPadding: 13
    rightPadding: 13
    verticalAlignment: TextInput.AlignVCenter
    color: hasBoxes ? "transparent" : isWrong ? Style.bad : Style.ink
    selectionColor: hasBoxes ? "transparent" : Style.accent
    selectedTextColor: hasBoxes ? "transparent" : Style.accentInk
    selectByMouse: !hasBoxes
    font.pixelSize: 16
    opacity: readOnly ? Style.dimmed : 1
    echoMode: hasBoxes ? TextInput.Normal : TextInput.Password
    inputMethodHints: hasBoxes ? Qt.ImhDigitsOnly : Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
    maximumLength: hasBoxes ? digits : 128
    validator: RegularExpressionValidator { regularExpression: field.pattern }
    cursorDelegate: Rectangle {
        width: 1.5
        color: Style.ink
        visible: !field.hasBoxes && field.activeFocus && !field.readOnly
    }
    onCursorPositionChanged: if (hasBoxes) cursorPosition = length
    onTextEdited: {
        isWrong = false;
        if (hasBoxes) submit();
    }
    onAccepted: if (!hasBoxes) submit()

    transform: Translate { id: place }
    SequentialAnimation {
        id: shake
        loops: 3
        NumberAnimation { target: place; property: "x"; to: -7; duration: 45; easing.type: Easing.OutQuad }
        NumberAnimation { target: place; property: "x"; to: 7; duration: 70; easing.type: Easing.InOutQuad }
        NumberAnimation { target: place; property: "x"; to: 0; duration: 45; easing.type: Easing.InQuad }
        onFinished: field.clear()
    }

    background: Item {
        implicitWidth: field.hasBoxes ? boxes.implicitWidth : 220
        Rectangle {
            visible: !field.hasBoxes
            anchors.fill: parent
            radius: 9
            color: Style.control
            border.width: 2
            border.color: field.edge
        }
        Row {
            id: boxes
            visible: field.hasBoxes
            anchors.centerIn: parent
            spacing: 9
            Repeater {
                model: field.digits
                Rectangle {
                    required property int index
                    width: 48
                    height: 58
                    radius: 10
                    color: Style.control
                    border.width: field.isWrong || field.activeFocus && index === field.length ? 2 : 0
                    border.color: field.edge
                    Text {
                        anchors.centerIn: parent
                        text: field.text[parent.index] ?? ""
                        color: field.isWrong ? Style.bad : Style.ink
                        font.pixelSize: 25
                        font.weight: Font.Medium
                    }
                }
            }
        }
    }
}
