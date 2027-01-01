// The button on a take's picture in Review's Grid (Appendix J "Large pictures"): opens the take in
// the picture window. An icon of two corners drawn apart, on a backing that shows over any picture,
// 28 px to hit. A button to a screen reader (its press action does it) and to the pointer, but no tab
// stop: the grid is one, and Enter does the same there. The press is its own: the cell under it takes
// no click from it.
import QtQuick
import Lilith.UiKit

Rectangle {
    id: root

    readonly property bool hovered: area.containsMouse

    signal clicked()

    objectName: "openInWindow"
    width: 28
    height: 28
    radius: Theme.radius
    color: area.pressed ? Theme.surface : Theme.bg
    border.width: 1
    border.color: area.containsMouse ? Theme.accent : Theme.textMuted

    Accessible.role: Accessible.Button
    Accessible.name: "Open in its own window"
    Accessible.onPressAction: clicked()

    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        onClicked: root.clicked()
    }

    Loader {
        anchors.fill: parent
        active: area.containsMouse
        sourceComponent: PlainToolTip {
            visible: true
            text: "Open in its own window (Enter)"
        }
    }

    // The corner at the top right and the one at the bottom left.
    Repeater {
        model: 2
        Item {
            required property int index
            x: 8
            y: 8
            width: 12
            height: 12
            rotation: index * 180

            Rectangle {
                anchors.right: parent.right
                width: 8
                height: 2
                color: Theme.text
            }
            Rectangle {
                anchors.right: parent.right
                width: 2
                height: 8
                color: Theme.text
            }
        }
    }
}
