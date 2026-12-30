// The Libraries panel's right column (APP-078, Appendix J "Libraries"): the selected resource, its
// name, kind, id, scope and when it was updated, Rename, Delete and "Show in Explorer", and its
// `data` as read-only formatted JSON. It shows what the panel gives it and says what is pressed; the
// panel makes the calls. Every string from the workspace goes through Core.shownText (the data line by
// line, so its formatting stays) and is drawn as plain text. What comes with LILITH has no file of
// yours: it offers none of the three.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.UiKit
import "../diagnostics/DiagnosticsText.js" as Words

Item {
    id: root

    required property var core
    // The selected row of resource.list ({kind, id, name, scope, updated}), or null.
    property var row: null
    // resource.get's `structured` for it ({resource, path, scope}), or null until it has come.
    property var detail: null
    // Why it couldn't be read, in words; "" when it could.
    property string problem
    // The kind's name, as the kinds list says it.
    property string kindLabel
    // A rename is out: the name field and its buttons wait.
    property bool renaming: false
    // The kind has a resource to choose.
    property bool hasRows: false

    // The longest a data line is shown, and the most lines.
    readonly property int lineChars: 2000
    readonly property int maxLines: 5000

    // The name, or the id when the name is blank, so it never reads as nothing.
    readonly property string nameText: {
        if (!row)
            return ""
        const name = detail ? detail.resource.name : row.name
        return Words.shown(core, typeof name === "string" && name.trim() !== "" ? name : row.id, 200)
    }
    readonly property string scopeText: !row ? "" : row.scope === "workspace" ? "Workspace" : row.scope === "personal" ? "Personal"
                                                    : shipped ? "Comes with LILITH" : Words.shown(core, row.scope, 40)
    // Part of LILITH itself: it can't be renamed or deleted, and there is no file to show.
    readonly property bool shipped: !!row && row.scope === "shipped"
    // The data as it is shown.
    readonly property string dataText: detail ? formatted(detail.resource.data) : ""
    // The data holds an integer JavaScript can't hold exactly: it is shown rounded.
    readonly property bool roundedNumbers: !!detail && hasRoundedNumbers(detail.resource.data)

    readonly property alias renameButton: renameButton
    readonly property alias deleteButton: deleteButton
    readonly property alias explorerButton: explorerButton
    readonly property alias nameField: nameField
    readonly property alias saveNameButton: saveNameButton
    readonly property alias cancelNameButton: cancelNameButton
    readonly property alias dataView: dataView
    readonly property alias problemLine: problemLine
    readonly property alias roundedLine: roundedLine
    readonly property alias noneLine: noneLine
    readonly property alias editing: renameRow.visible

    signal renameAsked(string name)
    signal deleteAsked()
    signal explorerAsked()

    // `data` as formatted JSON, each line through Core.shownText: JSON.stringify writes the controls
    // inside strings as escapes, so every line break here is the formatting's own.
    function formatted(data) {
        const lines = JSON.stringify(data === undefined ? null : data, null, 2).split("\n")
        const shown = lines.slice(0, maxLines).map(line => Words.shown(core, line, lineChars))
        if (lines.length > maxLines)
            shown.push("… " + (lines.length - maxLines) + " more lines aren't shown here.")
        return shown.join("\n")
    }

    // Whether `data` holds, at any depth, an integer past 2^53: JSON parsing has rounded it, so it
    // can't be shown or sent back as it is.
    function hasRoundedNumbers(data) {
        const stack = [data]
        while (stack.length > 0) {
            const v = stack.pop()
            if (typeof v === "number") {
                if (Number.isInteger(v) && !Number.isSafeInteger(v))
                    return true
            } else if (v !== null && typeof v === "object") {
                for (const k in v)
                    stack.push(v[k])
            }
        }
        return false
    }

    // A row's key: its scope, kind and id.
    function key(r) {
        return r ? r.scope + "/" + r.kind + "/" + r.id : ""
    }

    function startRename() {
        nameField.text = detail ? detail.resource.name : row.name
        _editingKey = key(row)
        _editing = true
        nameField.selectAll()
        nameField.forceActiveFocus(Qt.TabFocusReason)
    }

    // Whether the name field or its buttons have the keyboard.
    function renameHasFocus() {
        return nameField.activeFocus || saveNameButton.activeFocus || cancelNameButton.activeFocus
    }

    // The rename is over. The keyboard goes back to Rename only if it was in the rename; anywhere else
    // (the list, another panel) it stays. While the call is out the field is disabled and the active
    // focus leaves it: to the dock's Loader (a focus scope) in the shell, to the window's root item in
    // a bare test window. When the answer comes, the panel's `busy = false` enables the field again
    // before this runs and the field takes its focus back, in both settings, so renameHasFocus() is
    // what decides. One case more: the window has no keyboard focus item at all (the user is in
    // another application) and the rename still holds the focus within the panel; Rename takes it
    // then, so the keyboard doesn't come back on the hidden field.
    function endRename() {
        const kept = nameField.focus || saveNameButton.focus || cancelNameButton.focus
        const back = renameHasFocus() || (kept && !root.Window.activeFocusItem)
        _editing = false
        if (back)
            renameButton.forceActiveFocus(Qt.TabFocusReason)
    }

    // A change of workspace: the rename ends, nothing is sent, and the keyboard stays where it is.
    function cancelRename() {
        _editing = false
    }

    // Only while a rename is open: a hidden field sends nothing.
    function submitName() {
        if (!_editing || !saveNameButton.enabled)
            return
        renameAsked(nameField.text.trim())
    }

    property bool _editing: false
    // The resource the rename is for (key(row)).
    property string _editingKey

    // A rename ends when its resource goes (another selected, or none), not when the list is read
    // again and the row comes back as a new object for the same resource: what was typed stays.
    onRowChanged: {
        if (_editing && key(row) !== _editingKey)
            cancelRename()
    }

    Accessible.role: Accessible.Pane
    Accessible.name: row ? "Resource " + nameText : "No resource chosen"

    Text {
        id: noneLine
        anchors.left: parent.left
        anchors.right: parent.right
        // When the kind has none, the list says so, and this says nothing more.
        visible: !root.row && root.hasRows
        text: "Choose a resource to see its data."
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Column {
        id: head
        anchors.left: parent.left
        anchors.right: parent.right
        visible: !!root.row
        spacing: Theme.spacing

        Text {
            width: parent.width
            text: root.nameText
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize + 4
            font.bold: true
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        Text {
            width: parent.width
            text: !root.row ? ""
                  : root.kindLabel + " · " + Words.shown(root.core, root.row.id, 80) + " · " + root.scopeText
                    + (root.detail ? " · updated " + Words.when(root.core, root.detail.resource.updated)
                       : root.row.row_cut ? " · too large to list" : " · updated " + Words.when(root.core, root.row.updated))
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Row {
            spacing: Theme.spacing
            visible: !renameRow.visible && !root.shipped

            LButton {
                id: renameButton
                text: "Rename"
                requiresCore: true
                enabled: !!root.detail && !root.renaming
                onClicked: root.startRename()
            }

            LButton {
                id: deleteButton
                text: "Delete"
                requiresCore: true
                enabled: !!root.row && !root.renaming
                onClicked: root.deleteAsked()
            }

            LButton {
                id: explorerButton
                text: "Show in Explorer"
                enabled: !!root.detail
                onClicked: root.explorerAsked()
            }
        }

        Row {
            id: renameRow
            spacing: Theme.spacing
            visible: root._editing

            LTextField {
                id: nameField
                width: Math.min(360, head.width - saveNameButton.width - cancelNameButton.width - 2 * Theme.spacing)
                label: "New name"
                maximumLength: 200
                requiresCore: true
                enabled: !root.renaming
                // A focused field keeps its own keys: Enter saves, Escape stops the rename.
                onAccepted: root.submitName()
                Keys.onEscapePressed: event => {
                    root.endRename()
                    event.accepted = true
                }
            }

            LButton {
                id: saveNameButton
                text: "Save name"
                requiresCore: true
                enabled: !root.renaming && !!root.detail && nameField.text.trim() !== ""
                         && nameField.text.trim() !== root.detail.resource.name
                onClicked: root.submitName()
            }

            LButton {
                id: cancelNameButton
                text: "Cancel"
                onClicked: root.endRename()
            }
        }

        LineText {
            id: problemLine
            visible: text !== ""
            tone: "warning"
            text: root.problem
        }

        LineText {
            id: roundedLine
            visible: root.roundedNumbers
            tone: "warning"
            text: "Some numbers here are too large to show exactly."
        }

        LineText {
            visible: !!root.row && !root.detail && root.problem === ""
            tone: "muted"
            text: "Reading the resource…"
        }
    }

    // The data: read-only text, one tab stop; the arrow keys move through it, and what is selected can
    // be copied.
    Flickable {
        id: dataFlick
        anchors.top: head.bottom
        anchors.topMargin: Theme.spacing
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        visible: !!root.detail
        clip: true
        contentWidth: Math.max(width, dataView.contentWidth + 2 * Theme.spacing)
        contentHeight: dataView.contentHeight + 2 * Theme.spacing
        boundsBehavior: Flickable.StopAtBounds

        // Shown whenever a line or the lines don't fit, so a cut line can be seen to go on (the JSON
        // isn't wrapped).
        QQC.ScrollBar.vertical: QQC.ScrollBar {
            policy: dataFlick.contentHeight > dataFlick.height ? QQC.ScrollBar.AlwaysOn : QQC.ScrollBar.AlwaysOff
        }
        QQC.ScrollBar.horizontal: QQC.ScrollBar {
            policy: dataFlick.contentWidth > dataFlick.width ? QQC.ScrollBar.AlwaysOn : QQC.ScrollBar.AlwaysOff
        }

        function ensureVisible(r) {
            if (contentX >= r.x)
                contentX = Math.max(0, r.x - Theme.spacing)
            else if (contentX + width <= r.x + r.width)
                contentX = r.x + r.width - width + Theme.spacing
            if (contentY >= r.y)
                contentY = Math.max(0, r.y - Theme.spacing)
            else if (contentY + height <= r.y + r.height)
                contentY = r.y + r.height - height + Theme.spacing
        }

        Rectangle {
            width: dataFlick.contentWidth
            height: Math.max(dataFlick.height, dataFlick.contentHeight)
            color: Theme.bg
            radius: Theme.radius
            border.width: dataView.activeFocus ? Theme.focusWidth : 0
            border.color: Theme.focus
        }

        TextEdit {
            id: dataView
            x: Theme.spacing
            y: Theme.spacing
            text: root.dataText
            textFormat: TextEdit.PlainText
            readOnly: true
            selectByMouse: true
            selectByKeyboard: true
            persistentSelection: false
            activeFocusOnTab: true
            wrapMode: TextEdit.NoWrap
            color: Theme.text
            selectionColor: Theme.accent
            selectedTextColor: Theme.bg
            font.family: "Consolas"
            font.pixelSize: Theme.fontSize
            onCursorRectangleChanged: dataFlick.ensureVisible(Qt.rect(x + cursorRectangle.x, y + cursorRectangle.y,
                                                                      cursorRectangle.width, cursorRectangle.height))

            Accessible.role: Accessible.EditableText
            Accessible.name: "Data of " + root.nameText
            Accessible.readOnly: true
        }
    }
}
