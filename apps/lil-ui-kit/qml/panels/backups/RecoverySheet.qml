// The recovery sheet (OPS-050; Appendix L "The recovery sheet"): shown once, in the Backups panel,
// after the add that made the backup password. The title, what to do with it, the sheet's text as
// the core made it, "Print", "Save as a file", the check box "I have stored this", and "Close",
// which stays off until the box is checked. Its layout is plain, for the owner to judge.
//
// The text lives only in `text`, set by the panel from the add's answer, and in the Text that shows
// it: nothing logs it, announces it or hands it to any other item. `close()` clears it before
// `closed()`, and the panel then destroys the sheet (a Loader), so no property outlives it.
//
// Printing and saving go through `sheetOut`, the panel's (Lilith.Shim's SheetOut in the app, a fake
// in the tests): `print(text, window)`, true when the page went to the printer (false for a cancel
// too, so a false says only "Nothing was printed."), and `writeTo(url, text)`, true when the file is
// in place. "Save as a file" first asks where with a FileDialog, suggesting `suggestedName` in the
// Documents folder. With no `sheetOut`, or one without the function, the button stays off.
import QtCore
import QtQuick
import QtQuick.Dialogs
import Lilith.UiKit

Column {
    id: root

    // The sheet's text (`recovery_sheet.text`), "" once closed.
    property string text
    property var sheetOut: null
    // The name the save dialog suggests (the panel's).
    property string suggestedName
    // What the last print or save said, "" for nothing.
    property string outcome: ""

    signal closed()

    // "I have stored this" is checked: the shell lets the app quit without asking.
    readonly property bool stored: storedBox.checked
    readonly property bool canPrint: !!sheetOut && typeof sheetOut.print === "function"
    readonly property bool canSave: !!sheetOut && typeof sheetOut.writeTo === "function"
    readonly property alias sheetText: sheetText
    readonly property alias printButton: printButton
    readonly property alias saveButton: saveButton
    readonly property alias storedBox: storedBox
    readonly property alias closeButton: closeButton
    readonly property alias outcomeText: outcomeText
    readonly property alias saveDialog: saveDialog

    spacing: Theme.spacing

    function close() {
        if (!storedBox.checked)
            return
        text = ""
        closed()
    }

    function printSheet() {
        outcome = ""
        if (!sheetOut.print(text, Window.window))
            outcome = "Nothing was printed."
    }

    function chooseFile() {
        outcome = ""
        if (saveDialog.item)
            (saveDialog.item as FileDialog).open()
        else
            saveDialog.active = true
    }

    // Writes the sheet to `file`, the file: URL the dialog gave.
    function saveTo(file) {
        outcome = sheetOut.writeTo(file, text) ? "" : "The sheet wasn't saved. Pick another folder, then try again."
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
            onClicked: root.printSheet()
        }

        LButton {
            id: saveButton
            text: "Save as a file"
            enabled: root.canSave
            onClicked: root.chooseFile()
        }
    }

    Text {
        id: outcomeText
        width: parent.width
        visible: text !== ""
        text: root.outcome
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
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

    Loader {
        id: saveDialog
        active: false
        sourceComponent: FileDialog {
            title: "Save as a file"
            fileMode: FileDialog.SaveFile
            nameFilters: ["Text (*.txt)"]
            defaultSuffix: "txt"
            onAccepted: root.saveTo(selectedFile)
            // Set once: a binding would set the file again each time you change folder.
            Component.onCompleted: {
                currentFolder = StandardPaths.writableLocation(StandardPaths.DocumentsLocation)
                selectedFile = String(currentFolder) + "/" + encodeURIComponent(root.suggestedName)
            }
        }
        onLoaded: item.open()
    }
}
