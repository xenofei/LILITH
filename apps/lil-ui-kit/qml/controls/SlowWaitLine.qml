// What a surface shows once a long call (PDF-R22) has had no outcome for CoreCall.SLOW_WAIT_MS
// (PDF-R23): "This is taking longer than usual." and one button, "Stop waiting" (`kind: "stop"`)
// or "Hide" (`kind: "hide"`). The surface sets `shown` from its call's `slow` handler (CoreCall.js)
// and clears it at the outcome; the button only sends `chosen()`, and the surface does what it
// says:
//   - "Stop waiting": the surface lets go of the wait and gives its controls back, then reads
//     again what the call changes. The call itself goes on in the core either way: the surface
//     drops it (`cancel()`) when its outcome changes nothing the user still sees, or keeps it and
//     says its outcome when it comes, for a write the user may act on meanwhile.
//   - "Hide": the line goes and the wait goes on out of sight, where the answer must still be
//     taken; the surface says the outcome where it says outcomes.
// Group role, its text as its accessible name; the text is announced as the line appears. The
// button is in the tab chain, with Enter, Return and Space; the line takes no keyboard focus.
import QtQuick
import Lilith.UiKit

Flow {
    id: root

    // "stop" or "hide": what the button does, and its words.
    property string kind: "stop"
    property bool shown: false
    // The button's accessible description; the surface may say more of what it does.
    property string buttonDescription: kind === "hide"
                                       ? "Hides this line. The answer is still shown when it comes."
                                       : "Stops waiting for the answer. The core carries on with it."

    readonly property string text: "This is taking longer than usual."
    readonly property alias button: button

    signal chosen()

    visible: shown
    width: parent ? parent.width : implicitWidth
    height: visible ? implicitHeight : 0
    spacing: Theme.spacing / 2

    Accessible.role: Accessible.Grouping
    Accessible.name: text

    onShownChanged: {
        if (shown)
            Accessible.announce(text)
    }

    Text {
        objectName: "slowWaitText"
        width: Math.min(implicitWidth, root.width)
        text: root.text
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    LButton {
        id: button
        objectName: "slowWaitButton"
        text: root.kind === "hide" ? "Hide" : "Stop waiting"
        Accessible.description: root.buttonDescription
        onClicked: root.chosen()
    }
}
