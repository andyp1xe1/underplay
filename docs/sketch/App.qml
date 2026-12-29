import QtQuick
import QtQuick.Window
Window { id: w; width: 380; height: 420; minimumWidth: 340; minimumHeight: 380; visible: true; title: "Cordless"
    color: v.color
    View { id: v; accent: "#3a944a"; anchors.fill: parent; live: true; dark: Application.styleHints.colorScheme !== Qt.Light; tvs: []
        Timer { interval: 900; running: true; onTriggered: v.tvs = [["Living Room", "Apple TV", "tv"]] }
        Timer { interval: 1700; running: true; onTriggered: v.tvs = [["Living Room", "Apple TV", "tv"], ["Hall", "Samsung TV", "tv"], ["MacBook Pro", "Mac", "mac"]] } } }
