// The Libraries panel's right column (APP-078, Appendix J "Libraries"): the selected resource, its
// name, kind, id, scope and when it was updated, Rename, Delete and "Show in Explorer", and its
// `data` as read-only formatted JSON. It shows what the panel gives it and says what is pressed; the
// panel makes the calls. Every string from the workspace goes through Core.shownText (the data line by
// line, so its formatting stays) and is drawn as plain text.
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

    // The longest a data line is shown, and the most lines.
    readonly property int lineChars: 2000
    readonly property int maxLines: 5000

    readonly property string nameText: row ? Words.shown(core, detail ? detail.resource.name : row.name, 200) : ""
    readonly property string scopeText: !row ? "" : row.scope === "workspace" ? "Workspace" : row.scope === "personal" ? "Personal"
                                                    : Words.shown(core, row.scope, 40)
    // The data as it is shown.
    readonly property string dataText: detail ? formatted(detail.resource.data) : ""

    readonly property alias renameButton: renameButton
    readonly property alias deleteButton: deleteButton
    readonly property alias explorerButton: explorerButton
    readonly property alias nameField: nameField
    readonly property alias saveNameButton: saveNameButton
    readonly property alias cancelNameButton: cancelNameButton
    readonly property alias dataView: dataView
    readonly property alias problemLine: problemLine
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

    function startRename() {
        nameField.text = detail ? detail.resource.name : row.name
        _editing = true
        nameField.selectAll()
        nameField.forceActiveFocus(Qt.TabFocusReason)
    }

    function endRename() {
        _editing = false
        renameButton.forceActiveFocus(Qt.TabFocusReason)
    }

    function submitName() {
        if (saveNameButton.enabled)
            renameAsked(nameField.text.trim())
    }

    property bool _editing: false

    // A new selection ends a rename that wasn't sent.
    onRowChanged: _editing = false

    Accessible.role: Accessible.Pane
    Accessible.name: row ? "Resource " + nameText : "No resource chosen"

    Text {
        id: noneLine
        anchors.left: parent.left
        anchors.right: parent.right
        visible: !root.row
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
                    + " · updated " + Words.when(root.core, root.detail ? root.detail.resource.updated : root.row.updated)
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Row {
            spacing: Theme.spacing
            visible: !renameRow.visible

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

        QQC.ScrollBar.vertical: QQC.ScrollBar {}
        QQC.ScrollBar.horizontal: QQC.ScrollBar {}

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
