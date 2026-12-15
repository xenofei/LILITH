// The Asset browser's dialog for a collection's or a saved search's name (CORE-155, APP-157): "New
// collection", "Save search" (the current filters, stored as a `rule`) and "Rename". A modal popup
// over the window: the name field has the keyboard first, Return or Enter in it is the dialog's
// action, Escape or Cancel closes it. It makes no call: the owner (SourceList) does, on
// `submitted(name)`, and keeps it open on a refusal with `refuse(text)`, which shows the text and
// selects the name; `close()` once the call is done. While a call is out (`busy`) the action waits.
// The name and the error are plain text, elided, on one line each, whatever they hold.
//
// While it is open the shell's app-wide shortcuts wait (OpenPrompts), as for the other modal
// dialogs, and nothing typed in it reaches the browser's keys.
import QtQuick
import QtQuick.Templates as T
import Lilith.Core
import Lilith.UiKit

T.Popup {
    id: root

    // "collection" (a new one), "search" (save the filters as a new saved search) or "rename".
    property string mode: "collection"
    // For a rename: the entry's name as it is now (shown in the title).
    property string currentName
    // The refusal shown under the field, or "".
    property string error
    // A call is out: the action waits for it.
    property bool busy: false
    property var core: null

    readonly property alias nameField: nameField
    readonly property alias errorText: errorText
    readonly property alias actionButton: actionButton
    readonly property alias cancelButton: cancelButton
    readonly property string title: mode === "search" ? "Save search"
                                  : mode === "rename" ? "Rename “" + Core.shownText(currentName, 60) + "”"
                                  : "New collection"

    // The name to save, trimmed.
    signal submitted(string name)

    property bool _held: false

    // Opens it for `mode`, the field holding `name` (selected).
    function openFor(how, name, current) {
        mode = how
        currentName = current || ""
        error = ""
        busy = false
        nameField.text = name || ""
        open()
    }

    // The call was refused: says why and selects the name, the dialog staying open.
    function refuse(text) {
        busy = false
        error = text
        nameField.forceActiveFocus(Qt.TabFocusReason)
        nameField.selectAll()
    }

    function submit() {
        const name = nameField.text.trim()
        if (busy)
            return
        if (name === "") {
            refuse("Give it a name.")
            return
        }
        error = ""
        busy = true
        submitted(name)
    }

    function _hold(on) {
        if (_held !== on) {
            _held = on
            OpenPrompts.count += on ? 1 : -1
        }
    }

    Component.onDestruction: _hold(false)

    objectName: "collectionDialog"
    modal: true
    focus: true
    closePolicy: T.Popup.CloseOnEscape
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.round((parent.height - height) / 2) : 0
    width: parent ? Math.min(parent.width - 40, 420) : 420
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
        nameField.forceActiveFocus(Qt.TabFocusReason)
        nameField.selectAll()
    }
    onClosed: {
        _hold(false)
        busy = false
        error = ""
    }

    Column {
        id: column
        width: root.availableWidth
        spacing: Theme.spacing

        Accessible.role: Accessible.Dialog
        Accessible.name: root.title

        Text {
            objectName: "collectionDialogTitle"
            width: parent.width
            text: root.title
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.text
            font.pixelSize: Theme.fontSize + 1
            font.bold: true
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        LTextField {
            id: nameField
            objectName: "collectionName"
            width: parent.width
            label: "Name"
            placeholderText: "Name"
            onAccepted: root.submit()
            onTextEdited: root.error = ""
        }

        Text {
            id: errorText
            objectName: "collectionError"
            width: parent.width
            visible: text !== ""
            text: root.error
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.danger
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Row {
            spacing: Theme.spacing

            LButton {
                id: cancelButton
                objectName: "collectionCancel"
                text: "Cancel"
                onClicked: root.close()
            }

            LButton {
                id: actionButton
                objectName: "collectionAction"
                text: root.mode === "search" ? "Save" : root.mode === "rename" ? "Rename" : "Create"
                primary: true
                core: root.core
                requiresCore: true
                enabled: !root.busy
                onClicked: root.submit()
            }
        }
    }
}
