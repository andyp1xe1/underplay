import QtQuick
import QtQuick.Window
import underplay

Window {
    id: window
    width: 360
    height: 440
    visible: true
    title: "Underplay"
    flags: Qt.Window | Qt.FramelessWindowHint
    color: "transparent"

    property bool isQuitting: false

    function open() {
        show();
        raise();
        requestActivate();
    }

    onClosing: close => {
        if (!isQuitting && tray.item?.isThere && App.phase !== "idle") {
            close.accepted = false;
            hide();
            if (App.isFirstHide()) tray.item.tell("Still showing", "To turn it off, click ^ next to the clock, then Underplay.");
        }
    }

    Connections {
        target: App
        function onCalled() { window.open() }
        function onPhaseChanged() { if (App.phase === "code") window.open() }
        function onHasProblemChanged() {
            if (App.hasProblem && !window.visible) tray.item.tell(App.problem, App.advice);
        }
    }
    Loader {
        id: tray
        source: App.tray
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
        id: page
        property bool isCurrent: false
        property int from: 20
        anchors.fill: parent
        anchors.topMargin: 52
        opacity: isCurrent ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { Fade {} }
        transform: Translate {
            x: page.isCurrent ? 0 : page.from
            Behavior on x { Spring {} }
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: 12
        color: Style.back
        Behavior on color { Tint {} }

        Page {
            isCurrent: App.page === "tvs"
            from: -20
            Devices { anchors.fill: parent }
        }
        Page {
            isCurrent: App.page === "tv"
            Device { anchors.fill: parent }
        }
        Page {
            isCurrent: App.page === "settings"
            Settings {
                anchors.fill: parent
                onForgetting: forget.isShown = true
                onAsked: about.isShown = true
            }
        }
        Header {
            width: parent.width
            onDragged: window.startSystemMove()
            onClosed: window.close()
            onAsked: about.isShown = true
        }
        About {
            id: about
            anchors.fill: parent
            radius: 12
        }
        Sheet {
            id: forget
            anchors.fill: parent
            radius: 12
            title: "Forget saved TVs?"
            line: "They ask for a code or for your permission again."
            onIsShownChanged: if (isShown) forceActiveFocus()
            onClosed: isShown = false
            Push {
                anchors.horizontalCenter: parent.horizontalCenter
                isMain: true
                text: "Forget"
                onClicked: {
                    App.forget();
                    forget.isShown = false;
                }
            }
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
