// The Inspector's Versions tab (APP-113, CORE-177, CORE-033, CORE-034, OD-10): the asset's sealed
// versions, newest first, and its hand edits.
//
// Versions: AssetDetail's `versions` list itself is the list's model. A row reads "Version 1.1.0",
// the date it was signed off, who signed it off in words, the version it was restored from, and
// "Approved" on the approved version's row; a legacy version has no sign-off record, and one whose
// files are in the cloud only says so. One row is current: the first at first, kept by its version
// across a re-read, the first again when it is gone. The list is one tab stop; Up, Down, Home and
// End move the current row (Page Up and Page Down scroll the tab), and a click makes a row current.
// Under the list, for the current row:
//   - "Compare with…": a menu of the other versions that aren't cloud-only, newest first; choosing
//     one opens Review's comparison: `shell.openPanelOn("review", "compareVersions", {ref: <the
//     asset's key>, versions: [<current>, <chosen>]}, true)`;
//   - "Restore as new version": the restore dialog (RestoreDialog), which sends
//     `asset.restore_version` through the actions area's one helper (`panel.actions.run`), as a
//     long call (PDF-R22). After a success, the new version's row becomes current once a read lists
//     it. After CoreCall.SLOW_WAIT_MS with no answer the dialog says "This is taking longer than
//     usual." with "Stop waiting" (PDF-R23), which closes it; the dialog closed in any way while
//     the restore is out lets go of the wait (`panel.actions.stopWaiting()`), so the Inspector's
//     and Notes' writes come back and the asset is read again. The restore's late answer is said
//     on the actions line: "The restore you stopped waiting for finished: version <v> is restored
//     as version <new>. The restore made it the approved version." (a restore adds a version,
//     approves it and changes nothing else; the core holds the asset's version lock for the whole
//     restore, the writes that take the lock wait for it, and `app/asset.trust` and
//     `app/asset.ai_edit`, which don't, are hash-checked and re-applied, so no write overwrites
//     another), or "Version <v> wasn't restored: <words>". A lost connection says neither,
//     whether the dialog is still open (it closes) or not: "Version <v>: the connection was lost
//     before the answer came, so it may or may not be restored. The asset's versions will show
//     it." on the actions line. Once the core is ready again the asset is read (InspectorActions'
//     read-back): a version that wasn't there at the send, signed off by a run restored from <v>,
//     is "Version <v> is restored as version <new>." (with "It is the approved version." while it
//     is); none, when the core restarted since (the restore ended with it; a sealed leftover is
//     adopted only by restoring it again, CORE-177), is "Version <v> wasn't restored."; none from
//     the same core, which may still be at it, is "Version <v> isn't restored yet, and the core
//     may still be working on it. The asset's versions will show it." That isn't the last word:
//     the asset is read again on its topic's `restored` event for <v>, on its snapshot and at
//     each ready, until a read finds the version or a core that restarted doesn't (the words
//     above); the topic's `restore_failed` event for <v> settles it at once as "Version <v>
//     wasn't restored: <words>", the words plain ones for its code (`restoreFailedWords`). A
//     restore that never reached the core gets no event, so it settles only at a restart.
// A cloud-only version offers neither, and says why.
//
// Hand edits: `summary.human_edits`, newest first, at most 50: the file, who (a hand edit, an AI
// edit and when it was relabelled, or who else, in the signer rows' words), and the date. Each
// shown entry keeps its delegate by its key (`editKey`): a re-read that adds, removes or reorders
// entries moves the others and leaves the keyboard or a press on their buttons. "This was an AI
// edit" on a hand edit nobody relabelled records it as one (`app/asset.ai_edit`, the path and
// sha256 of its own entry), at once: it can't be undone; an entry no longer listed at the click
// sends nothing and says so (`markAiEdit`).
//
// When the asset goes (trash, moved, unknown) or a later read of it fails, the last rows stay
// shown: the bridge empties its list for a gone asset, so the rows are copied once, as it starts
// to (`keptRows`), and shown from there until a read of an asset lands. Nothing then writes or
// opens: an open Compare menu or restore dialog closes, as it does when another asset is shown,
// and the keyboard stays in the panel. Every button here is off while another action is out.
// Workspace text is plain text, cut and elided.
//
// The keyboard after an action or a re-read (APP-156): the actions area gives it back or on
// (InspectorActions, its `keepFocus` around this tab's `refresh`); when the control that had it is
// gone or off, `focusAfter(item)` gives it to the section's next button, else the version list.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "InspectorScroll.js" as Scroll

Flickable {
    id: tab

    required property var panel

    // The current row's version, or "".
    property string currentVersion
    // The versions "Compare with…" offers for the current row, newest first.
    property var compareTargets: []
    property var handEdits: []
    property int handEditsTotal: 0
    property string approved

    readonly property alias list: list
    readonly property alias compareButton: compareButton
    readonly property alias restoreButton: restoreButton
    readonly property alias compareMenu: compareMenu
    readonly property alias restoreDialog: restoreDialog
    // The current row's values ({version, cloud_only, …}), or null.
    readonly property var current: _current

    property var _current: null
    // The asset (its key) whose read values are shown.
    property string _shownKey
    // The rows are the copy made when the asset went.
    property bool _kept: false
    // The version a restore made, made current once a read lists it.
    property string _selectAfter
    // A restore is out that the dialog waits for.
    property bool _restoreOut: false
    // What the open menu was opened on.
    property string _menuFrom
    property var _menuTargets: []

    readonly property int maxHandEdits: 50

    objectName: "versionsTab"
    contentWidth: width
    contentHeight: column.implicitHeight + Theme.spacing
    clip: true
    boundsBehavior: Flickable.StopAtBounds

    function _model() {
        return _kept ? keptRows : panel.detail.versions
    }

    function _count() {
        const m = _model()
        return _kept ? m.count : m.rowCount()
    }

    // Row `i`'s values, or null.
    function rowAt(i) {
        if (i < 0 || i >= _count())
            return null
        const r = _model().get(i)
        return r ? {version: String(r.version || ""), date: String(r.date || ""),
                    signed_off_by: String(r.signed_off_by || ""), restored_from: String(r.restored_from || ""),
                    legacy: !!r.legacy, cloud_only: !!r.cloud_only} : null
    }

    function indexOfVersion(version) {
        const n = _count()
        for (let i = 0; i < n; ++i) {
            const r = rowAt(i)
            if (r && r.version === version)
                return i
        }
        return -1
    }

    // Makes row `i` current; false when there is none.
    function setCurrent(i) {
        const r = rowAt(i)
        if (!r)
            return false
        currentVersion = r.version
        _sync()
        Scroll.reveal(tab, column, list.currentItem)
        return true
    }

    // The current row again from `currentVersion`: the first row when it is gone.
    function _sync() {
        let i = indexOfVersion(currentVersion)
        if (i < 0 && _count() > 0) {
            i = 0
            currentVersion = rowAt(0).version
        } else if (i < 0) {
            currentVersion = ""
        }
        list.currentIndex = i
        _current = rowAt(i)
        const targets = []
        const n = _count()
        for (let k = 0; k < n; ++k) {
            const r = rowAt(k)
            if (r && !r.cloud_only && r.version !== currentVersion)
                targets.push(r.version)
        }
        compareTargets = targets
    }

    function _selectRestored() {
        if (_selectAfter === "")
            return
        const i = indexOfVersion(_selectAfter)
        if (i >= 0) {
            _selectAfter = ""
            setCurrent(i)
        }
    }

    function refresh() {
        const d = panel.detail
        const key = panel.keyOf(panel.assetRef)
        const live = d.loaded && !d.gone && d.error === undefined
        if (live || _shownKey !== key) {
            _kept = false
            if (_shownKey !== key) {
                _selectAfter = ""
                currentVersion = ""
            }
            _shownKey = live ? key : ""
            const s = live && d.summary && typeof d.summary === "object" ? d.summary : {}
            approved = typeof s.approved_version === "string" ? s.approved_version : ""
            // A copy: the summary's lists read through to the detail's current summary, which
            // empties when the asset goes.
            const edits = s.human_edits && typeof s.human_edits === "object"
                          ? JSON.parse(JSON.stringify(Array.from(s.human_edits))) : []
            handEditsTotal = edits.length
            // Keyed oldest first, so a new entry the same as an older one takes the next number.
            const seen = {}
            const keyed = edits.map(e => {
                const base = editKey(e)
                seen[base] = (seen[base] || 0) + 1
                return {key: base + "\n" + seen[base], json: JSON.stringify(e)}
            })
            const shown = edits.slice(Math.max(0, edits.length - maxHandEdits)).reverse()
            if (JSON.stringify(shown) !== JSON.stringify(handEdits))
                handEdits = shown
            _syncEdits(keyed.slice(Math.max(0, keyed.length - maxHandEdits)).reverse())
        }
        _sync()
        _selectRestored()
    }

    // The bridge empties its list for a gone asset: the rows shown are copied first.
    function _keep() {
        const d = panel.detail
        if (!d.gone || _kept || _shownKey === "" || _shownKey !== panel.keyOf(panel.assetRef))
            return
        keptRows.clear()
        const m = d.versions
        for (let i = 0; i < m.rowCount(); ++i) {
            const r = m.get(i)
            keptRows.append({version: String(r.version || ""), date: String(r.date || ""),
                             signed_off_by: String(r.signed_off_by || ""), restored_from: String(r.restored_from || ""),
                             legacy: !!r.legacy, cloud_only: !!r.cloud_only})
        }
        _kept = true
    }

    // A hand edit's key: its file, its hashes and its date.
    function editKey(e) {
        return [e.path, e.sha256, e.previous_sha256, e.date]
               .map(v => v === undefined || v === null ? "" : String(v)).join("\n")
    }

    // The shown entries' rows to `rows` ([{key, json}], newest first): a row kept by its key keeps
    // its delegate.
    function _syncEdits(rows) {
        const m = handEditRows
        const keys = rows.map(r => r.key)
        for (let i = m.count - 1; i >= 0; --i) {
            if (keys.indexOf(m.get(i).key) < 0)
                m.remove(i)
        }
        for (let i = 0; i < rows.length; ++i) {
            let at = -1
            for (let j = i; j < m.count && at < 0; ++j) {
                if (m.get(j).key === rows[i].key)
                    at = j
            }
            if (at < 0) {
                m.insert(i, rows[i])
                continue
            }
            if (at !== i)
                m.move(at, i, 1)
            if (m.get(i).json !== rows[i].json)
                m.setProperty(i, "json", rows[i].json)
        }
    }

    // "This was an AI edit" for the entry `key` (`edit`, its values as its button shows them).
    function markAiEdit(key, edit) {
        let listed = false
        for (let i = 0; i < handEditRows.count && !listed; ++i)
            listed = handEditRows.get(i).key === key
        if (!listed) {
            panel.actions.say("That hand edit isn't listed any more.", true)
            return
        }
        panel.actions.run("app/asset.ai_edit", {path: String(edit.path), sha256: String(edit.sha256 || "")},
                          {ok: () => "Recorded as an AI edit."})
    }

    // Who signed a version off, in words.
    function signerWords(by) {
        const words = {user: "you", assistant: "the assistant", "claude-code": "Claude Code", cli: "the command line",
                       auto: "automatic pick"}
        return words[by] || panel.shownText(by, 200)
    }

    // A hand edit's who and when.
    function editWho(e) {
        const actor = e.actor && typeof e.actor === "object" ? e.actor : null
        let who
        if (!actor)
            who = "Hand edit"
        else if (actor.kind === "claude_code")
            who = "AI edit" + (e.relabelled ? ", relabelled " + panel.when(e.relabelled.utc) : "")
        else {
            // The signer rows' words (the Attribution mapping: `assistant` is `tether`).
            const words = {owner: "you", tether: "the assistant", assistant: "the assistant", cli: "the command line"}
            who = "Edit by " + (words[actor.kind] || panel.idWords(actor.kind, 60))
        }
        return who + (e.date ? ", " + panel.shownText(e.date, 40) : "")
    }

    function openCompare() {
        if (!compareButton.enabled)
            return
        _menuFrom = currentVersion
        _menuTargets = compareTargets.slice()
        compareMenu.popup(compareButton, 0, compareButton.height)
    }

    function compareWith(other) {
        if (panel.shell && !panel.detail.gone)
            panel.shell.openPanelOn("review", "compareVersions",
                                    {ref: panel.keyOf(panel.assetRef), versions: [_menuFrom, other]}, true)
    }

    function openRestore() {
        if (!restoreButton.enabled || !_current)
            return
        restoreDialog.openFor(tab.Window.window.contentItem, _current.version)
    }

    // Closes the menu and the dialog; when one was open, the keyboard stays in the panel.
    function _closePopups() {
        const open = compareMenu.visible || restoreDialog.visible
        compareMenu.close()
        restoreDialog.close()
        if (open)
            Qt.callLater(tab._focusInPanel)
    }

    function _inside(item, ancestor) {
        for (let p = item; p; p = p.parent) {
            if (p === ancestor)
                return true
        }
        return false
    }

    function _focusInPanel() {
        const w = tab.Window.window
        const f = w ? w.activeFocusItem : null
        if (f && _inside(f, panel) && f.visible && f.enabled)
            return
        panel.focusTabs()
    }

    // The keyboard to the control after `item` (a control of this tab that went or turned off):
    // the section's next button that is on, else the version list. False when none takes it.
    function focusAfter(item) {
        const usable = b => !!b && b.visible && b.enabled
        const give = b => {
            b.forceActiveFocus(Qt.TabFocusReason)
            return true
        }
        const n = handEditItems.count
        let at = -1
        for (let i = 0; i < n && at < 0; ++i) {
            const e = handEditItems.itemAt(i)
            if (e && e.aiButton === item)
                at = i
        }
        if (at >= 0) {
            for (let i = at + 1; i < n; ++i) {
                const b = handEditItems.itemAt(i).aiButton
                if (usable(b))
                    return give(b)
            }
            for (let i = at - 1; i >= 0; --i) {
                const b = handEditItems.itemAt(i).aiButton
                if (usable(b))
                    return give(b)
            }
        } else if (item === compareButton || item === restoreButton) {
            const other = item === compareButton ? restoreButton : compareButton
            if (usable(other))
                return give(other)
        }
        return list.visible && list.count > 0 ? give(list) : false
    }

    // Plain words for the code of a `restore_failed` event (it carries the code only).
    function restoreFailedWords(code) {
        switch (code) {
        case "version.exists":
            return "a version with the number it would take was made meanwhile."
        case "store.hash_conflict":
            return "its files were changed outside LILITH."
        case "manifest.needs_repair":
            return "the asset needs repair."
        case "asset.unknown":
            return "that version isn't there any more."
        default:
            return "the core couldn't finish it."
        }
    }

    // Sends the restore; its answer goes to the dialog it came from while that is still open. Not
    // sent: the dialog says why.
    function restore(version, bump) {
        const serial = restoreDialog.serial
        const into = () => restoreDialog.visible && restoreDialog.serial === serial
        const shown = panel.shownText(version, 40)
        const n = panel.nameOf(panel.assetRef)
        // A lost connection: the restore may or may not have gone through.
        const lost = () => "Version " + shown + ": the connection was lost before the answer came, so it may or may "
                           + "not be restored. The asset's versions will show it."
        // Said away from the dialog: the version asked named.
        const late = words => words === panel.actions.unreachableText ? lost()
                              : "Version " + shown + " wasn't restored: " + words
        // The versions there at the send: a read-back looks for one that is new.
        const before = []
        for (let i = 0; i < _count(); ++i)
            before.push(rowAt(i).version)
        const sent = panel.actions.run("asset.restore_version", {version: version, bump: bump}, {
            long: true,
            ok: r => {
                _restoreOut = false
                const s = r || {}
                _selectAfter = String(s.version || "")
                _selectRestored()
                if (into())
                    restoreDialog.close()
                const warnings = (Array.isArray(s.warnings) ? s.warnings : []).map(w => panel.shownText(w, 300))
                return "Restored version " + shown + " as version " + panel.shownText(s.version, 40) + "."
                       + (warnings.length > 0 ? " " + warnings.join(" ") : "")
            },
            failed: (e, words) => {
                _restoreOut = false
                // A lost connection: on the actions line, which its read-back replaces.
                if (words === panel.actions.unreachableText) {
                    if (into())
                        restoreDialog.close()
                    panel.actions.say(lost(), true)
                    return true
                }
                if (into()) {
                    restoreDialog.error = words
                    return true
                }
                panel.actions.say(panel.shownText(n ? n.asset_id : "", 100) + ": " + late(words), true)
                return true
            },
            late: late,
            // Its answer after the wait was let go of (the dialog closed).
            stopped: {
                ok: r => "The restore you stopped waiting for finished: version " + shown + " is restored as version "
                         + panel.shownText(String((r || {}).version || ""), 40) + ". The restore made it the approved version.",
                failed: late,
                lost: lost,
                readBack: (s, restarted) => {
                    const a = s || {}
                    const listed = (Array.isArray(a.versions) ? a.versions : []).map(v => String(v && v.version))
                    const runs = Array.isArray(a.candidate_runs) ? a.candidate_runs : []
                    const made = runs.map(r => r && r.signed_off && String(r.restored_from || "") === version
                                               ? String(r.signed_off.version || "") : "")
                                     .find(v => v !== "" && listed.indexOf(v) >= 0 && before.indexOf(v) < 0)
                    if (made)
                        return {words: "Version " + shown + " is restored as version " + panel.shownText(made, 40) + "."
                                       + (a.approved_version === made ? " It is the approved version." : ""),
                                warning: false}
                    if (restarted)
                        return {words: "Version " + shown + " wasn't restored.", warning: true}
                    // The same core may still be at it: read again when it says (InspectorActions).
                    return {words: "Version " + shown + " isn't restored yet, and the core may still be working on it. "
                                   + "The asset's versions will show it.", warning: true, open: true}
                },
                // Read again on `restored` for this version; said at once on `restore_failed`.
                settles: d => {
                    if (!d)
                        return false
                    if (d.kind === "restored")
                        return String(d.restored_from || "") === version
                    if (d.kind === "restore_failed" && String(d.version || "") === version)
                        return {words: "Version " + shown + " wasn't restored: "
                                       + restoreFailedWords(d.error ? String(d.error.code || "") : ""),
                                warning: true}
                    return false
                }
            }
        })
        if (!sent)
            restoreDialog.error = panel.actions.blockText || "It wasn't sent."
        else
            _restoreOut = true
    }

    // The restore dialog closed while its restore is out: the Inspector stops waiting for it.
    function _restoreDialogClosed() {
        if (!_restoreOut)
            return
        _restoreOut = false
        if (panel.actions)
            panel.actions.stopWaiting()
    }

    Component.onCompleted: refresh()

    ListModel {
        id: keptRows
    }

    // The hand edits shown, newest first: {key, json} (the entry as JSON).
    ListModel {
        id: handEditRows
    }

    Connections {
        target: tab.Window.window
        function onActiveFocusItemChanged() {
            Scroll.reveal(tab, column, tab.Window.window.activeFocusItem)
        }
    }

    Connections {
        target: tab.panel.detail
        function onUpdated() {
            // A button the re-read takes away hands the keyboard on (InspectorActions.keepFocus).
            if (tab.panel.actions)
                tab.panel.actions.keepFocus(tab.refresh)
            else
                tab.refresh()
        }
    }

    Connections {
        target: tab.panel.detail.versions
        function onModelAboutToBeReset() {
            tab._keep()
        }
    }

    Connections {
        target: tab.panel
        function onAssetRefChanged() {
            tab._closePopups()
        }
    }

    Connections {
        target: tab.panel.detail
        function onGoneChanged() {
            if (tab.panel.detail.gone)
                tab._closePopups()
        }
    }

    component Heading: Text {
        width: column.width
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        font.bold: true
        elide: Text.ElideRight
        Accessible.role: Accessible.Heading
        Accessible.name: text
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

        Heading {
            text: "Versions"
        }

        Muted {
            objectName: "versionsEmpty"
            visible: list.count === 0
            text: "No sealed versions yet."
        }

        ListView {
            id: list
            objectName: "versionList"
            visible: count > 0
            width: column.width
            height: contentHeight
            interactive: false
            model: tab._kept ? keptRows : tab.panel.detail.versions
            activeFocusOnTab: true
            keyNavigationEnabled: true
            highlightFollowsCurrentItem: false
            currentIndex: -1
            Accessible.role: Accessible.List
            Accessible.name: "Versions"

            onCountChanged: Qt.callLater(tab._sync)

            Keys.onPressed: event => {
                const n = tab._count()
                const at = tab.indexOfVersion(tab.currentVersion)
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
                required property var version
                required property var date
                required property var signed_off_by
                required property var restored_from
                required property var legacy
                required property var cloud_only

                readonly property bool isCurrent: ListView.isCurrentItem
                readonly property string titleText: "Version " + tab.panel.shownText(version, 40)
                readonly property bool approved: tab.approved !== "" && String(version) === tab.approved
                readonly property string markText: approved ? "Approved" : ""
                readonly property var lines: {
                    const out = []
                    if (legacy) {
                        out.push("No sign-off record.")
                    } else {
                        if (date)
                            out.push(tab.panel.shownText(date, 40))
                        if (signed_off_by)
                            out.push("Signed off by " + tab.signerWords(String(signed_off_by)))
                    }
                    if (restored_from)
                        out.push("Restored from version " + tab.panel.shownText(restored_from, 40))
                    if (cloud_only)
                        out.push("Its files are in the cloud only.")
                    return out
                }

                width: list.width
                height: rowColumn.implicitHeight + Theme.spacing / 2
                Accessible.role: Accessible.ListItem
                Accessible.selected: isCurrent
                Accessible.name: [titleText].concat(lines.map(l => l.replace(/\.$/, "")))
                                 .concat(approved ? ["Approved"] : []).join(", ")

                Rectangle {
                    anchors.fill: parent
                    radius: Theme.radius
                    color: row.isCurrent ? Theme.surfaceRaised : "transparent"
                    border.color: Theme.focus
                    border.width: row.isCurrent && list.activeFocus ? Theme.focusWidth : 0
                }

                Column {
                    id: rowColumn
                    x: Theme.spacing / 2
                    y: Theme.spacing / 4
                    width: row.width - Theme.spacing

                    Row {
                        width: parent.width
                        spacing: Theme.spacing / 2

                        Text {
                            width: Math.min(implicitWidth, rowColumn.width - (mark.visible ? mark.width + parent.spacing : 0))
                            text: row.titleText
                            textFormat: Text.PlainText
                            color: Theme.text
                            font.pixelSize: Theme.fontSize
                            font.bold: true
                            elide: Text.ElideRight
                        }

                        Text {
                            id: mark
                            visible: row.approved
                            text: row.markText
                            textFormat: Text.PlainText
                            color: Theme.accent
                            font.pixelSize: Theme.fontSize
                            elide: Text.ElideRight
                        }
                    }

                    Repeater {
                        model: row.lines
                        delegate: Text {
                            required property string modelData
                            width: rowColumn.width
                            text: modelData
                            textFormat: Text.PlainText
                            color: Theme.textMuted
                            font.pixelSize: Theme.fontSize
                            elide: Text.ElideRight
                        }
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    onClicked: {
                        tab.setCurrent(row.index)
                        list.forceActiveFocus(Qt.MouseFocusReason)
                    }
                }
            }
        }

        Flow {
            visible: list.count > 0
            width: column.width
            spacing: Theme.spacing / 2

            LButton {
                id: compareButton
                objectName: "compareButton"
                text: "Compare with…"
                enabled: !tab.panel.detail.gone && !!tab.current && !tab.current.cloud_only
                         && tab.compareTargets.length > 0
                Accessible.description: enabled ? "Opens a menu of the other versions to compare this one with"
                                                : versionNote.text
                onClicked: tab.openCompare()
            }

            LButton {
                id: restoreButton
                objectName: "restoreButton"
                text: "Restore as new version"
                requiresCore: true
                readonly property bool busy: !!tab.panel.actions && tab.panel.actions.busy
                enabled: tab.panel.canWrite && !busy && !!tab.current && !tab.current.cloud_only
                Accessible.description: !tab.panel.canWrite || busy
                                        ? (tab.panel.actions ? tab.panel.actions.blockText : tab.panel.writeBlock)
                                      : enabled ? "Seals a copy of this version as a new version" : versionNote.text
                onClicked: tab.openRestore()
            }
        }

        Muted {
            id: versionNote
            objectName: "versionNote"
            visible: list.count > 0 && text !== ""
            text: !tab.current ? ""
                : tab.current.cloud_only ? "Make its files available offline to compare or restore it."
                : tab.compareTargets.length === 0 ? "There is no other version to compare with."
                : ""
        }

        Heading {
            text: "Hand edits"
        }

        Muted {
            objectName: "handEditsEmpty"
            visible: tab.handEdits.length === 0
            text: "No hand edits recorded."
        }

        Repeater {
            // By key (`handEditRows`): a delegate stays with its entry; a relabel changes its
            // values in place.
            id: handEditItems
            model: handEditRows
            delegate: Column {
                id: entry
                required property string key
                required property string json
                readonly property var edit: JSON.parse(json)
                readonly property string pathText: tab.panel.shownText(edit.path, 300)
                readonly property string whoText: tab.editWho(edit)
                readonly property bool canRelabel: !edit.actor && !edit.relabelled
                readonly property Item aiButton: aiButton
                objectName: "handEdit"
                width: column.width

                Text {
                    width: entry.width
                    text: entry.pathText
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    elide: Text.ElideMiddle
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                Text {
                    width: entry.width
                    text: entry.whoText
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                    elide: Text.ElideRight
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                LButton {
                    id: aiButton
                    objectName: "aiEditButton"
                    visible: entry.canRelabel
                    text: "This was an AI edit"
                    requiresCore: true
                    readonly property string block: tab.panel.actions ? tab.panel.actions.blockText : tab.panel.writeBlock
                    enabled: block === ""
                    Accessible.name: "This was an AI edit: " + entry.pathText
                    Accessible.description: (block !== "" ? block + " " : "")
                                            + "Records this edit as an AI edit, at once. This can't be undone."
                    onClicked: tab.markAiEdit(entry.key, entry.edit)
                }
            }
        }

        Muted {
            objectName: "handEditsMore"
            visible: tab.handEditsTotal > tab.handEdits.length
            text: "and " + (tab.handEditsTotal - tab.handEdits.length) + " more"
        }
    }

    LMenu {
        id: compareMenu
        objectName: "compareMenu"
        title: "Compare with"
        core: tab.panel.core

        Instantiator {
            model: tab._menuTargets
            delegate: LMenuItem {
                required property string modelData
                objectName: "compareItem_" + modelData
                text: "Version " + tab.panel.shownText(modelData, 40)
                onTriggered: tab.compareWith(modelData)
            }
            onObjectAdded: (index, object) => compareMenu.insertItem(index, object)
            onObjectRemoved: (index, object) => compareMenu.removeItem(object)
        }
    }

    RestoreDialog {
        id: restoreDialog
        objectName: "restoreDialog"
        core: tab.panel.core
        busy: !!tab.panel.actions && tab.panel.actions.busy
        slow: !!tab.panel.actions && tab.panel.actions.slow
        canWrite: tab.panel.canWrite
        writeBlock: tab.panel.writeBlock
        // Followed while it is open: a re-read updates the versions each bump gives.
        approved: tab.approved
        nextVersions: tab.panel.detail.nextVersions
        onRestoreRequested: (version, bump) => tab.restore(version, bump)
        onClosed: tab._restoreDialogClosed()
    }
}
