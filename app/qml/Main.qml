import QtQuick
import QtQuick.Window
import cordless

Window {
    id: window
    width: 380
    height: 440
    minimumWidth: 340
    minimumHeight: 400
    visible: true
    title: "Cordless"
    color: Style.back

    component Page: Item {
        property bool isCurrent: false
        anchors.fill: parent
        opacity: isCurrent ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { NumberAnimation { duration: 160 } }
    }

    Page {
        isCurrent: App.page === "choose"
        Choose { anchors.fill: parent }
    }
    Page {
        isCurrent: App.page === "code"
        Code { anchors.fill: parent }
    }
    Page {
        isCurrent: App.page === "showing"
        Showing { anchors.fill: parent }
    }

    Component.onCompleted: App.begin()
}
