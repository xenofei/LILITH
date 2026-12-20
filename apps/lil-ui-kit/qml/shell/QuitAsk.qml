// The ask shown when the main window's close (or the session's end) is held because the Backups
// panel's recovery sheet is open and "I have stored this" isn't checked, or because a drive is
// still being added there (OPS-050; Appendix L "The recovery sheet"). A modal popup over the
// window: its first button has the keyboard and is also what Escape does; "Quit anyway" closes the
// window for real. It says nothing of the sheet's words. Its words follow what is going on
// (`form`):
// - "sheet": the sheet is open; quitting loses the password, which is shown only once;
// - "first": an add is running and no destination was listed when the hold started, so the add
//   likely makes the password: the sheet's words, and one more line saying the sheet is coming;
// - "adding": an add is running and a destination was listed then (the password exists): quitting
//   doesn't stop the add, which the core finishes; but at a logoff or shutdown (`sessionEnd`)
//   Windows ends the core too, so the add stops and must be made again;
// - "confirmation": the add still waits for its confirmation: quitting (or the session's end)
//   means it isn't added, and the first button goes to Confirmations (the shell's onBack).
// When the panel's reason to hold ends while it is open (the add ends with no sheet, fails, or the
// sheet is stored), it closes by itself, quitting nothing and going nowhere.
//
// While it is open the shell's app-wide shortcuts wait (OpenPrompts), as for the other modal
// dialogs.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit

T.Popup {
    id: root

    // The Backups panel (the shell sets it as the ask opens).
    property var panel: null
    // The panel listed a destination when the hold started.
    property bool destinationAtHold: false
    // Held at a logoff or shutdown, not at a close.
    property bool sessionEnd: false
    readonly property bool sheetShown: !!panel && !!panel.sheetLoader.item
    readonly property bool sheetAwaited: !!panel && panel.sheetAwaited === true && !sheetShown
    readonly property string form: !sheetAwaited ? "sheet"
                                   : panel.awaitedConfirmation !== "" ? "confirmation"
                                   : destinationAtHold ? "adding" : "first"
    readonly property string title: form === "sheet" || form === "first" ? "Your recovery sheet isn't stored yet."
                                                                         : "A backup drive is still being added."
    readonly property string message: form === "confirmation"
                                      ? (sessionEnd ? "It's waiting for your answer in Confirmations. If Windows signs "
                                                      + "out or shuts down now, it isn't added: add it again later."
                                                    : "It's waiting for your answer in Confirmations. If you quit now, "
                                                      + "it isn't added: add it again later.")
                                      : form === "adding"
                                      ? (sessionEnd ? "Signing out or shutting down now stops it before it's done: add "
                                                      + "the drive again later."
                                                    : "If you quit now, LILITH still finishes adding it, and Backups "
                                                      + "shows it next time.")
                                      : "LILITH shows the backup password only once. If you quit now, you can't see "
                                        + "it again, and these backups can't be restored on another PC."
    readonly property string awaitedLine: "A backup drive is still being added. If that makes the backup password, "
                                          + "the recovery sheet shows when it's done."
    readonly property string backText: form === "confirmation" ? "Back to Confirmations"
                                       : form === "adding" ? "Back to Backups" : "Back to the recovery sheet"
    readonly property alias awaitedText: awaitedText
    readonly property alias backButton: backButton
    readonly property alias quitButton: quitButton

    // Back to the sheet: the button, Escape, or the popup closed any other way.
    signal back()
    // "Quit anyway".
    signal quit()

    property bool _quitting: false
    property bool _dismissed: false
    property bool _held: false

    function ask(atSessionEnd) {
        hold(atSessionEnd)
        _quitting = false
        _dismissed = false
        open()
    }

    // A hold, the first or a newer one while the ask is open: its words follow the newest.
    function hold(atSessionEnd) {
        sessionEnd = atSessionEnd === true
        destinationAtHold = !!panel && panel.hasDestination === true
    }

    // The reason to hold ended: closed, with no quit and no Back.
    Connections {
        target: root.panel
        ignoreUnknownSignals: true
        function onSheetPendingChanged() {
            if (root.visible && !root.panel.sheetPending) {
                root._dismissed = true
                root.close()
            }
        }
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
        else if (!_dismissed)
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
            visible: root.form === "first"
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
                text: root.backText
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
