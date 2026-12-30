import QtQuick
import QtQuick.Window
import cordless

Window {
    id: window
    width: 360
    height: 440
    visible: true
    title: "Cordless"
    flags: Qt.Window | Qt.FramelessWindowHint
    color: "transparent"

    property bool isQuitting: false

    function open() {
        show();
        raise();
        requestActivate();
    }

    onClosing: close => {
        if (!isQuitting && tray.item?.available && App.phase !== "idle") {
            close.accepted = false;
            hide();
            if (App.isFirstHide()) tray.item.showMessage("Still showing", "To turn it off, click ^ next to the clock, then Cordless.");
        }
    }

    Connections {
        target: App
        function onCalled() { window.open() }
        function onPhaseChanged() { if (App.phase === "code") window.open() }
        function onHasProblemChanged() {
            if (App.hasProblem && !window.visible) tray.item.showMessage(App.problem, App.advice);
        }
    }
    Loader {
        id: tray
        active: Qt.platform.os === "windows"
        source: "Tray.qml"
    }
    Connections {
        target: tray.item
        function onOpened() { window.open() }
        function onQuit() {
            window.isQuitting = true;
            Qt.quit();
        }
    }

    component Page: Item {
        property bool isCurrent: false
        anchors.fill: parent
        anchors.topMargin: 52
        opacity: isCurrent ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { NumberAnimation { duration: 160 } }
    }

    Rectangle {
        anchors.fill: parent
        radius: 12
        color: Style.back
        Behavior on color { ColorAnimation { duration: 160 } }

        Page {
            isCurrent: App.opened === ""
            Devices { anchors.fill: parent }
        }
        Page {
            isCurrent: App.opened !== ""
            Device { anchors.fill: parent }
        }
        Header {
            width: parent.width
            onDragged: window.startSystemMove()
            onClosed: window.close()
        }
        Code {
            anchors.fill: parent
            radius: 12
        }
        Sheet {
            anchors.fill: parent
            radius: 12
            isShown: App.hasProblem
            title: App.problem
            line: App.advice
            onIsShownChanged: if (isShown) forceActiveFocus()
            onClosed: App.dismiss()
        }
    }

    Component.onCompleted: App.begin()
}
