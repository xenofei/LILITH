// The Asset browser's sources (APP-157, CORE-155, CORE-179; Appendix J "Asset browser"): under the
// heading "Sources", the projects (with "All", every project, first), the collections
// (the quick collection first), the saved searches, and the Inbox with its count of new items.
// Below the list, its own controls: "New collection", "Save search" (the current filters, stored
// as a `rule`, with `project` from a project's source; only from a project or All, since a rule
// can't hold a collection's refs or the Inbox: otherwise it is off, and its accessible description
// and a tooltip say why), "Rename" and "Delete" (of the source shown, when it is a collection or a
// saved search, never of the keyboard's row; their accessible names say which, "Delete saved
// search Approved heroes"; the quick collection is neither renamed nor deleted here; after a delete
// the keyboard goes to the list, on the row of the source shown), and a "Recently deleted" line
// that brings back the latest deleted or replaced list with `trash.restore {entry_id}`.
//
// Reads: `projects.list` and `collections.list` (each to its last page: ARCH-025), and
// `inbox.list {state: "new", limit: 500}` (its rows
// counted, "500+" when there is a next page; its answer, unparsed, is counted by InboxCount in
// Rust, and one that isn't such an answer is a failed read), when it is first `active` (the panel
// shown) and again on the events that change them, never on a timer:
// - `workspace` (subscribed once, with this list as owner): `collection` re-reads the collections
//   (and a `replaced_entry_id` in it becomes the "Recently deleted" line; when the read that
//   follows no longer holds the collection, it was deleted: `sourceDeleted(key)`); `rescan`,
//   `git_resumed` and `default_changed` re-read the projects and the collections (the core
//   publishes no event of its own for a project created or removed); an `asset_changed` naming a
//   project the list doesn't hold re-reads the projects, at most once a second;
// - `inbox` (subscribed once): an event re-reads the count, at most once a second, and is passed
//   on as `inboxEvent(data)` (the panel's watch line reads `watching`); a snapshot or a resync
//   re-reads everything and is passed on as `inboxResynced()`;
// - `snapshot` and `resync_required` on either, a change of workspace, and the core ready again
//   after a read failed: everything is read again.
// A read that failed (an error, or a collections answer with no list) says which list in its own
// line, with "Try again" under it, which reads again the lists that failed; both stay while a list
// is failed, whatever else the message line says, and go once they are read (the keyboard, if on
// "Try again", goes to the list). A collections read that fails keeps the collections events named
// for the next read that lands, so a delete is never missed.
// One read per list is out at a time; one wanted meanwhile follows it.
//
// The "Recently deleted" line holds the latest entry of this session only (nothing is kept on
// disk): the trash entry a delete answered, or one a save replaced (`replaced_entry_id` in its
// answer or in the `workspace` event). It goes when its restore succeeds (the keyboard, if on
// Restore, goes to the list) or another entry takes its place. Its restore's refusal is said on it.
// While an entry's restore is out (a long call, PDF-R22) its Restore is off, so one click sends
// one `trash.restore`; after `slowWaitMs` (CoreCall.SLOW_WAIT_MS) with no answer the line says
// "This is taking longer than usual." with "Hide" (SlowWaitLine, PDF-R23), which hides that line
// only: the restore stays out and its answer is taken as any other. A restore never replaces what
// a list holds now (`trash.restore_conflict`), except the earlier list of a save, which swaps and
// leaves the list it replaced in the trash (its entry becomes this line), so nothing changed
// meanwhile is lost. A lost connection (`core.unreachable` that may have been sent) says it may or
// may not be back:
// - a deleted list: "“<name>” may or may not be back: the connection was lost before the answer
//   came. The sources list will show it if it is." It is read back by its id (kept from the
//   delete; a restore merges the entry back under it): each collections read that lands after,
//   in the same workspace, says "“<name>” is back." when the id is listed (the line goes, as
//   after a success), and, once the core's instance (`Core.coreInstance`) isn't the one the
//   restore was sent to (it restarted, so the restore ended with it), "“<name>” wasn't brought
//   back." when it isn't (the line stays, to restore it again). The collections are read again
//   at each ready while it waits, and on the `collection` event a restore publishes on
//   `workspace`; from the same core, which may still be at it, the words stay until a read lists
//   it. A restore the same core refuses, or that never reached it, publishes nothing, so its
//   words stay until the core restarts. No timer;
// - a list a save replaced: "The earlier list of “<name>” may or may not be back: the connection
//   was lost before the answer came. Open “<holder>” under Collections (or Saved searches) to see
//   which list it holds.", `<holder>` the name of the row that holds its id now. It isn't read
//   back: the swap keeps the id, so the collections list holds that id either way, and no tool
//   reads one trash entry's contents. The words go once that source is chosen (when it is shown
//   already too) or the line's entry changes (a swap that went through names its own).
//
// One tab stop for the list (role List, its rows ListItem): the arrow keys move, Space or Return
// (or a click) chooses the row's source (`sourceChosen(key)`). Whenever the source shown changes,
// the current row moves to its row. It takes no letter key. Every name is plain text, elided, on
// one line, whatever it holds.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.UiKit
import "../../core/CoreCall.js" as CoreCall

Column {
    id: root

    property var core: null
    // Reads may start (the panel has been shown; P4c-R18).
    property bool active: false
    // The source shown (BrowserPanel.source).
    property string chosen
    // The source's filters, for "Save search".
    property var filters: ({})

    // `projects.list`'s rows, `collections.list`'s (the quick collection, the collections, the
    // saved searches), and the Inbox's count of new items (-1 until read; `inboxMore`: more than
    // that).
    property var projects: []
    property var collections: []
    property int inboxCount: -1
    property bool inboxMore: false
    // Each list has been read once in this workspace.
    property bool projectsRead: false
    property bool collectionsRead: false
    // The latest deleted or replaced list of this session: {entryId, name, replaced, id}, or null
    // (`id`: the list's).
    property var recentlyDeleted: null
    // What went wrong with the last write or read, in words; "" when nothing.
    property string message
    // How long a restore waits before the line says so (CoreCall.SLOW_WAIT_MS). A test may lower it.
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS
    // The trash entries whose restore is out, and those of them that have waited long and whose
    // line wasn't hidden ({entry_id: true}).
    property var _restoring: ({})
    property var _slowRestores: ({})
    // A restore that lost its connection (see the header): {recent, instance, workspace, words,
    // key}; `key` set for a replaced list (the source to open), else it is read back.
    property var _lostRestore: null
    // The recently deleted entry's restore is out, and has waited long.
    readonly property bool restoring: !!recentlyDeleted && _restoring[recentlyDeleted.entryId] === true
    readonly property bool restoreSlow: !!recentlyDeleted && _slowRestores[recentlyDeleted.entryId] === true
    readonly property alias restoreSlowLine: restoreSlowLine

    readonly property alias view: view
    readonly property alias dialog: dialog
    readonly property alias newCollectionButton: newCollectionButton
    readonly property alias saveSearchButton: saveSearchButton
    readonly property alias saveSearchTip: saveSearchTip
    readonly property alias renameButton: renameButton
    readonly property alias deleteButton: deleteButton
    readonly property alias restoreButton: restoreButton
    readonly property alias tryAgainButton: tryAgainButton
    readonly property alias recentLine: recentLine
    // The current row (the keyboard's), or null.
    readonly property var currentRow: view.currentIndex >= 0 && view.currentIndex < sourceModel.count
                                      ? sourceModel.get(view.currentIndex) : null
    // The source shown's row, or null; it is what Rename and Delete act on, when it is a collection
    // or a saved search.
    readonly property var shownRow: rows.find(r => r.key === chosen) || null
    readonly property bool shownEditable: !!shownRow && (shownRow.kind === "collection" || shownRow.kind === "search")
    // "collection Moodboard", "saved search Approved heroes": the source Rename and Delete act on.
    readonly property string shownTarget: shownEditable ? (shownRow.kind === "search" ? "saved search " : "collection ")
                                                          + shownRow.name : ""
    readonly property bool connected: !!core && core.connection === "ready"
    // A search can be saved from the source shown: a project's (its slug goes in the rule) or All.
    readonly property bool searchSavable: chosen === "all" || chosen.startsWith("project:")

    // A source was chosen (a click, Space or Return on its row).
    signal sourceChosen(string key)
    // The source `key` was deleted: by this list's Delete, or elsewhere (a `collection` event, and
    // the collections read after it no longer hold it).
    signal sourceDeleted(string key)
    // The keyboard moved to `item` (a row): the column scrolls it into view.
    signal reveal(Item item)
    // An `inbox` event, passed on from this list's one subscription to the topic (the panel's
    // only one): `data` is the event (`{kind: "new" | "kept" | "dismissed", import_id}` or
    // `{kind: "watching", state}`); snapshots and resyncs aren't passed on.
    signal inboxEvent(var data)
    // A `snapshot` or `resync_required` of `inbox` (events may have been missed).
    signal inboxResynced()

    // The rows: [{key, group, heading, kind, id, name, count}]; `heading` is the group's name on its
    // first row, else "". A project or a collection too large to list comes as a stub of its ids
    // (`row_cut`, ARCH-025): it is listed by its name (a project's slug) with "(too large to list)".
    readonly property var rows: {
        const out = []
        const cut = r => r.row_cut ? " (too large to list)" : ""
        const row = (key, group, kind, id, name, count) => out.push({key: key, group: group, kind: kind, id: id,
                                                                     name: name, count: count || ""})
        row("all", "Projects", "all", "", "All")
        for (const p of projects) {
            const name = typeof p.name === "string" && p.name.trim() !== "" ? p.name : p.project
            row("project:" + p.project, "Projects", "project", p.project, shown(name, 200) + cut(p))
        }
        for (const c of collections.filter(c => c.kind !== "search"))
            row("collection:" + c.id, "Collections", c.builtin === "quick" ? "quick" : "collection", c.id, shown(c.name, 200) + cut(c))
        for (const c of collections.filter(c => c.kind === "search"))
            row("collection:" + c.id, "Saved searches", "search", c.id, shown(c.name, 200) + cut(c))
        row("inbox", "Inbox", "inbox", "", "Inbox",
            inboxCount < 0 ? "" : inboxMore || inboxCount > 500 ? "500+" : String(inboxCount))
        for (let i = 0; i < out.length; ++i)
            out[i].heading = i === 0 || out[i - 1].group !== out[i].group ? out[i].group : ""
        return out
    }

    function shown(text, max) {
        return Core.shownText(String(text), max)
    }

    // Whether the source `key` exists: true, false, or undefined while its list isn't read.
    function exists(key) {
        if (key === "all" || key === "inbox")
            return true
        if (key.startsWith("project:"))
            return projectsRead ? projects.some(p => "project:" + p.project === key) : undefined
        if (key.startsWith("collection:"))
            return collectionsRead ? collections.some(c => "collection:" + c.id === key) : undefined
        return false
    }

    // The source's name as shown ("" when unknown).
    function nameOf(key) {
        const r = rows.find(r => r.key === key)
        return r ? r.name : ""
    }

    // ---- reads --------------------------------------------------------------------------------

    readonly property var _tools: ({projects: "projects.list", collections: "collections.list", inbox: "inbox.list"})
    property var _calls: ({})
    property var _again: ({})
    property var _failed: ({})
    // The collections a `collection` event named since the last read of the collections started.
    property var _named: ({})
    // A list's read failed and hasn't been read since; the last failure's words, shown with "Try
    // again" while it is.
    property bool readFailed: false
    property string readMessage
    property string _workspace

    function workspaceId() {
        return core && core.workspace ? String(core.workspace.id || "") : ""
    }

    // The held entry with `view.id` becomes `view` (a `collection.save` answer's collection), at
    // once, before the `collection` event's read; nothing else changes. One not held is ignored.
    function replaceCollection(view) {
        if (!view || typeof view.id !== "string")
            return
        const i = collections.findIndex(c => c.id === view.id)
        if (i < 0)
            return
        const next = collections.slice()
        next[i] = view
        collections = next
    }

    // Reads `which` ("projects", "collections", "inbox" or "all") again.
    function reread(which) {
        if (!active || !core)
            return
        for (const w of which === "all" ? ["projects", "collections", "inbox"] : [which]) {
            if (_calls[w])
                _again[w] = true
            else
                _start(w)
        }
    }

    function _start(w) {
        _again[w] = false
        const args = w === "inbox" ? {state: "new", limit: 500} : {}
        const asked = workspaceId()
        // The collections events named before this read: those it no longer holds were deleted.
        const named = w === "collections" ? Object.keys(_named) : []
        if (w === "collections")
            _named = {}
        // The Inbox's answer (up to 500 entries, only counted) is read in Rust, not parsed here.
        if (w === "inbox") {
            _calls[w] = CoreCall.call(core, _tools[w], args, {
                owner: root,
                raw: true,
                ok: r => root._landed(w, asked, InboxCount.read(r), named),
                error: e => root._readFailed(w, e, asked, named)
            })
            return
        }
        // The projects and the collections: every page (ARCH-025). A later page that fails leaves the
        // rows read so far listed, with the words; it says nothing of what was deleted.
        const key = w === "projects" ? "project" : "id"
        _calls[w] = CoreCall.callPages(core, _tools[w], args, w, row => row && row[key], {
            owner: root,
            ok: r => root._landed(w, asked, (r && r.structured) || {}, named),
            error: (e, partial) => {
                if (partial && Array.isArray(partial.structured[w]) && asked === root.workspaceId())
                    root._applyRows(w, partial.structured)
                root._readFailed(w, e, asked, named)
            }
        })
    }

    function _done(w) {
        _calls[w] = null
        if (_again[w])
            _start(w)
    }

    function _landed(w, asked, s, named) {
        // A collections answer with no list is a failed read: it says nothing of what was deleted.
        if (w === "collections" && asked === workspaceId() && !Array.isArray(s.collections)) {
            _readFailed(w, {message: "the core's answer held no list."}, asked, named)
            return
        }
        // The Inbox's: InboxCount's {count, more}, undefined when the answer isn't one.
        if (w === "inbox" && asked === workspaceId() && (!s || typeof s.count !== "number")) {
            _readFailed(w, {message: "the core's answer couldn't be read."}, asked, named)
            return
        }
        _setFailed(w, false)
        if (asked === workspaceId()) {
            if (w === "projects") {
                _applyRows(w, s)
                projectsRead = true
            } else if (w === "collections") {
                const all = _applyRows(w, s)
                collectionsRead = true
                for (const id of named) {
                    if (!all.some(c => c.id === id))
                        sourceDeleted("collection:" + id)
                }
                _readBackRestore(all)
            } else {
                inboxCount = s.count
                inboxMore = s.more
            }
        }
        _done(w)
    }

    // The rows of a projects or collections answer, listed; the collections' are returned.
    function _applyRows(w, s) {
        if (w === "projects") {
            projects = Array.isArray(s.projects) ? s.projects.filter(p => p && typeof p.project === "string" && p.project !== "") : []
            return projects
        }
        const all = Array.isArray(s.collections) ? s.collections.filter(c => c && typeof c.id === "string" && c.id !== "") : []
        // The quick collection first, as the core lists it; the others in the file's order.
        collections = all.filter(c => c.builtin === "quick").concat(all.filter(c => c.builtin !== "quick"))
        return all
    }

    // `named`: the collections events named before the read, kept for the next one (in the same
    // workspace).
    function _readFailed(w, e, asked, named) {
        readMessage = "The " + (w === "inbox" ? "Inbox" : w) + " couldn't be read: "
                      + shown(e && e.message ? e.message : "the core didn't answer.", 200)
        if (asked === workspaceId()) {
            for (const id of named || [])
                _named[id] = true
        }
        _setFailed(w, true)
        _done(w)
    }

    // Whether `w`'s read failed. Once none has, "Try again" hides: the keyboard, if on it, goes to
    // the list.
    function _setFailed(w, failed) {
        _failed[w] = failed
        readFailed = ["projects", "collections", "inbox"].some(l => !!_failed[l])
        if (!readFailed && tryAgainButton.activeFocus)
            view.forceActiveFocus(Qt.OtherFocusReason)
    }

    // "Try again": the lists whose read failed, read again.
    function tryAgain() {
        for (const w of ["projects", "collections", "inbox"]) {
            if (_failed[w])
                reread(w)
        }
    }

    // ---- events -------------------------------------------------------------------------------

    property var _subs: []

    function _follow() {
        for (const s of _subs)
            s.unsubscribe()
        _subs = []
        if (!active || !core)
            return
        _subs = [CoreCall.subscribe(core, "workspace", root, (kind, seq, data) => root._workspaceEvent(kind, data)),
                 CoreCall.subscribe(core, "inbox", root, (kind, seq, data) => {
                     if (kind === "event") {
                         if (!inboxAgain.running)
                             inboxAgain.start()
                         if (data && typeof data === "object")
                             root.inboxEvent(data)
                     } else if (kind === "snapshot" || kind === "resync_required") {
                         root.reread("all")
                         root.inboxResynced()
                     }
                 })]
    }

    function _workspaceEvent(kind, data) {
        if (kind === "snapshot" || kind === "resync_required") {
            reread("all")
            return
        }
        if (kind !== "event" || !data)
            return
        switch (data.kind) {
        case "collection":
            if (typeof data.id === "string" && data.id !== "")
                _named[data.id] = true
            reread("collections")
            if (typeof data.replaced_entry_id === "string" && data.replaced_entry_id !== "") {
                const name = data.previous && typeof data.previous.name === "string" ? data.previous.name
                           : (collections.find(c => c.id === data.id) || {}).name || ""
                recentlyDeleted = {entryId: data.replaced_entry_id, name: name, replaced: true, id: data.id}
            }
            break
        case "rescan":
        case "git_resumed":
            reread("projects")
            reread("collections")
            break
        case "default_changed":
            _newWorkspace()
            break
        case "asset_changed":
            if (projectsRead && typeof data.project === "string" && !projects.some(p => p.project === data.project)
                    && !projectsAgain.running)
                projectsAgain.start()
            break
        }
    }

    // The Inbox's count: read again at most once a second (an import sends an event an item).
    Timer {
        id: inboxAgain
        interval: 1000
        onTriggered: root.reread("inbox")
    }

    // A project the list doesn't hold: read again, at most once a second.
    Timer {
        id: projectsAgain
        interval: 1000
        onTriggered: root.reread("projects")
    }

    // Another workspace: nothing of the old one is offered, and everything is read again.
    function _newWorkspace() {
        _workspace = workspaceId()
        projects = []
        collections = []
        inboxCount = -1
        inboxMore = false
        projectsRead = false
        collectionsRead = false
        _named = {}
        recentlyDeleted = null
        _lostRestore = null
        message = ""
        dialog.close()
        reread("all")
    }

    // The core the reads were started on (null: none started).
    property var _startedOn: null

    // Starts the reads and the events once per core, when active.
    function _start_all() {
        const on = active ? core : null
        if (on === _startedOn)
            return
        _startedOn = on
        _workspace = workspaceId()
        _follow()
        reread("all")
    }

    onActiveChanged: _start_all()
    onCoreChanged: _start_all()
    Component.onCompleted: {
        place()
        if (active)
            _start_all()
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onWorkspaceChanged() {
            if (root.active && root.workspaceId() !== root._workspace)
                root._newWorkspace()
        }
        function onConnectionChanged() {
            if (!root.connected)
                return
            for (const w of ["projects", "collections", "inbox"]) {
                if (root._failed[w] || (w === "collections" && root._lostRestore && root._lostRestore.key === ""))
                    root.reread(w)
            }
        }
    }

    // ---- writes -------------------------------------------------------------------------------

    // The refusal's words for the dialog: `collection.name_taken` in the spec's words.
    function refusalText(e, name) {
        if (e && e.code === "collection.name_taken")
            return "A saved search or collection is already called " + shown(name, 80) + "."
        return shown(e && e.message ? e.message : "the core didn't answer.", 200)
    }

    function newCollection() {
        if (!connected)
            return
        message = ""
        dialog.openFor("collection", "")
    }

    // "Save search": the current filters as a saved search's rule.
    function saveSearch() {
        if (!connected || !searchSavable)
            return
        message = ""
        dialog.openFor("search", "")
    }

    function renameShown() {
        if (!connected || !shownEditable)
            return
        message = ""
        const id = shownRow.id
        const c = collections.find(c => c.id === id)
        dialog.openFor("rename", c ? c.name : "", c ? c.name : "")
        dialog.renaming = id
    }

    function _submitted(name) {
        let args
        if (dialog.mode === "rename")
            args = {id: dialog.renaming, name: name}
        else if (dialog.mode === "search")
            args = {name: name, rule: Object.assign({}, filters, chosen.startsWith("project:")
                                                                  ? {project: chosen.slice("project:".length)} : {})}
        else
            args = {name: name, refs: []}
        CoreCall.call(core, "collection.save", args, {
            owner: root,
            ok: r => {
                const s = (r && r.structured) || {}
                dialog.close()
                if (typeof s.replaced_entry_id === "string" && s.replaced_entry_id !== "")
                    root.recentlyDeleted = {entryId: s.replaced_entry_id, name: s.collection ? s.collection.name : name, replaced: true,
                                            id: s.collection && typeof s.collection.id === "string" ? s.collection.id : String(args.id || "")}
                root.reread("collections")
            },
            error: e => dialog.refuse(root.refusalText(e, name))
        })
    }

    function deleteShown() {
        if (!connected || !shownEditable)
            return
        const id = shownRow.id
        const c = collections.find(c => c.id === id)
        const name = c ? c.name : ""
        message = ""
        CoreCall.call(core, "collection.delete", {id: id}, {
            owner: root,
            ok: r => {
                const s = (r && r.structured) || {}
                if (typeof s.entry_id === "string" && s.entry_id !== "")
                    root.recentlyDeleted = {entryId: s.entry_id, name: name, replaced: false, id: id}
                root.sourceDeleted("collection:" + id)
                // The button goes off once the source shown falls back: the keyboard to the list.
                if (deleteButton.activeFocus)
                    view.forceActiveFocus(Qt.OtherFocusReason)
                root.reread("collections")
            },
            error: e => root.message = "“" + root.shown(name, 80) + "” wasn't deleted: " + root.refusalText(e, name)
        })
    }

    // A deleted list's restore that lost its connection, read back from the collections read
    // `all` (see the header).
    function _readBackRestore(all) {
        const r = _lostRestore
        if (!r || r.key !== "" || r.workspace !== workspaceId())
            return
        const name = "“" + shown(r.recent.name, 80) + "”"
        const said = message === r.words
        if (all.some(c => c.id === r.recent.id)) {
            _lostRestore = null
            if (restoreButton.activeFocus)
                view.forceActiveFocus(Qt.OtherFocusReason)
            if (recentlyDeleted === r.recent)
                recentlyDeleted = null
            if (said)
                message = name + " is back."
            return
        }
        const now = String(core.coreInstance || "")
        if (r.instance !== "" && now !== "" && now !== r.instance && connected) {
            _lostRestore = null
            if (said)
                message = name + " wasn't brought back."
        }
    }

    // A replaced list's words go once its source is shown or the line's entry changes.
    // `opened`: a source just chosen, the one shown already included (`choose`); else `chosen`.
    function _lookedAt(opened) {
        const r = _lostRestore
        const at = opened === undefined ? chosen : opened
        if (!r || r.key === "" || (at !== r.key && recentlyDeleted === r.recent))
            return
        _lostRestore = null
        if (message === r.words)
            message = ""
    }

    onRecentlyDeletedChanged: _lookedAt()

    // `map` with `id` on or off, a new object (a binding sees it).
    function _marked(map, id, on) {
        const m = Object.assign({}, map)
        if (on)
            m[id] = true
        else
            delete m[id]
        return m
    }

    function restoreRecent() {
        const recent = recentlyDeleted
        if (!connected || !recent || _restoring[recent.entryId] === true)
            return
        const id = recent.entryId
        _restoring = _marked(_restoring, id, true)
        message = ""
        _lostRestore = null
        const instance = String(core.coreInstance || "")
        const ws = workspaceId()
        const ended = () => {
            root._restoring = root._marked(root._restoring, id, false)
            root._slowRestores = root._marked(root._slowRestores, id, false)
        }
        CoreCall.call(core, "trash.restore", {entry_id: id}, {
            owner: root,
            slowAfterMs: root.slowWaitMs,
            slow: () => root._slowRestores = root._marked(root._slowRestores, id, true),
            ok: () => {
                ended()
                // The button goes with its line: the keyboard to the list.
                if (restoreButton.activeFocus)
                    view.forceActiveFocus(Qt.OtherFocusReason)
                if (root.recentlyDeleted === recent)
                    root.recentlyDeleted = null
                root.reread("collections")
            },
            error: e => {
                ended()
                const name = "“" + root.shown(recent.name, 80) + "”"
                if (e && e.code === "core.unreachable" && !(e.data && e.data.sent === false)) {
                    if (recent.replaced) {
                        // The row that holds its id now: what to open, by its name there.
                        const c = root.collections.find(c => c.id === recent.id)
                        const holder = c ? "“" + root.shown(c.name, 80) + "”" : name
                        root.message = "The earlier list of " + name + " may or may not be back: the connection was lost "
                                       + "before the answer came. Open " + holder + " under "
                                       + (c && c.kind === "search" ? "Saved searches" : "Collections")
                                       + " to see which list it holds."
                    } else {
                        root.message = name + " may or may not be back: the connection was lost before the answer "
                                       + "came. The sources list will show it if it is."
                    }
                    root._lostRestore = {recent: recent, instance: instance, workspace: ws, words: root.message,
                                         key: recent.replaced ? "collection:" + String(recent.id || "") : ""}
                    if (!recent.replaced && root.connected)
                        root.reread("collections")
                    return
                }
                root.message = name + " wasn't brought back: "
                               + root.shown(e && e.message ? e.message : "the core didn't answer.", 200)
            }
        })
    }

    // ---- the list -----------------------------------------------------------------------------

    function place() {
        const next = rows
        let same = sourceModel.count === next.length
        for (let i = 0; same && i < next.length; ++i)
            same = sourceModel.get(i).key === next[i].key
        if (same) {
            for (let i = 0; i < next.length; ++i) {
                const r = sourceModel.get(i)
                if (r.name !== next[i].name)
                    sourceModel.setProperty(i, "name", next[i].name)
                if (r.count !== next[i].count)
                    sourceModel.setProperty(i, "count", next[i].count)
            }
            return
        }
        const key = view.currentIndex >= 0 && view.currentIndex < sourceModel.count ? sourceModel.get(view.currentIndex).key : chosen
        sourceModel.clear()
        for (const r of next)
            sourceModel.append(r)
        view.currentIndex = key === "" ? -1 : next.findIndex(r => r.key === key)
    }

    onRowsChanged: place()
    // The current row follows the source shown.
    onChosenChanged: {
        view.currentIndex = rows.findIndex(r => r.key === chosen)
        _lookedAt()
    }

    function choose(index) {
        if (index < 0 || index >= sourceModel.count)
            return
        const key = sourceModel.get(index).key
        sourceChosen(key)
        // Chosen while already shown: `chosen` doesn't change, and the words still go.
        _lookedAt(key)
    }

    spacing: Theme.spacing / 2

    Text {
        width: parent.width
        text: "Sources"
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize + 1
        font.bold: true
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    ListView {
        id: view
        objectName: "sourceList"
        width: parent.width
        height: contentHeight
        interactive: false
        activeFocusOnTab: true
        keyNavigationEnabled: true
        highlightMoveDuration: 0

        Accessible.role: Accessible.List
        Accessible.name: "Sources"

        model: ListModel {
            id: sourceModel
        }

        Keys.onSpacePressed: event => {
            root.choose(currentIndex)
            event.accepted = currentIndex >= 0
        }
        Keys.onReturnPressed: event => {
            root.choose(currentIndex)
            event.accepted = currentIndex >= 0
        }
        Keys.onEnterPressed: event => {
            root.choose(currentIndex)
            event.accepted = currentIndex >= 0
        }
        // With the keyboard, the chosen source's row first.
        onActiveFocusChanged: {
            if (activeFocus && currentIndex < 0 && count > 0) {
                const at = root.rows.findIndex(r => r.key === root.chosen)
                currentIndex = at >= 0 ? at : 0
            }
        }
        onCurrentItemChanged: {
            if (activeFocus && currentItem)
                root.reveal(currentItem)
        }

        // Each group's heading is drawn on its first row (not a ListView section: a section item
        // the view reuses after the rows are listed anew can keep an earlier group's name).
        delegate: Item {
            id: row

            required property int index
            required property string key
            required property string kind
            required property string heading
            required property string name
            required property string count
            readonly property bool isChosen: key === root.chosen

            objectName: "source_" + key
            width: ListView.view.width
            height: body.y + body.height

            Accessible.role: Accessible.ListItem
            Accessible.name: name + (kind === "quick" ? ", quick collection" : kind === "search" ? ", saved search"
                                     : kind === "collection" ? ", collection" : "")
                             + (kind === "inbox" && count !== "" ? ", " + count + " new" : "")
                             + (isChosen ? ", shown" : "")
            Accessible.selected: isChosen

            Text {
                id: headingText
                width: parent.width
                visible: row.heading !== ""
                topPadding: Theme.spacing / 2
                bottomPadding: Theme.spacing / 4
                text: row.heading
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 1
                font.bold: true
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }

            Rectangle {
                id: body
                objectName: "rowBody"
                y: headingText.visible ? headingText.implicitHeight : 0
                width: parent.width
                height: Math.max(nameText.implicitHeight, countText.implicitHeight) + Theme.spacing
                radius: Theme.radius
                color: row.isChosen ? Theme.surfaceRaised : mouse.containsMouse ? Qt.darker(Theme.surfaceRaised, 1.1) : "transparent"
                border.width: row.ListView.isCurrentItem && view.activeFocus ? Theme.focusWidth : 0
                border.color: Theme.focus

                // The chosen source's mark.
                Rectangle {
                    visible: row.isChosen
                    width: 3
                    height: parent.height - Theme.spacing / 2
                    anchors.verticalCenter: parent.verticalCenter
                    radius: 1
                    color: Theme.accent
                }

                Text {
                    id: nameText
                    objectName: "sourceName"
                    x: Theme.spacing
                    width: (countText.visible ? countText.x : parent.width) - x - Theme.spacing / 2
                    anchors.verticalCenter: parent.verticalCenter
                    text: row.name
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    font.bold: row.isChosen
                    font.italic: row.kind === "all"
                }

                Text {
                    id: countText
                    objectName: "sourceCount"
                    visible: row.count !== ""
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.spacing / 2
                    anchors.verticalCenter: parent.verticalCenter
                    text: row.count
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize - 1
                }

                MouseArea {
                    id: mouse
                    anchors.fill: parent
                    hoverEnabled: true
                    onClicked: {
                        view.currentIndex = row.index
                        view.forceActiveFocus(Qt.MouseFocusReason)
                        root.choose(row.index)
                    }
                }
            }
        }
    }

    // The list's own controls.
    Flow {
        width: parent.width
        spacing: Theme.spacing / 2

        LButton {
            id: newCollectionButton
            objectName: "newCollection"
            text: "New collection"
            core: root.core
            requiresCore: true
            onClicked: root.newCollection()
        }

        // A disabled button gets no hover: its holder's says why it is off.
        Item {
            width: saveSearchButton.width
            height: saveSearchButton.height

            HoverHandler {
                id: saveSearchHover
            }

            LButton {
                id: saveSearchButton
                objectName: "saveSearch"
                readonly property string why: root.searchSavable ? "" : "A search can be saved from a project or from All."
                text: "Save search"
                core: root.core
                requiresCore: true
                enabled: root.searchSavable
                Accessible.description: why
                onClicked: root.saveSearch()
            }

            QQC.ToolTip {
                id: saveSearchTip
                objectName: "saveSearchTip"
                visible: saveSearchHover.hovered && saveSearchButton.why !== ""
                text: saveSearchButton.why
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontSize
            }
        }

        LButton {
            id: renameButton
            objectName: "renameCollection"
            text: "Rename"
            core: root.core
            requiresCore: true
            enabled: root.shownEditable
            Accessible.name: root.shownEditable ? "Rename " + root.shownTarget : text
            onClicked: root.renameShown()
        }

        LButton {
            id: deleteButton
            objectName: "deleteCollection"
            text: "Delete"
            core: root.core
            requiresCore: true
            enabled: root.shownEditable
            Accessible.name: root.shownEditable ? "Delete " + root.shownTarget : text
            onClicked: root.deleteShown()
        }
    }

    // "Recently deleted": the latest deleted or replaced list (its line), and its restore under it.
    Column {
        id: recentLine
        objectName: "recentlyDeleted"
        width: parent.width
        visible: root.recentlyDeleted !== null
        spacing: Theme.spacing / 4

        Text {
            id: recentText
            objectName: "recentlyDeletedText"
            width: parent.width
            text: !root.recentlyDeleted ? ""
                  : root.recentlyDeleted.replaced ? "Recently deleted: the earlier list of “" + root.shown(root.recentlyDeleted.name, 120) + "”"
                  : "Recently deleted: “" + root.shown(root.recentlyDeleted.name, 120) + "”"
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        LButton {
            id: restoreButton
            objectName: "restoreRecent"
            text: "Restore"
            core: root.core
            requiresCore: true
            Accessible.name: "Restore " + recentText.text.replace(/^Recently deleted: /, "")
            Accessible.description: root.restoring ? "Its restore is out." : ""
            enabled: !root.restoring
            onClicked: root.restoreRecent()
        }

        SlowWaitLine {
            id: restoreSlowLine
            objectName: "restoreSlowLine"
            kind: "hide"
            shown: root.restoreSlow
            buttonDescription: "Hides this line. The restore goes on, and this list shows what it came to."
            onChosen: {
                // The button goes with the line: the keyboard to the list.
                if (restoreSlowLine.button.activeFocus)
                    view.forceActiveFocus(Qt.OtherFocusReason)
                root._slowRestores = root._marked(root._slowRestores, root.recentlyDeleted.entryId, false)
            }
        }
    }

    Text {
        objectName: "sourceMessage"
        width: parent.width
        visible: text !== ""
        text: root.message
        textFormat: Text.PlainText
        elide: Text.ElideRight
        maximumLineCount: 2
        wrapMode: Text.Wrap
        color: Theme.warning
        font.pixelSize: Theme.fontSize - 1
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // A list's read failed: which, and "Try again", which reads the lists that failed again.
    Text {
        objectName: "sourceReadMessage"
        width: parent.width
        visible: root.readFailed
        text: root.readMessage
        textFormat: Text.PlainText
        elide: Text.ElideRight
        maximumLineCount: 2
        wrapMode: Text.Wrap
        color: Theme.warning
        font.pixelSize: Theme.fontSize - 1
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    LButton {
        id: tryAgainButton
        objectName: "sourcesTryAgain"
        visible: root.readFailed
        text: "Try again"
        core: root.core
        requiresCore: true
        onClicked: root.tryAgain()
    }

    CollectionDialog {
        id: dialog
        // The entry a rename is of.
        property string renaming
        parent: root.Window.contentItem
        core: root.core
        onSubmitted: name => root._submitted(name)
    }
}
