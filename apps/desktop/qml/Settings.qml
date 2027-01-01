import QtQuick
import underplay

Flickable {
    id: page
    signal forgetting()
    signal asked()
    contentHeight: about.y + about.height + 18
    boundsBehavior: Flickable.StopAtBounds
    clip: true

    readonly property var says: ({
        "fill": ["Fill the TV", "No black borders. Edges may be cut off"],
        "pointer": ["Show the pointer", "The mouse is visible on the TV"],
        "sound-here": ["Play sound here too", "The TV plays it a little later"],
        "bad-network": ["Weak Wi-Fi", "Fewer gaps, but the TV is further behind"]
    })

    Rows {
        id: rows
        x: 18
        y: 10
        width: parent.width - 36
        rowHeight: 58
        model: Object.keys(page.says).map(id => [id, page.says[id][0], "", App.waiting.includes(id) ? "Changes the next time you turn it on" : page.says[id][1]])
        switched: App.settings
        onPicked: id => App.set(id, !App.settings.includes(id))
    }
    Rows {
        id: forget
        x: 18
        y: rows.y + rows.height + 14
        width: parent.width - 36
        enabled: App.areTvsSaved && App.phase === "idle"
        model: [["forget", "Forget saved TVs", "", ""]]
        onPicked: page.forgetting()
    }
    Updates {
        id: updates
        visible: App.update !== ""
        x: 18
        y: forget.y + forget.height + 14
        width: parent.width - 36
    }
    Rows {
        id: about
        x: 18
        y: App.update !== "" ? updates.y + updates.height + 14 : updates.y
        width: parent.width - 36
        rowHeight: 58
        ink: Style.icon
        opens: "more"
        model: [["about", "Underplay " + App.version, "TV", "Free software under the GPL"]]
        onPicked: page.asked()
    }
}
