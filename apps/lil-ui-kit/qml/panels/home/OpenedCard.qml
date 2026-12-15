// Home's "Opened" card (P4a-R21): why the last link LILITH doesn't open at all was refused ("This
// link isn't one LILITH opens: …", APP-020; a `.lilref` file's refusal; a file that isn't on this
// PC), where there is nothing to inspect. Every other open request (a `lil:open/` link, a raw
// `lil://` ref, a `.lilref` file, a file path, an agent's `ui.show` or `open_in`) no longer comes
// here: since plan 4c (Task 20) the shell has the core resolve it and the Inspector shows the
// outcome (ShellWindow.openTarget, OpenNote). It sits at the top of Home; the shell hands it each
// refusal and opens Home.
//
// The refusal is shown as text only: nothing is fetched, loaded or run from it (AI-222). It goes
// through shownLinkText (P4a-R8, P4a-R9), so control, bidi and zero-width characters are removed or
// marked, what may be a deny token is cut in every spelling a toast or a URL decoder produces (a
// token split by a visible mark or written in fullwidth digits still shows), and it is shown as
// plain text. Its action is Dismiss.
import QtQuick
import Lilith.Core
import Lilith.UiKit

LCard {
    id: root

    // The card's title: "Link refused".
    property string heading: "Link refused"
    // Why the link was refused, as shown.
    property string message
    readonly property alias dismissButton: dismissButton

    // A refusal came: the panel brings the card into view.
    signal opened()
    // Dismiss hid the card; `hadFocus`: its button had the keyboard focus, which needs somewhere to go.
    signal dismissed(bool hadFocus)

    function showRefused(text) {
        message = shown(text, 300)
        visible = true
        opened()
    }

    // lil_qt::args::shown_outside, from the bridge itself (whatever core the shell was given).
    function shown(text, max) {
        return Core.shownLinkText(String(text), max)
    }

    visible: false
    title: heading
    width: 420

    Column {
        id: column
        width: parent.width
        spacing: Theme.spacing

        Text {
            width: parent.width
            text: root.message
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            wrapMode: Text.WrapAnywhere
            textFormat: Text.PlainText
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        LButton {
            id: dismissButton
            text: "Dismiss"
            onClicked: {
                const hadFocus = activeFocus
                root.visible = false
                root.dismissed(hadFocus)
            }
        }
    }
}
