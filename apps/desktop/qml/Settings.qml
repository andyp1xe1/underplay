import QtQuick
import underplay

Flickable {
    id: page
    signal forgetting()
    signal asked()
    contentHeight: content.height + 28
    boundsBehavior: Flickable.StopAtBounds
    clip: true

    Column {
        id: content
        x: 18
        y: 10
        width: parent.width - 36
        spacing: 14

        Column {
            width: parent.width
            Rows {
                width: parent.width
                joinsBelow: true
                rowHeight: 58
                model: [["bad-network", "Larger buffer", "", App.waiting.includes("bad-network") ? "Changes the next time you turn it on" : "500 ms delay, fewer Wi-Fi dropouts"]]
                switched: App.settings
                onPicked: id => App.set(id, !App.settings.includes(id))
            }
            Rows {
                width: parent.width
                joinsAbove: true
                enabled: App.areTvsSaved && App.phase === "idle"
                model: [["forget", "Forget saved TVs", "", ""]]
                onPicked: page.forgetting()
            }
        }
        Column {
            visible: App.drivers !== "" || App.update !== ""
            width: parent.width
            Rows {
                visible: App.drivers !== ""
                width: parent.width
                joinsBelow: App.update !== ""
                rowHeight: 58
                model: [["drivers", "Install missing drivers", "", "Enables second screen and virtual speaker"]]
                blocked: App.phase === "idle" ? [] : ["drivers"]
                busy: App.drivers === "installing" ? "drivers" : ""
                onPicked: App.install()
            }
            Updates {
                visible: App.update !== ""
                joinsAbove: App.drivers !== ""
                width: parent.width
            }
        }
        Rows {
            width: parent.width
            rowHeight: 58
            ink: Style.icon
            opens: "more"
            model: [["about", "Underplay " + App.version, "TV", "Free software under the GPL"]]
            onPicked: page.asked()
        }
    }
}
