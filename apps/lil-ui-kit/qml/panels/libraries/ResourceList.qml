// The Libraries panel's middle column (APP-078, Appendix J "Libraries"): the chosen kind's resources,
// each with its name, its scope and when it was updated. One tab stop; the arrow keys or a click move
// the selection, which `selected` tells the panel. The panel says which row is selected (`selectedKey`):
// new rows keep it on the same resource, or on none. Every string from the workspace goes through
// Core.shownText and is drawn as plain text.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.UiKit
import "../diagnostics/DiagnosticsText.js" as Words

ListView {
    id: root

    required property var core
    // The rows to show: resource.list's `resources` rows of one kind.
    property var rows: []
    // The list's name for a screen reader: the kind's.
    property string label
    // Said in place of rows when there are none.
    property string emptyText
    // The selected resource's key (key(row)), or "".
    property string selectedKey

    property bool _placing: false

    // A row was chosen, by the keyboard or a click.
    signal selected(var row)

    // A row's key: its scope, kind and id.
    function key(row) {
        return row ? row.scope + "/" + row.kind + "/" + row.id : ""
    }

    // The current row follows `selectedKey`; nothing it does here counts as a choice.
    function place() {
        _placing = true
        if (model !== rows)
            model = rows
        currentIndex = selectedKey === "" ? -1 : rows.findIndex(r => key(r) === selectedKey)
        _placing = false
    }

    onRowsChanged: place()
    onSelectedKeyChanged: place()
    Component.onCompleted: place()

    // "Workspace", "Personal" or "Comes with LILITH".
    function scopeWord(scope) {
        return scope === "workspace" ? "Workspace" : scope === "personal" ? "Personal"
               : scope === "shipped" ? "Comes with LILITH" : Words.shown(core, scope, 40)
    }

    activeFocusOnTab: true
    clip: true
    spacing: 2
    boundsBehavior: Flickable.StopAtBounds
    highlightMoveDuration: 0

    Accessible.role: Accessible.List
    Accessible.name: label

    onCurrentIndexChanged: {
        if (!_placing && currentIndex >= 0 && currentIndex < rows.length)
            selected(rows[currentIndex])
    }

    // Home and End: the first and the last row.
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Home && count > 0)
            currentIndex = 0
        else if (event.key === Qt.Key_End && count > 0)
            currentIndex = count - 1
        else
            return
        event.accepted = true
    }

    QQC.ScrollBar.vertical: QQC.ScrollBar {}

    header: Item {
        readonly property alias line: emptyLine
        width: ListView.view.width
        height: emptyLine.visible ? emptyLine.contentHeight + Theme.spacing : 0

        Text {
            id: emptyLine
            width: parent.width
            visible: root.rows.length === 0 && text !== ""
            text: root.emptyText
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }

    delegate: Rectangle {
        id: row

        required property var modelData
        required property int index
        // The name, or the id when the name is blank, so the row never reads as nothing.
        readonly property string nameText: Words.shown(root.core, typeof modelData.name === "string"
                                                                   && modelData.name.trim() !== "" ? modelData.name
                                                                                                   : modelData.id, 200)
        readonly property string scopeText: root.scopeWord(modelData.scope)
        // A resource too large to list comes as a stub of its scope, kind and id (`row_cut`,
        // ARCH-025): it says so where the others say when they were updated.
        readonly property bool rowCut: !!modelData.row_cut
        readonly property string updatedText: Words.when(root.core, modelData.updated)
        // The row shows the day only, so nothing is cut at the panel's usual width; its name and the
        // detail have the full time.
        readonly property string updatedDay: {
            const date = new Date(modelData.updated)
            return isNaN(date.getTime()) ? updatedText : Qt.formatDateTime(date, "yyyy-MM-dd")
        }

        width: ListView.view.width
        height: rowColumn.implicitHeight + Theme.spacing
        radius: Theme.radius
        color: ListView.isCurrentItem ? Theme.surfaceRaised : "transparent"
        border.width: ListView.isCurrentItem && root.activeFocus ? Theme.focusWidth : 0
        border.color: Theme.focus

        Accessible.role: Accessible.ListItem
        Accessible.name: nameText + ", " + scopeText + (rowCut ? ", too large to list" : ", updated " + updatedText)
        Accessible.selected: ListView.isCurrentItem

        Column {
            id: rowColumn
            x: Theme.spacing
            y: Theme.spacing / 2
            width: parent.width - 2 * Theme.spacing
            spacing: 2

            Text {
                width: parent.width
                text: row.nameText
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                font.bold: row.ListView.isCurrentItem
                elide: Text.ElideRight
            }

            Text {
                width: parent.width
                text: row.scopeText + (row.rowCut ? " · too large to list" : " · updated " + row.updatedDay)
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 1
                elide: Text.ElideRight
            }
        }

        MouseArea {
            anchors.fill: parent
            onClicked: {
                root.forceActiveFocus(Qt.MouseFocusReason)
                root.currentIndex = row.index
            }
        }
    }
}
