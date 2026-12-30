import QtQuick
import underplay

Sheet {
    id: dialog
    readonly property string phase: App.phase

    isShown: ["code", "checking", "wrong"].includes(phase)
    title: App.isPin ? "Enter the code" : "Enter the password"
    line: phase === "checking" ? "Checking"
        : field.isWrong ? (App.isPin ? "Wrong code. Try again" : "Wrong password. Try again")
        : App.isPin ? App.target + " is showing it" : "AirPlay password of " + App.target
    isWrong: field.isWrong
    onIsShownChanged: if (isShown) { field.clear(); field.isWrong = false; field.forceActiveFocus() }
    onPhaseChanged: if (phase === "wrong") field.reject()
    onClosed: App.turn(false)

    Entry {
        id: field
        anchors.horizontalCenter: parent.horizontalCenter
        width: App.isPin ? implicitWidth : parent.width - 48
        digits: App.isPin ? 4 : 0
        pattern: App.isPin ? /[0-9]{4}/ : /.+/
        readOnly: dialog.phase === "checking"
        onEntered: text => App.enter(text)
    }
}
