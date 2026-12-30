import QtQuick
import QtQuick.Controls.Basic

// Qt keeps `hovered` true for disabled buttons.
AbstractButton {
    readonly property bool isOver: enabled && hovered
}
