import QtQuick

// Every movement. It goes a little too far and comes back.
NumberAnimation {
    duration: 280
    easing.type: Easing.OutBack
    easing.overshoot: 1.4
}
