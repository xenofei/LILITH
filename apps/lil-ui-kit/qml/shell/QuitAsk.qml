// The ask shown when the main window's close is held because the Backups panel's recovery sheet is
// open and "I have stored this" isn't checked (OPS-050; Appendix L "The recovery sheet"): the
// backup password is shown only once, so quitting then loses it. A modal popup over the window:
// "Back to the recovery sheet" has the keyboard first and is also what Escape does; "Quit anyway"
// closes the window for real. It says nothing of the sheet's words. While a drive is still being
// added (`sheetAwaited`: the sheet isn't there yet, and comes if the add makes the password), it
// says so in one more line.
//
// While it is open the shell's app-wide shortcuts wait (OpenPrompts), as for the other modal
// dialogs.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit

T.Popup {
    id: root

    readonly property string title: "Your recovery sheet isn't stored yet."
    readonly property string message: "LILITH shows the backup password only once. If you quit now, you can't see "
                                      + "it again, and these backups can't be restored on another PC."
    readonly property string awaitedLine: "A backup drive is still being added. If that makes the backup password, "
                                          + "the recovery sheet shows when it's done."
    // The Backups panel: while a drive is still being added there, the sheet may yet come.
    property var panel: null
    readonly property bool sheetAwaited: !!panel && panel.sheetAwaited === true
    readonly property alias awaitedText: awaitedText
    readonly property alias backButton: backButton
    readonly property alias quitButton: quitButton

    // Back to the sheet: the button, Escape, or the popup closed any other way.
    signal back()
    // "Quit anyway".
    signal quit()

    property bool _quitting: false
    property bool _held: false

    function ask() {
        _quitting = false
        open()
    }

    function _hold(on) {
        if (_held !== on) {
            _held = on
            OpenPrompts.count += on ? 1 : -1
        }
    }

    Component.onDestruction: _hold(false)

    objectName: "quitAsk"
    modal: true
    focus: true
    closePolicy: T.Popup.CloseOnEscape
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.round((parent.height - height) / 2) : 0
    width: parent ? Math.min(parent.width - 40, 480) : 480
    padding: 2 * Theme.spacing
    contentHeight: column.implicitHeight
    height: contentHeight + topPadding + bottomPadding

    T.Overlay.modal: Rectangle {
        color: Qt.rgba(0, 0, 0, 0.5)
    }

    background: Rectangle {
        color: Theme.surface
        border.color: Theme.surfaceRaised
        radius: Theme.radius
    }

    onOpened: {
        _hold(true)
        backButton.forceActiveFocus(Qt.TabFocusReason)
    }
    onClosed: {
        _hold(false)
        if (_quitting)
            quit()
        else
            back()
    }

    Column {
        id: column
        width: root.availableWidth
        spacing: Theme.spacing

        Accessible.role: Accessible.Dialog
        Accessible.name: root.title

        Text {
            width: parent.width
            text: root.title
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.text
            font.pixelSize: Theme.fontSize + 1
            font.bold: true
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        Text {
            width: parent.width
            text: root.message
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.text
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            id: awaitedText
            width: parent.width
            visible: root.sheetAwaited
            text: root.awaitedLine
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.text
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Flow {
            width: parent.width
            spacing: Theme.spacing

            LButton {
                id: backButton
                primary: true
                text: "Back to the recovery sheet"
                onClicked: root.close()
            }

            LButton {
                id: quitButton
                text: "Quit anyway"
                onClicked: {
                    root._quitting = true
                    root.close()
                }
            }
        }
    }
}
