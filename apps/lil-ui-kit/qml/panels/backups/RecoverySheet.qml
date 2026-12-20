// The recovery sheet (OPS-050; Appendix L "The recovery sheet"): shown once, in the Backups panel,
// after the add that made the backup password. The title, what to do with it, the sheet's text as
// the core made it, "Print", "Save as a file", the check box "I have stored this", and "Close",
// which stays off until the box is checked. Its layout is plain, for the owner to judge.
//
// The text lives only in `text`, set by the panel from the add's answer, and in the Text that shows
// it: nothing logs it, announces it or hands it to any other item. `close()` clears it before
// `closed()`, and the panel then destroys the sheet (a Loader), so no property outlives it.
//
// Printing and saving go through `sheetOut`, the panel's: an object with `print(text)` and
// `save(text, suggestedName)`, each true when it started. The kit has neither yet, so with no
// `sheetOut` (or one without the function) each button stays off.
import QtQuick
import Lilith.UiKit

Column {
    id: root

    // The sheet's text (`recovery_sheet.text`), "" once closed.
    property string text
    property var sheetOut: null

    signal closed()

    readonly property bool canPrint: !!sheetOut && typeof sheetOut.print === "function"
    readonly property bool canSave: !!sheetOut && typeof sheetOut.save === "function"
    readonly property string suggestedName: "LILITH recovery sheet.txt"
    readonly property alias sheetText: sheetText
    readonly property alias printButton: printButton
    readonly property alias saveButton: saveButton
    readonly property alias storedBox: storedBox
    readonly property alias closeButton: closeButton

    spacing: Theme.spacing

    function close() {
        if (!storedBox.checked)
            return
        text = ""
        closed()
    }

    // The first control, for the panel to give the keyboard to.
    function focusFirst() {
        (canPrint ? printButton : canSave ? saveButton : storedBox).forceActiveFocus(Qt.TabFocusReason)
    }

    Text {
        width: parent.width
        text: "Your recovery sheet"
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize + 2
        font.bold: true
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    Text {
        width: parent.width
        text: "This is the only time LILITH shows this password. Print it or save it somewhere off this PC before you close this."
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Rectangle {
        width: parent.width
        height: sheetText.implicitHeight + 2 * Theme.spacing
        radius: Theme.radius
        color: Theme.bg
        border.color: Theme.surfaceRaised
        border.width: 1

        Text {
            id: sheetText
            x: Theme.spacing
            y: Theme.spacing
            width: parent.width - 2 * Theme.spacing
            text: root.text
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }

    Flow {
        width: parent.width
        spacing: Theme.spacing

        LButton {
            id: printButton
            text: "Print"
            enabled: root.canPrint
            onClicked: root.sheetOut.print(root.text)
        }

        LButton {
            id: saveButton
            text: "Save as a file"
            enabled: root.canSave
            onClicked: root.sheetOut.save(root.text, root.suggestedName)
        }
    }

    LCheckBox {
        id: storedBox
        text: "I have stored this"
    }

    LButton {
        id: closeButton
        primary: true
        text: "Close"
        enabled: storedBox.checked
        onClicked: root.close()
    }
}
