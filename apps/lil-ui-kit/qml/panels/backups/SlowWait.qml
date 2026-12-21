// A call the Backups panel waits on that is slow: once it has been `waiting` for `after` ms
// (15 s; a test sets less), "This is taking longer than usual." and, when `action` names one, a
// button ("Stop waiting") that emits `acted`. Both go when the wait ends, and the next wait counts
// its 15 s again.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.UiKit

Column {
    id: root

    property bool waiting: false
    property int after: 15000
    property string action: ""
    // The wait has passed `after`.
    property bool slow: false

    signal acted()

    readonly property alias line: line
    readonly property alias button: button

    visible: waiting && slow
    spacing: Theme.spacing

    onWaitingChanged: slow = false

    Timer {
        interval: root.after
        running: root.waiting && !root.slow
        onTriggered: root.slow = true
    }

    Text {
        id: line
        width: parent.width
        text: "This is taking longer than usual."
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    LButton {
        id: button
        visible: root.action !== ""
        text: root.action
        onClicked: root.acted()
    }
}
