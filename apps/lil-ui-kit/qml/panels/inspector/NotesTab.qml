// The Inspector's Notes tab (APP-165, APP-156; Appendix J "Notes in Review and the Inspector"): the
// asset's region notes, as AssetDetail's `notes` list holds them (every stored note on its own
// target, in its order), and what can be done with each from the keyboard.
//
// The filter: Open (at first), Resolved and All, each with its count, as the kit's tab bar (LTabs,
// "Notes filter"). An empty list says "No notes on this asset.", "No open notes." or "No resolved
// notes.". A row: the number as a small copy of its pin (NoteWords.number; filled while open,
// hollow once resolved; the accent colour for yours, the warning colour for an agent's), the text
// (plain text, wrapped, at most six lines then elided; the whole text is the row's accessible
// description), who wrote it, "Open" or "Resolved", and where it is: `v1.3.0`, or `from v1.3.0`
// while it is open and that version isn't the approved one (it carries forward), with the file's
// name after it when it has one; a take's note "Round R, take T" while the takes list holds that
// run and file in an open round, else the file's name and "closed round"; then "not counted" when
// it doesn't count.
// One row is current: the first at first, kept by its id across a re-read and a filter change, the
// first again when it is gone. The list is one tab stop; Up, Down, Home and End move the current
// row, and a click makes a row current.
//
// Under the list, for the current row: "Resolve" or "Reopen" (`note.update {id, state}`); "Edit"
// (the row's text becomes a field with the new-note editor's rules: Enter or Return saves
// `note.update {id, text}`, Shift+Enter starts a new line, Esc leaves it, the counter counts code
// points of the trimmed text against 2,000 and an empty or longer text isn't saved); "Delete",
// which first asks in the row, "Delete this note?" with Delete and Keep (Keep has the keyboard
// first; Esc keeps too), and then sends `note.remove {id}`; "Show on the picture" (Review shows
// the note: `shell.openPanelOn("review", "showNote", {ref, id}, true)`). Then "Copy open notes as
// instructions", off while the asset has no open note that counts: it copies
// `detail.openNotesText()` and says "Copied N notes." (N the notes the text holds; "1 note").
// Every write goes through the actions area's one helper (`panel.actions.run`), so it is off with
// the panel's reason while the panel can't write or another action is out; its errors are said on
// the actions line: `note.unknown` "That note is gone.", `caller.not_allowed` "LILITH didn't allow
// this.", `note.limit` "This asset already has 500 notes. Delete one to add another.".
// A re-read (an agent adds a note, say) updates the rows in place by note id (NoteRows): a row
// whose note didn't change is kept as it is, and only a changed note's row is drawn again. New
// counts make the filter's tabs again. A changed row's edit goes on with the text as typed
// (`editDraft`), and the keyboard goes back to where it was (`focusAfter`).
// When the row being edited leaves the list shown (resolved or reopened meanwhile), the filter
// moves to All and the edit goes on. While the edit's save is out, Esc, the list's keys, a click on
// another row and a showNote of another note wait for the answer (do nothing), so a failure finds
// the edit and its text; a success ends the edit, the keyboard going to the list only if the field
// still has it. An edit whose text was changed that ends any other way (another row made current,
// by the owner or another panel; the note deleted meanwhile) says "Note N's edit wasn't saved.".
//
// `showNote(id, focus)` (InspectorPanel.showNote): the row is made current, the filter moving to
// All when the note isn't in the list shown, and scrolled into view; with `focus` the list takes
// the keyboard. An id the asset doesn't hold: "That note is gone.".
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "InspectorScroll.js" as Scroll
import "../../core/NoteRows.js" as NoteRows
import "../../core/NoteWords.js" as NoteWords
import "../review/TakeRoles.js" as TakeRoles

Flickable {
    id: tab

    required property var panel

    // "open", "resolved" or "all".
    property string filter: "open"
    readonly property var filters: ["open", "resolved", "all"]
    // Every note, and the notes the filter shows: role maps, copied at each re-read.
    property var allNotes: []
    readonly property var rows: allNotes.filter(n => filter === "all" || n.state === filter)
    readonly property int openCount: allNotes.filter(n => n.state !== "resolved").length
    readonly property int resolvedCount: allNotes.filter(n => n.state === "resolved").length
    readonly property int openCountedCount: allNotes.filter(n => n.state !== "resolved" && n.counted).length
    property string approved

    // The current row's note id, or "", and its values, or null.
    property string currentId
    readonly property var current: _current
    property var _current: null
    // The row whose text is being edited, and the row that asks before a delete ("" for none).
    property string editingId
    property string confirmingId
    // The text being edited, as typed: a re-read can make its row again (the row left the list
    // shown and came back), and the field made again starts from it. The stored text when editing starts; "" when it ends.
    property string editDraft
    // The note whose edit the draft holds, its stored text when the edit started, and whether the
    // edit is ending by Enter (saved) or Esc. An edit with a changed draft that ends any other way
    // (another row made current, by the owner or another panel; the note deleted meanwhile) says
    // so on the actions line. Another asset shown says nothing: the line belongs to that asset.
    property string _editOf
    property string _editFrom
    property bool _editLeft: false
    onEditingIdChanged: {
        if (_editOf !== "" && _editOf !== editingId && !_editLeft && editDraft !== _editFrom && panel.actions)
            panel.actions.say("Note " + NoteWords.number(_editOf) + "'s edit wasn't saved.", true)
        _editLeft = false
        _editOf = editingId
        editDraft = editingId !== "" && _current && _current.id === editingId ? _current.text : ""
        _editFrom = editDraft
    }

    // The edit ends by Enter (its save answered) or Esc: nothing to say.
    function _endEdit() {
        if (editingId === "")
            return
        _editLeft = true
        editingId = ""
    }

    // A save of the edit is out: Esc, the list's keys, a click on another row and showNote wait
    // for the answer.
    readonly property bool _editSaving: editingId !== "" && !!panel.actions && panel.actions.busy

    readonly property alias list: list
    readonly property alias filterTabs: filterTabs
    readonly property alias stateButton: stateButton
    readonly property alias editButton: editButton
    readonly property alias deleteButton: deleteButton
    readonly property alias showButton: showButton
    readonly property alias copyButton: copyButton

    readonly property string _limitWords: "This asset already has 500 notes. Delete one to add another."
    readonly property var _words: ({"note.unknown": "That note is gone.",
                                    "caller.not_allowed": "LILITH didn't allow this.",
                                    "note.limit": _limitWords})

    objectName: "notesTab"
    contentWidth: width
    contentHeight: column.implicitHeight + Theme.spacing
    clip: true
    boundsBehavior: Flickable.StopAtBounds

    // ---- rows ---------------------------------------------------------------------------------

    function indexOfId(id) {
        return rows.findIndex(n => n.id === id)
    }

    // Makes row `i` current; false when there is none, or while the edit's save is out (another
    // row waits for the answer).
    function setCurrent(i) {
        if (i < 0 || i >= rows.length)
            return false
        if (_editSaving && rows[i].id !== editingId)
            return false
        if (rows[i].id !== currentId) {
            editingId = ""
            confirmingId = ""
        }
        currentId = rows[i].id
        _sync()
        Scroll.reveal(tab, column, list.currentItem)
        return true
    }

    // The current row again from `currentId`: the first row when it is gone.
    function _sync() {
        // The row being edited left the list shown (an agent resolved or reopened it): the filter
        // moves to All, as showNote does, so the edit and its draft stay on that row.
        if (editingId !== "" && indexOfId(editingId) < 0 && allNotes.some(n => n.id === editingId))
            filter = "all"
        let i = indexOfId(currentId)
        if (i < 0 && rows.length > 0) {
            i = 0
            currentId = rows[0].id
        } else if (i < 0) {
            currentId = ""
        }
        if (editingId !== "" && editingId !== currentId)
            editingId = ""
        if (confirmingId !== "" && confirmingId !== currentId)
            confirmingId = ""
        list.currentIndex = i
        _current = i >= 0 ? rows[i] : null
    }

    function refresh() {
        const d = panel.detail
        const live = d.loaded && !d.gone && d.error === undefined
        const s = live && d.summary && typeof d.summary === "object" ? d.summary : {}
        approved = typeof s.approved_version === "string" ? s.approved_version : ""
        const out = []
        const m = d.notes
        const n = live && m ? m.rowCount() : 0
        for (let i = 0; i < n; ++i) {
            const r = m.get(i)
            if (r)
                out.push(JSON.parse(JSON.stringify(r)))
        }
        if (JSON.stringify(out) !== JSON.stringify(allNotes))
            allNotes = out
        _sync()
    }

    onRowsChanged: {
        NoteRows.sync(rowModel, rows)
        Qt.callLater(tab._sync)
    }

    // The rows shown, by note id (NoteRows).
    ListModel {
        id: rowModel
    }

    function setFilter(f) {
        if (filters.indexOf(f) >= 0 && f !== filter) {
            filter = f
            _sync()
        }
    }

    // InspectorPanel.showNote (above). Another note while the edit's save is out: nothing, as the
    // list's keys.
    function showNote(id, focus) {
        if (_editSaving && id !== editingId)
            return
        if (!allNotes.some(n => n.id === id)) {
            panel.actions.say("That note is gone.", true)
            return
        }
        if (indexOfId(id) < 0)
            setFilter("all")
        currentId = id
        _sync()
        Qt.callLater(() => Scroll.reveal(tab, column, list.currentItem))
        if (focus)
            list.forceActiveFocus(Qt.OtherFocusReason)
    }

    // ---- words --------------------------------------------------------------------------------

    function numberOf(n) {
        return NoteWords.number(n.id)
    }

    function authorOf(n) {
        return NoteWords.author(n.by_kind, panel.shownText)
    }

    // Round and take of run `runId`'s file `file` in the takes list while that round is open, or
    // null (a closed round's take reads as a file of a closed round). The file's name matches in
    // any case, as Review's showNote finds the take.
    function takeOf(runId, file) {
        const t = panel.detail.takes
        const n = t ? t.rowCount() : 0
        for (let i = 0; i < n; ++i) {
            const ix = t.index(i, 0)
            if (t.data(ix, TakeRoles.role("open")) === true && String(t.data(ix, TakeRoles.role("run_id"))) === runId
                    && String(t.data(ix, TakeRoles.role("file")) || "").toLowerCase() === String(file).toLowerCase())
                return {round: Number(t.data(ix, TakeRoles.role("round"))), take: Number(t.data(ix, TakeRoles.role("take")))}
        }
        return null
    }

    // Where the note is (above).
    function placeOf(n) {
        const parts = []
        if (n.version) {
            const v = "v" + panel.shownText(n.version, 40)
            parts.push(n.state !== "resolved" && n.version !== approved ? "from " + v : v)
            if (n.file)
                parts.push(panel.shownText(n.file, 200))
        } else if (n.run_id) {
            const t = takeOf(n.run_id, n.file)
            if (t)
                parts.push("Round " + t.round + ", take " + t.take)
            else
                parts.push(panel.shownText(n.file, 200), "closed round")
        }
        if (!n.counted)
            parts.push("not counted")
        return parts.join(", ")
    }

    // The notes the copied text holds: each group's lines after its heading that don't continue a
    // note (those start with three spaces).
    function entriesIn(text) {
        if (text === "")
            return 0
        return text.split("\n\n").reduce((sum, group) => sum + group.split("\n").slice(1)
                                          .filter(l => !l.startsWith("   ")).length, 0)
    }

    // ---- actions ------------------------------------------------------------------------------

    readonly property string blockText: panel.actions ? panel.actions.blockText : panel.writeBlock
    readonly property bool canAct: blockText === "" && !panel.detail.gone

    function _run(name, args, said) {
        return panel.actions.run(name, args, {ok: () => said, words: _words})
    }

    function toggleState() {
        const n = _current
        if (!n || !canAct)
            return
        const resolve = n.state !== "resolved"
        _run("note.update", {id: n.id, state: resolve ? "resolved" : "open"},
             "Note " + numberOf(n) + (resolve ? " resolved." : " reopened."))
    }

    function startEdit() {
        if (!_current || !canAct)
            return
        confirmingId = ""
        editingId = _current.id
    }

    // The row's field (above) leaves (Esc): the keyboard back to the list. Not while its save is
    // out.
    function leaveEdit() {
        if (_editSaving)
            return
        _endEdit()
        list.forceActiveFocus(Qt.OtherFocusReason)
    }

    function saveEdit(id, text) {
        const n = allNotes.find(x => x.id === id)
        const count = NoteWords.length(text)
        if (!n || count < 1 || count > NoteWords.maxLength)
            return
        const sent = panel.actions.run("note.update", {id: id, text: text.trim()}, {
            // The edit ends; the keyboard goes to the list only if the field still has it.
            ok: () => {
                if (tab.editingId === id) {
                    const row = tab.list.currentItem
                    const had = !!row && !!row.editField && row.editField.activeFocus
                    tab._endEdit()
                    if (had)
                        tab.list.forceActiveFocus(Qt.OtherFocusReason)
                }
                return "Note " + tab.numberOf(n) + " changed."
            },
            words: _words
        })
        return sent
    }

    function askDelete() {
        if (!_current || !canAct)
            return
        editingId = ""
        confirmingId = _current.id
    }

    function keep() {
        confirmingId = ""
        if (deleteButton.enabled)
            deleteButton.forceActiveFocus(Qt.TabFocusReason)
        else
            list.forceActiveFocus(Qt.OtherFocusReason)
    }

    function remove(id) {
        const n = allNotes.find(x => x.id === id)
        if (!n || confirmingId !== id)
            return
        confirmingId = ""
        list.forceActiveFocus(Qt.OtherFocusReason)
        _run("note.remove", {id: id}, "Note " + numberOf(n) + " deleted.")
    }

    // ---- the keyboard after a re-read -----------------------------------------------------------

    // A re-read can make a row again (it left the list shown and came back), and new counts make
    // the filter's tabs again, so the control with the keyboard can go. `focusAfter(item)` (InspectorActions' keepFocus) gives the keyboard
    // back to where it was: the row's edit field made again (the cursor at the end), Keep or Delete
    // of the row's question made again, the filter's current tab, else the list. False when none
    // takes it. `_filterHeld`: the filter tab that had the keyboard as the re-read came, or null.
    property Item _filterHeld: null

    function _inside(item, ancestor) {
        for (let p = item; p; p = p.parent) {
            if (p === ancestor)
                return true
        }
        return false
    }

    function focusAfter(item) {
        const usable = b => !!b && b.visible && b.enabled
        const give = (b, reason) => {
            b.forceActiveFocus(reason === undefined ? Qt.TabFocusReason : reason)
            return true
        }
        const name = item ? item.objectName : ""
        const row = list.currentItem
        if (row && name === "noteEditField" && usable(row.editField)) {
            row.editField.cursorPosition = row.editField.length
            return give(row.editField, Qt.OtherFocusReason)
        }
        if (row && name === "noteKeep" && usable(row.questionKeep))
            return give(row.questionKeep)
        if (row && name === "noteConfirmDelete" && usable(row.questionDelete))
            return give(row.questionDelete)
        if (item && item === _filterHeld) {
            const t = filterTabs.itemAt(filters.indexOf(filter))
            if (usable(t))
                return give(t)
        }
        return list.visible && list.count > 0 ? give(list) : false
    }

    function showOnPicture() {
        if (_current && panel.shell && !panel.detail.gone)
            panel.shell.openPanelOn("review", "showNote", {ref: panel.keyOf(panel.assetRef), id: _current.id}, true)
    }

    function copyOpenNotes() {
        const text = String(panel.detail.openNotesText())
        if (text === "")
            return
        Clipboard.copyText(text)
        const n = entriesIn(text)
        panel.actions.say("Copied " + n + (n === 1 ? " note." : " notes."), false)
    }

    Component.onCompleted: refresh()

    Connections {
        target: tab.Window.window
        function onActiveFocusItemChanged() {
            Scroll.reveal(tab, column, tab.Window.window.activeFocusItem)
        }
    }

    Connections {
        target: tab.panel.detail
        function onUpdated() {
            // A filter tab with the keyboard is made again when the counts change (focusAfter).
            const w = tab.Window.window
            const f = w ? w.activeFocusItem : null
            tab._filterHeld = f && tab._inside(f, tab.filterTabs) ? f : null
            if (tab.panel.actions)
                tab.panel.actions.keepFocus(tab.refresh)
            else
                tab.refresh()
        }
    }

    Connections {
        target: tab.panel
        function onAssetRefChanged() {
            tab._endEdit()
            tab.confirmingId = ""
            tab.currentId = ""
            tab.refresh()
        }
    }

    // A note's number as a small copy of its pin.
    component NoteBadge: Rectangle {
        property var note: ({})
        readonly property bool open: note.state !== "resolved"
        readonly property color tint: NoteWords.isYours(note.by_kind) ? Theme.accent : Theme.warning
        width: Theme.spacing * 3 - Theme.focusWidth
        height: width
        radius: width / 2
        color: open ? tint : Theme.bg
        border.color: tint
        border.width: Theme.focusWidth
        Accessible.ignored: true

        Text {
            anchors.centerIn: parent
            text: NoteWords.number(parent.note.id || "")
            textFormat: Text.PlainText
            color: parent.open ? Theme.bg : parent.tint
            font.family: Theme.fontFamily
            font.pixelSize: text.length > 2 ? Theme.fontSize - 4 : Theme.fontSize - 1
            font.bold: true
        }
    }

    component Muted: Text {
        width: column.width
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        maximumLineCount: 3
        elide: Text.ElideRight
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Column {
        id: column
        width: tab.width
        spacing: Theme.spacing / 2

        LTabs {
            id: filterTabs
            objectName: "notesFilter"
            width: column.width
            label: "Notes filter"
            titles: ["Open (" + tab.openCount + ")", "Resolved (" + tab.resolvedCount + ")",
                     "All (" + tab.allNotes.length + ")"]
            currentIndex: Math.max(0, tab.filters.indexOf(tab.filter))
            // New counts make new tabs, and the bar moves its current tab while it does: only a
            // change with every tab there is the owner's.
            onCurrentIndexChanged: {
                if (count === tab.filters.length)
                    tab.setFilter(tab.filters[currentIndex])
            }
            onCountChanged: {
                if (count === tab.filters.length)
                    setCurrentIndex(Math.max(0, tab.filters.indexOf(tab.filter)))
            }
        }

        Muted {
            objectName: "notesEmpty"
            visible: tab.rows.length === 0
            text: tab.allNotes.length === 0 ? "No notes on this asset."
                : tab.filter === "open" ? "No open notes."
                : tab.filter === "resolved" ? "No resolved notes." : "No notes on this asset."
        }

        ListView {
            id: list
            objectName: "noteList"
            visible: count > 0
            width: column.width
            height: contentHeight
            interactive: false
            model: rowModel
            activeFocusOnTab: true
            keyNavigationEnabled: true
            highlightFollowsCurrentItem: false
            currentIndex: -1
            spacing: Theme.spacing / 4
            Accessible.role: Accessible.List
            Accessible.name: "Notes"

            Keys.onPressed: event => {
                const nav = [Qt.Key_Up, Qt.Key_Down, Qt.Key_Home, Qt.Key_End].indexOf(event.key) >= 0
                if (nav && tab._editSaving) {
                    event.accepted = true
                    return
                }
                const n = tab.rows.length
                const at = tab.indexOfId(tab.currentId)
                let to = -1
                if (event.key === Qt.Key_Up)
                    to = Math.max(0, at - 1)
                else if (event.key === Qt.Key_Down)
                    to = Math.min(n - 1, at + 1)
                else if (event.key === Qt.Key_Home)
                    to = 0
                else if (event.key === Qt.Key_End)
                    to = n - 1
                else
                    return
                event.accepted = true
                tab.setCurrent(to)
            }

            delegate: Item {
                id: row
                required property int index
                required property string json

                readonly property var note: JSON.parse(json)
                readonly property bool isCurrent: ListView.isCurrentItem
                readonly property string numberText: tab.numberOf(note)
                readonly property string fullText: NoteWords.plain(note.text, 2000, tab.panel.shownText)
                readonly property string authorText: tab.authorOf(note)
                readonly property string stateText: note.state === "resolved" ? "Resolved" : "Open"
                readonly property string placeText: tab.placeOf(note)
                readonly property bool editing: tab.editingId !== "" && tab.editingId === note.id
                readonly property bool confirming: tab.confirmingId !== "" && tab.confirmingId === note.id
                // The edit field and the question's buttons while shown, else null (focusAfter).
                readonly property Item editField: editLoader.item ? editLoader.item.field : null
                readonly property Item questionKeep: askLoader.item ? askLoader.item.keepButton : null
                readonly property Item questionDelete: askLoader.item ? askLoader.item.confirmButton : null

                objectName: "noteRow_" + note.id
                width: list.width
                height: rowColumn.implicitHeight + Theme.spacing / 2
                Accessible.role: Accessible.ListItem
                Accessible.selected: isCurrent
                Accessible.name: ["Note " + numberText, stateText, authorText, placeText].filter(s => s !== "").join(", ")
                Accessible.description: fullText

                Rectangle {
                    anchors.fill: parent
                    radius: Theme.radius
                    color: row.isCurrent ? Theme.surfaceRaised : "transparent"
                    border.color: Theme.focus
                    border.width: row.isCurrent && list.activeFocus ? Theme.focusWidth : 0
                }

                MouseArea {
                    anchors.fill: parent
                    onClicked: {
                        if (tab.setCurrent(row.index))
                            list.forceActiveFocus(Qt.MouseFocusReason)
                    }
                }

                NoteBadge {
                    id: badge
                    objectName: "noteBadge"
                    x: Theme.spacing / 2
                    y: Theme.spacing / 2
                    note: row.note
                }

                Column {
                    id: rowColumn
                    x: badge.x + badge.width + Theme.spacing / 2
                    y: Theme.spacing / 4
                    width: row.width - x - Theme.spacing / 2
                    spacing: Theme.spacing / 4

                    Text {
                        objectName: "noteText"
                        visible: !row.editing
                        width: rowColumn.width
                        text: row.fullText
                        textFormat: Text.PlainText
                        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                        maximumLineCount: 6
                        elide: Text.ElideRight
                        color: Theme.text
                        font.pixelSize: Theme.fontSize
                    }

                    Loader {
                        id: editLoader
                        active: row.editing
                        visible: active
                        width: rowColumn.width
                        sourceComponent: Column {
                            readonly property alias field: editField
                            spacing: Theme.spacing / 4

                            QQC.TextArea {
                                id: editField
                                objectName: "noteEditField"
                                width: rowColumn.width
                                activeFocusOnTab: true
                                readOnly: tab.panel.actions && tab.panel.actions.busy
                                textFormat: TextEdit.PlainText
                                wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
                                color: Theme.text
                                selectionColor: Theme.accent
                                selectedTextColor: Theme.bg
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontSize
                                Accessible.name: "Note " + row.numberText + " text"
                                Accessible.description: "Enter saves, Shift+Enter starts a new line, Esc leaves it."
                                background: Rectangle {
                                    color: Theme.surface
                                    radius: Theme.radius
                                    border.color: editField.activeFocus ? Theme.focus : Theme.textMuted
                                    border.width: editField.activeFocus ? Theme.focusWidth : 1
                                }
                                // The draft (above), so a field made again by a re-read goes on
                                // with what was typed.
                                Component.onCompleted: {
                                    text = tab.editDraft
                                    cursorPosition = length
                                    forceActiveFocus(Qt.OtherFocusReason)
                                }
                                onTextChanged: {
                                    if (tab.editingId === row.note.id)
                                        tab.editDraft = text
                                }
                                Keys.onPressed: event => {
                                    if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                                            && !(event.modifiers & Qt.ShiftModifier)) {
                                        event.accepted = true
                                        tab.saveEdit(row.note.id, text)
                                    } else if (event.key === Qt.Key_Escape) {
                                        event.accepted = true
                                        tab.leaveEdit()
                                    }
                                }
                            }

                            Text {
                                objectName: "noteEditCounter"
                                readonly property int count: NoteWords.length(editField.text)
                                width: rowColumn.width
                                horizontalAlignment: Text.AlignRight
                                text: String(count).replace(/\B(?=(\d{3})+(?!\d))/g, ",") + " of 2,000"
                                textFormat: Text.PlainText
                                color: count > NoteWords.maxLength ? Theme.danger : Theme.textMuted
                                font.pixelSize: Theme.fontSize
                                Accessible.role: Accessible.StaticText
                                Accessible.name: text
                            }
                        }
                    }

                    Text {
                        width: rowColumn.width
                        text: row.authorText + ", " + row.stateText
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        font.pixelSize: Theme.fontSize
                        elide: Text.ElideRight
                    }

                    Text {
                        objectName: "notePlace"
                        visible: text !== ""
                        width: rowColumn.width
                        text: row.placeText
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        font.pixelSize: Theme.fontSize
                        elide: Text.ElideMiddle
                    }

                    // Asked in the row before a delete. Esc keeps the note, as Keep does.
                    Loader {
                        id: askLoader
                        active: row.confirming
                        visible: active
                        width: rowColumn.width
                        sourceComponent: Flow {
                            readonly property alias keepButton: keepButton
                            readonly property alias confirmButton: confirmButton
                            spacing: Theme.spacing / 2
                            Keys.onEscapePressed: event => {
                                event.accepted = true
                                tab.keep()
                            }

                            Text {
                                height: keepButton.height
                                text: "Delete this note?"
                                textFormat: Text.PlainText
                                verticalAlignment: Text.AlignVCenter
                                color: Theme.text
                                font.pixelSize: Theme.fontSize
                                Accessible.role: Accessible.StaticText
                                Accessible.name: text
                            }

                            LButton {
                                id: confirmButton
                                objectName: "noteConfirmDelete"
                                text: "Delete"
                                requiresCore: true
                                enabled: tab.canAct
                                Accessible.name: "Delete note " + row.numberText
                                onClicked: tab.remove(row.note.id)
                            }

                            LButton {
                                id: keepButton
                                objectName: "noteKeep"
                                text: "Keep"
                                Accessible.name: "Keep note " + row.numberText
                                onClicked: tab.keep()
                                Component.onCompleted: forceActiveFocus(Qt.OtherFocusReason)
                            }
                        }
                    }
                }
            }
        }

        Flow {
            visible: list.count > 0
            width: column.width
            spacing: Theme.spacing / 2

            LButton {
                id: stateButton
                objectName: "noteStateButton"
                text: tab.current && tab.current.state === "resolved" ? "Reopen" : "Resolve"
                requiresCore: true
                enabled: tab.canAct && !!tab.current
                Accessible.description: tab.blockText
                onClicked: tab.toggleState()
            }

            LButton {
                id: editButton
                objectName: "noteEditButton"
                text: "Edit"
                requiresCore: true
                enabled: tab.canAct && !!tab.current && tab.editingId === ""
                Accessible.description: tab.blockText
                onClicked: tab.startEdit()
            }

            LButton {
                id: deleteButton
                objectName: "noteDeleteButton"
                text: "Delete"
                requiresCore: true
                enabled: tab.canAct && !!tab.current && tab.confirmingId === ""
                Accessible.description: tab.blockText !== "" ? tab.blockText : "Asks first"
                onClicked: tab.askDelete()
            }

            LButton {
                id: showButton
                objectName: "noteShowButton"
                text: "Show on the picture"
                enabled: !!tab.current && !tab.panel.detail.gone && !!tab.panel.shell
                onClicked: tab.showOnPicture()
            }
        }

        LButton {
            id: copyButton
            objectName: "copyOpenNotesButton"
            text: "Copy open notes as instructions"
            enabled: tab.openCountedCount > 0 && !tab.panel.detail.gone
            Accessible.description: enabled ? "Copies the open notes as plain text an agent can act on"
                                            : "There is no open note to copy."
            onClicked: tab.copyOpenNotes()
        }
    }
}
