// The Inspector (APP-145, APP-148, CORE-156; Appendix J "Inspector"; OD-16; P4c-R29, P4c-R36): what
// is selected in the Asset browser or Review, read from the shell's one Selection and nothing else.
//
// What it shows, decided at each `selectionChanged` (and when `selection` is set):
//   - an Inbox item (`Selection.source` "inbox", its row in `Selection.rows`): InboxItemView, from
//     the row; no AssetDetail (P4c-R29);
//   - one asset (`Selection.scope` "active" with an active item, one ref selected, or a
//     `Selection.active` that isn't among `Selection.refs`, however many are selected: the
//     browser's unlisted way): the asset view, a header
//     (InspectorHeader) over the scope chip, a state line, the tab row and the tabs, and the
//     actions area below, all on one AssetDetail whose `assetRef` is that ref;
//   - several selected in the grid: SeveralSelected, from `Selection.rows`;
//   - nothing: one plain line.
// An asset whose ref is of a workspace other than the one `core.workspace` shows (the one a switch
// left), or several selected of which any is, is shown as nothing (Refs.ofWorkspace): AssetDetail
// gets no ref, nothing can be written, and the keyboard goes to what is shown. It shows again when
// that workspace does, or when the selection names assets of the workspace shown. An Inbox row
// names no workspace (its ref is its import id); the browser clears the selection at a switch.
//
// Reads: nothing is read, and no `asset:` topic is followed, before the panel is shown (`shown`,
// P4c-R18), and the several view's values aren't worked out before then either. AssetDetail is
// active only while the panel is shown and visible and there is exactly one asset to show; while it
// isn't, it follows no topic, and when it turns on again a read must land before writes are on. The views are made when first needed
// (the asset view at the first asset, SeveralSelected when several are first selected,
// InboxItemView at the first Inbox item) and kept; a tab other than Info is made when it is first
// shown. Nothing here runs a timer.
//
// The tabs: `tabs` lists them in the owner's order, Info, Versions, Notes (NotesTab), Links (OD-16).
// A tab's file is loaded with `panel` (this panel) as its one initial property. The actions
// area under the tabs (`actionsArea`, objectName "inspectorActions") holds InspectorActions
// (`actions`): the repair and trust blocks, Deprecate and Move to trash, and the one helper every
// Inspector action is sent through (`actions.run`), the Versions tab's included.
//
// Edits (APP-145): a marks or tags edit goes to every selected ref when the scope chip reads
// "Applies to N selected", and to `Selection.active` only when it reads "Applies to the active
// item"; with one asset in the grid, to that asset. `edit(field, args)` sends one `asset.mark` per
// asset (the tool takes one), in `Selection.refs` order, at most `editsAtOnce` (8) unanswered at a
// time; another edit of the same field waits for the batch out. The cap and the queue are per field
// (rating, label, tags): batches of different fields run side by side, so up to 24 calls can be
// unanswered at once. A batch that ends well shows nothing
// more; one with failures sets `editError`, in BatchWords' words: how many changes weren't applied,
// with the first failure's words from the core ("N changes weren't applied: …"), but only while
// `selectionGeneration` is the one the edit was made under (it
// rises when the selected refs, the asset shown or the mode change, and clears the line). The
// panel keeps the confirmed marks per ref (`confirmed`): a batch gathers its answers and merges
// them once when it ends, for the refs still selected, with one pass of the several view's values;
// while it is out, the view shows the values from before. An answer is trusted for the field its
// own call set and nothing else (the core runs each call on its own, so the order answers arrive
// in isn't the order it applied them in), so a ref's record holds the fields confirmed so far and
// the view takes the others from the row; batches of one field run one after another, so the last
// to end holds that field's newest answer. The records are dropped at the next
// `selectionChanged`. While a batch of more than `editsAtOnce` targets is out, `editProgress` reads
// "Changing N assets…" (set when it starts, cleared when it ends, not per answer), under the same
// selection-generation rule as the failure line.
//
// An edit reaches only the workspace and the connection it was made in (a call names only
// `{project, asset_id}`). Each batch is stamped with the workspace's id and the connection's
// session (`_session`, which rises each time the connection leaves "ready"). When the connection
// leaves "ready", or the workspace's id changes, every batch out stops sending (its targets not yet
// sent are dropped; it ends when its calls out settle) and every batch waiting is dropped; nothing is
// sent unless the connection is "ready" on the batch's workspace and session. A call answered with
// a connection failure (`core.unreachable`) stops its own batch and the batches waiting in its
// session at once, as a lost connection does: the answer can come before the change of
// `core.connection` does. The line then says, in BatchWords' words, how
// many changes weren't applied and why, and how many may not have been applied (the dropped
// batches' calls out at the change): "N changes weren't applied: the core isn't connected, so
// nothing was sent. M changes may not have been applied: the connection closed while it was under
// way; it may have run." (one sentence alone when the other count is 0). A call out that is
// answered afterwards with anything but a connection failure counts as applied (or refused) and
// comes off M; one answered `core.unreachable` whose `data.reason` says nothing was sent moves from
// M to N; one with no reason the bridge names stays in M with the bridge's message as its reason.
// The line is brought up to date when the dropped batch's last call settles. That line isn't under
// the generation rule (a workspace change clears the selection, and the user must still be told):
// it stays until the next edit. N's reason becomes the workspace's change when the workspace that
// comes next isn't the dropped batches' own (a real switch goes through "connecting" first); once
// the connection is ready again in their own, the reason stays through a later switch. A dropped
// batch's answers that come after it leave the next edit's line alone. A
// dropped batch's answers merge nothing into another workspace's records, and its failures show no
// line of their own.
//
// The several view's values are worked out only while the panel is visible; a selection changed
// while it is hidden is worked out once when it is visible again.
//
// Known limit: with several selected, the shared values come from `Selection.rows`, the rows as the
// browser listed them when it last wrote the selection, and the panel's own confirmed edits. No
// asset is read for them. A change made elsewhere to a selected asset shows when the browser next
// writes the selection.
//
// Gone (Review Focus 4): an asset in the trash, renamed or moved, or that no longer exists says so;
// the header keeps the last name shown and every write control is disabled, the reason in its
// accessible description. A failed read keeps what is shown, says so with the core's words and
// offers "Try again"; writes stay enabled only if a read of this asset landed before.
//
// Links: a filter link calls `shell.openPanelOn("browser", "setFilter", {field, value}, true)`, with
// `field` the `assets.query` argument (project, status, type a text; tags, label, flag a one-item
// list; rating_min a whole number) and no `source`, so the browser keeps its source for every field
// but `project`. A link to another asset calls `shell.openPanelOn("browser", "showAsset", ref,
// false)`; when the shown asset changes because of it, the keyboard goes to the tab row.
//
// Keys: the panel adds no letter key and no scope binding. Every string from the workspace, the
// Inbox or the core is shown as plain text through Core.shownText, elided.
//
// What the shell passes (DockedPanel, ShellWindow.createDock) is declared with a literal default or
// none, never a binding; only `core` and `title` are required (setSource's initial properties).
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../hardware/HardwareFormat.js" as Format
import "InspectorScroll.js" as Scroll
import "../../core/BatchWords.js" as BatchWords
import "../../core/Refs.js" as Refs
import "../../core/StatusWords.js" as StatusWords

FocusScope {
    id: root

    required property var core
    required property string title
    // True from the first time the panel is on the screen, then for good (P4c-R18). Set by its dock.
    property bool shown
    // The shell's one Selection (set after Component.onCompleted, before `shown` can turn true).
    property var selection: null
    // The shell (openPanelOn), or null.
    property var shell: null

    // ---- what is shown ------------------------------------------------------------------------

    // "none", "asset", "several" or "inbox".
    readonly property string mode: _mode
    // The asset shown ("" unless `mode` is "asset").
    readonly property string assetRef: _mode === "asset" ? _assetRef : ""
    // The Inbox item's row (AssetListModel.get's map), or null.
    readonly property var inboxRow: _mode === "inbox" ? _inboxRow : null
    readonly property alias detail: detail
    // The several-selected view's values ({count, project, type, status, approved_version, rating,
    // label: {mixed, value}, tags: {common, mixed}}), or null before its first pass.
    readonly property var shared: _shared
    // How many shared-value passes have run (a test reads it).
    readonly property int passCount: _passCount
    // The confirmed marks per ref ({tags, rating, label}, each only once an edit of that field
    // confirmed it: a record may hold one, two or three), dropped at the next selectionChanged.
    readonly property var confirmed: _confirmed
    // Rises whenever the set of selected refs, the asset shown or the mode changes. An edit is
    // stamped with it: its failure line shows only while it is unchanged.
    readonly property int selectionGeneration: _gen
    // The last batch's failures in words, or how many changes weren't sent and why, or "".
    property string editError
    // While a batch of more than `editsAtOnce` targets is out: "Changing N assets…" (the one started
    // last), else "". Set when the batch starts and cleared when it ends, not per answer; like
    // `editError`, it belongs to the selection it was made for.
    readonly property string editProgress: _progress
    // The most `asset.mark` calls out at once.
    readonly property int editsAtOnce: 8

    // The views, each null until first needed.
    readonly property Item assetView: assetLoader.item
    readonly property Item severalView: severalLoader.item
    readonly property Item inboxView: inboxLoader.item
    // The item below the tabs that holds the actions, and the actions (InspectorActions), each
    // null until the asset view is made.
    readonly property Item actionsArea: assetLoader.item ? assetLoader.item.actionsArea : null
    readonly property Item actions: assetLoader.item ? assetLoader.item.inspectorActions : null

    // The tabs, in the owner's order (OD-16): Info, Versions, Notes (Task 24), Links.
    readonly property var tabs: [
        {key: "info", title: "Info", source: "InfoTab.qml"},
        {key: "versions", title: "Versions", source: "VersionsTab.qml"},
        {key: "notes", title: "Notes", source: "NotesTab.qml"},
        {key: "links", title: "Links", source: "LinksTab.qml"}
    ]

    readonly property bool connected: !!core && core.connection === "ready"
    // The scope chip's words, or "" when it isn't shown.
    readonly property string chipText: _mode === "several" ? "Applies to " + _refsCount + " selected"
                                     : _mode === "asset" && _scope === "active" ? "Applies to the active item"
                                     : ""
    // Why the shown asset is gone, in words, or "".
    readonly property string goneText: !detail.gone ? "" : StatusWords.gone(detail.goneReason)
    // Why an edit can't be made now, in words, or "" when it can.
    readonly property string writeBlock: {
        if (!connected)
            return "Needs the core, which isn't connected."
        if (_mode === "several")
            return ""
        if (_mode !== "asset")
            return "Nothing to change."
        if (detail.gone)
            return goneText
        if (_landed === "" || _landed !== keyOf(_assetRef))
            return detail.error !== undefined ? "The asset couldn't be read." : "The asset is being read."
        return ""
    }
    readonly property bool canWrite: writeBlock === ""
    // The asset view's state line: gone, a failed read, reading, or out of date.
    readonly property string stateText: {
        if (_mode !== "asset")
            return ""
        if (detail.gone)
            return goneText
        if (detail.error !== undefined)
            return "Couldn't read the asset: " + shownText(detail.error && detail.error.message
                                                       ? detail.error.message : "no reason given", 300)
        if (!detail.loaded)
            return "Reading the asset…"
        if (!connected)
            return "The core isn't connected: this may be out of date."
        return ""
    }
    // The header's words ({name, ref, type, status, path, mediaKind}), kept while the asset is gone.
    readonly property var headerWords: _header

    // What the selection names ("none", "asset", "several" or "inbox"), and the asset it names.
    property string _chosenMode: "none"
    property string _chosenRef
    // `_chosenRef` when it is of the workspace `core.workspace` shows, else "": the ref AssetDetail
    // reads and the panel's calls go to. An asset of another workspace (the one the panel left), or
    // several selected not all of the workspace shown, show as nothing selected.
    readonly property string _assetRef: Refs.ofWorkspace(_chosenRef, _workspaceId()) ? _chosenRef : ""
    readonly property bool _severalHere: _chosenMode !== "several" || !selection
                                         || Array.from(selection.refs || []).every(r => Refs.ofWorkspace(r, _workspaceId()))
    readonly property string _mode: (_chosenMode === "asset" && _assetRef === "") || !_severalHere ? "none" : _chosenMode
    property var _inboxRow: null
    property string _scope: "grid"
    property int _refsCount: 0
    property var _shared: null
    property int _passCount: 0
    property var _confirmed: ({})
    property int _gen: 0
    // The refs last read, joined: a new set raises `_gen`.
    property string _refsKey
    // The asset (its key) whose read last landed, or "".
    property string _landed
    property var _header: ({name: "", ref: "", type: "", status: "", path: "", mediaKind: "other"})
    // The tab shown, by key.
    property string _tabKey: "info"
    // A link of the panel's own was chosen: the next change of the asset shown takes the keyboard
    // to the tab row.
    property bool _linkFocus: false
    // The edit batches out and waiting, by field ("rating", "label", "tags").
    property var _running: ({})
    property var _waiting: ({})
    // The batches of more than `editsAtOnce` targets out, in the order they started.
    property var _longJobs: []
    property string _progress
    // Rises each time the connection leaves "ready": a batch made before it sends nothing more.
    property int _session: 0
    // The changes not sent since the last edit, and whether `editError` says so (then it stays
    // through a generation rise).
    property int _unsent: 0
    // The calls out of the dropped batches that may not have been applied, and why they were dropped.
    property int _maybe: 0
    property string _unsentWhy
    property string _maybeWhy: BatchWords.reason("closed")
    readonly property var _changes: ["change", "changes"]
    // The workspace of the batches the line is about.
    property string _unsentWorkspace
    // Rises with each edit: a dropped batch counts toward the line only while it is unchanged.
    property int _unsentRound: 0
    property bool _unsentShown: false
    // The line's changes were dropped on a lost connection and no `ready` has come since: a later
    // workspace change says it changed. Once the connection is ready, the line keeps its reason.
    property bool _unsentLost: false
    // A shared pass was skipped while the panel was hidden.
    property bool _passOwed: false
    // Each view, made once it is first needed.
    property bool _assetMade: false
    property bool _severalMade: false
    property bool _inboxMade: false

    // ---- text ---------------------------------------------------------------------------------

    // Workspace, Inbox or core text as shown (P4a-R8): control characters removed, direction and
    // zero-width characters as markers, cut to `max` characters.
    function shownText(text, max) {
        return Core.shownText(text === undefined || text === null ? "" : String(text), max || 200)
    }

    // A status or a type by its id (P4c-R37), underscores read as spaces.
    function idWords(id, max) {
        return shownText(String(id === undefined || id === null ? "" : id).replace(/_/g, " "), max || 60)
    }

    // An RFC 3339 time in local time, "yyyy-MM-dd HH:mm"; the text itself when it isn't one.
    function when(utc) {
        const ms = Date.parse(String(utc || ""))
        return isNaN(ms) ? shownText(utc, 40) : Qt.formatDateTime(new Date(ms), "yyyy-MM-dd HH:mm")
    }

    // A size in bytes: "500 B", "30 KiB", "1.2 MiB", "6.5 GiB".
    function sizeText(bytes) {
        const units = [[1073741824, " GiB"], [1048576, " MiB"], [1024, " KiB"]]
        for (const [size, unit] of units) {
            if (bytes >= size)
                return Format.oneDecimal(bytes / size) + unit
        }
        return Format.group(bytes) + " B"
    }

    // ---- refs ---------------------------------------------------------------------------------

    // An asset's identity in a ref: `lil://<ws>/<project>/<asset_id>`, without version or hash.
    function keyOf(ref) {
        const m = /^(?:lil|ww):\/\/([^\/]+)\/([^\/@#]+)\/([^\/@#]+)/.exec(String(ref || ""))
        return m ? "lil://" + m[1] + "/" + m[2] + "/" + m[3] : ""
    }

    // {project, asset_id} of a ref, or null.
    function nameOf(ref) {
        const m = /^(?:lil|ww):\/\/[^\/]+\/([^\/@#]+)\/([^\/@#]+)/.exec(String(ref || ""))
        return m ? {project: m[1], asset_id: m[2]} : null
    }

    // `lil://<ws>/` of the asset shown, or "".
    function workspacePrefix() {
        const m = /^(?:lil|ww):\/\/([^\/]+)\//.exec(_assetRef)
        return m ? "lil://" + m[1] + "/" : ""
    }

    // The asset a `uses` entry names, as a ref the browser can show (`lil://<ws>/<project>/<id>`),
    // or "" when it names none of this workspace's assets: a library or style input, text that
    // isn't a link, a ref of another workspace (I6: `<asset_id>@<v>`, `proj:<slug>/<asset_id>@<v>`,
    // `lil://…`). It is the name as written; the Links tab follows a renamed input by the row's
    // `resolved_ref` (where it resolves now) and uses this only for a row without one.
    function useTarget(text) {
        const t = String(text || "")
        const prefix = workspacePrefix()
        if (prefix === "")
            return ""
        const slug = "[a-z0-9][a-z0-9-]{0,62}"
        const id = "[a-z][a-z0-9_]{0,62}"
        const version = "@\\d+\\.\\d+\\.\\d+$"
        let m = new RegExp("^(" + id + ")" + version).exec(t)
        const here = nameOf(_assetRef)
        if (m && here)
            return prefix + here.project + "/" + m[1]
        m = new RegExp("^proj:(" + slug + ")/(" + id + ")" + version).exec(t)
        if (m)
            return prefix + m[1] + "/" + m[2]
        m = new RegExp("^(?:lil|ww)://([0-9a-f]{16})/(" + slug + ")/(" + id + ")(?:[@#].*)?$").exec(t)
        if (m && prefix === "lil://" + m[1] + "/")
            return prefix + m[2] + "/" + m[3]
        return ""
    }

    // The asset a `used_by` entry (`<project>/<asset_id>`) names, as a ref, or "".
    function usedByTarget(text) {
        const prefix = workspacePrefix()
        const m = /^([a-z0-9][a-z0-9-]{0,62})\/([a-z][a-z0-9_]{0,62})$/.exec(String(text || ""))
        return prefix !== "" && m ? prefix + m[1] + "/" + m[2] : ""
    }

    // A DetailRows model's rows as maps.
    function rowsOf(model) {
        const out = []
        const n = model ? model.rowCount() : 0
        for (let i = 0; i < n; ++i)
            out.push(model.get(i))
        return out
    }

    // ---- links --------------------------------------------------------------------------------

    // A filter link: the Asset browser shows its source filtered by `field` = `value`.
    function filter(field, value) {
        if (shell)
            shell.openPanelOn("browser", "setFilter", {field: field, value: value}, true)
    }

    // A link to another asset: the browser selects it (or shows it the unlisted way), and this
    // panel follows Selection.active; the keyboard stays here.
    function showLinked(ref) {
        if (!shell || ref === "")
            return
        _linkFocus = true
        shell.openPanelOn("browser", "showAsset", ref, false)
    }

    // The Inbox's Keep: the browser's flow (Task 17).
    function keepInbox(importId) {
        if (shell)
            shell.openPanelOn("browser", "keepInboxItem", {import_id: importId}, true)
    }

    // A tag chip's accessible description: its link, and its remove control or why that is off.
    function tagChipDescription() {
        return canWrite ? "Return shows the assets with this tag in the Asset browser; Delete removes it"
                        : "Return shows the assets with this tag in the Asset browser. It can't be removed now: "
                          + writeBlock
    }

    // After a tag chip of `owner` (a view) was removed, `at` its index in `chips` (a Repeater): the
    // keyboard goes to the chip that took its place, else the chip before it, else `field`. Only
    // when the keyboard didn't move on meanwhile: it is on `owner` or an item holding it, in the
    // panel (where it lands when the focused chip goes).
    function refocusChips(owner, chips, field, at) {
        const f = owner.Window.activeFocusItem
        if (!f || !_inside(f, root) || (f !== owner && !_inside(owner, f)))
            return
        const n = chips.count
        const i = Math.min(at, n - 1)
        const target = i >= 0 ? chips.itemAt(i) : field
        if (target)
            target.forceActiveFocus(Qt.TabFocusReason)
    }

    // ---- tabs ---------------------------------------------------------------------------------

    function tabIndex(key) {
        return tabs.findIndex(t => t.key === key)
    }

    function showTab(key) {
        if (tabIndex(key) >= 0)
            _tabKey = key
    }

    // The tab `key`'s item, or null while it isn't made.
    function tabPage(key) {
        return assetView ? assetView.page(key) : null
    }

    // ---- notes --------------------------------------------------------------------------------

    // A showNote waiting for its asset to be shown and read: {key, id, focus, workspace}, or null.
    property var _noteAsk: null

    // Review's pin click and the Notes list's hand-off (APP-165): the Notes tab opens on note `id`
    // of asset `ref` (an asset ref of this workspace; anything else is one warning and nothing
    // more). With that asset shown and read, the tab selects the row (NotesTab.showNote), the
    // filter moving to All when needed, and takes the keyboard only with `focus`. Otherwise the
    // ask waits for it, and is dropped when another asset is shown or the workspace changes.
    function showNote(arg, focus) {
        const ref = arg && arg.ref !== undefined && arg.ref !== null ? String(arg.ref) : ""
        const id = arg ? arg.id : undefined
        if (keyOf(ref) === "" || !Refs.ofWorkspace(ref, _workspaceId()) || typeof id !== "string" || id === "") {
            console.warn("Inspector: showNote needs an asset of this workspace and a note's id, so it is ignored.")
            return
        }
        _noteAsk = {key: keyOf(ref), id: id, focus: !!focus, workspace: _workspaceId()}
        _actOnNoteAsk()
    }

    function _actOnNoteAsk() {
        const ask = _noteAsk
        if (!ask)
            return
        if (ask.workspace !== _workspaceId()) {
            _noteAsk = null
            return
        }
        if (_mode !== "asset" || keyOf(_assetRef) !== ask.key || _landed !== ask.key)
            return
        _noteAsk = null
        showTab("notes")
        const page = tabPage("notes")
        if (page)
            page.showNote(ask.id, ask.focus)
    }

    on_LandedChanged: _actOnNoteAsk()
    // Another asset shown than the one asked for drops the ask.
    on_AssetRefChanged: {
        if (_noteAsk && _assetRef !== "" && keyOf(_assetRef) !== _noteAsk.key)
            _noteAsk = null
        else
            _actOnNoteAsk()
    }

    // The keyboard to the tab row's shown tab.
    function focusTabs() {
        if (assetView && _mode === "asset")
            assetView.focusTabs()
    }

    function _inside(item, ancestor) {
        for (let p = item; p; p = p.parent) {
            if (p === ancestor)
                return true
        }
        return false
    }

    // ---- the selection ------------------------------------------------------------------------

    function _readSelection() {
        const s = selection
        _confirmed = ({})
        let mode = "none"
        let ref = ""
        let inbox = null
        if (s) {
            const refs = s.refs || []
            const rows = s.rows || []
            const active = s.active || ""
            _scope = s.scope || "grid"
            _refsCount = refs.length
            if (s.source === "inbox") {
                const at = rows.findIndex(r => !!r && r.ref === active)
                if (at >= 0) {
                    mode = "inbox"
                    inbox = rows[at]
                } else if (active !== "") {
                    mode = "asset"
                    ref = active
                } else if (rows.length > 0) {
                    mode = "inbox"
                    inbox = rows[0]
                }
            } else if (_scope === "active" && active !== "") {
                mode = "asset"
                ref = active
            } else if (active !== "" && refs.indexOf(active) < 0) {
                // The browser's unlisted way: an active item outside the selection is shown alone,
                // and an edit goes to it alone.
                mode = "asset"
                ref = active
            } else if (refs.length > 1) {
                mode = "several"
            } else if (refs.length === 1) {
                mode = "asset"
                ref = active !== "" ? active : refs[0]
            } else if (active !== "") {
                mode = "asset"
                ref = active
            }
        } else {
            _scope = "grid"
            _refsCount = 0
        }
        const refsKey = s && s.refs ? Array.from(s.refs).join("\n") : ""
        if (refsKey !== _refsKey || mode !== _chosenMode || (mode === "asset" && keyOf(ref) !== keyOf(_chosenRef))
                || (mode === "inbox" && (!_inboxRow || !inbox || _inboxRow.ref !== inbox.ref))) {
            _refsKey = refsKey
            _gen += 1
            if (!_unsentShown)
                editError = ""
            _progress = ""
        }
        _show(mode, ref, inbox)
        if (mode === "several" && shown)
            Qt.callLater(root._pass)
    }

    function _show(mode, ref, inbox) {
        const hadFocus = root.activeFocus
        const before = _mode
        const newAsset = mode === "asset" && keyOf(ref) !== keyOf(_chosenRef)
        if (newAsset) {
            // The old asset's rows go with the new ref: a link of theirs holding the keyboard (the
            // panel's own link, or any on the Links tab) hands it to the tab row first.
            const focused = root.Window.activeFocusItem
            const links = tabPage("links")
            if (hadFocus && before === "asset" && (_linkFocus || (links && _inside(focused, links))))
                focusTabs()
            _landed = ""
            const name = nameOf(ref)
            _header = {name: shownText(name ? name.asset_id : ref, 200), ref: shownText(ref, 300), type: "", status: "",
                       path: "", mediaKind: "other"}
        }
        if (newAsset || mode !== before)
            _linkFocus = false
        if (mode === "asset") {
            _chosenRef = ref
            _assetMade = true
        } else if (mode === "several") {
            _severalMade = true
        } else if (mode === "inbox") {
            _inboxMade = true
        }
        _inboxRow = inbox
        _chosenMode = mode
        // A view that went away held the keyboard: it stays in the panel, on the view shown now.
        if (hadFocus && _mode !== before)
            Qt.callLater(root._focusView)
    }

    function _focusView() {
        if (_mode === "asset" && assetView)
            focusTabs()
        else if (_mode === "several" && severalView)
            severalView.forceActiveFocus(Qt.OtherFocusReason)
        else if (_mode === "inbox" && inboxView)
            inboxView.forceActiveFocus(Qt.OtherFocusReason)
        else {
            // The panel itself, not the hidden view this scope last gave the keyboard to.
            assetLoader.focus = false
            severalLoader.focus = false
            inboxLoader.focus = false
            root.forceActiveFocus(Qt.OtherFocusReason)
        }
    }

    onSelectionChanged: _readSelection()
    // A view the workspace guard hid or showed again held the keyboard: as `_show` does.
    on_ModeChanged: {
        if (activeFocus)
            Qt.callLater(root._focusView)
    }
    // The several view's values are worked out once the panel is shown, not before.
    onShownChanged: {
        if (shown && _mode === "several")
            Qt.callLater(root._pass)
    }
    // Nor while the panel is hidden: one pass when it is visible again, if one was skipped.
    onVisibleChanged: {
        if (visible && _passOwed)
            Qt.callLater(root._pass)
    }

    Connections {
        target: root.selection
        function onSelectionChanged() {
            root._readSelection()
        }
    }

    // ---- the several-selected view's values ---------------------------------------------------

    // The shared and "‹mixed›" values of `rows` (Selection.rows' maps), with `overlay`'s confirmed
    // marks over them, in one pass. Tags compare without regard to case, as the core's do.
    function computeShared(rows, overlay) {
        const keys = ["project", "type", "status", "approved_version", "rating", "label"]
        const out = {count: rows.length}
        const over = overlay || {}
        const valueOf = (r, k) => {
            // A kept record holds only the fields an edit confirmed; the others come from the row.
            const o = over[r.ref]
            if (k === "rating")
                return (o && o.rating !== undefined ? o.rating : r.rating) || 0
            if (k === "label")
                return (o && o.label !== undefined ? o.label : r.label) || ""
            if (k === "tags")
                return (o && o.tags !== undefined ? o.tags : r.tags) || []
            return r[k] === undefined || r[k] === null ? "" : r[k]
        }
        if (rows.length === 0) {
            for (const k of keys)
                out[k] = {mixed: false, value: k === "rating" ? 0 : ""}
            out.tags = {common: [], mixed: false}
            return out
        }
        const first = rows[0]
        for (const k of keys)
            out[k] = {mixed: false, value: valueOf(first, k)}
        const firstTags = Array.from(valueOf(first, "tags")).map(t => String(t))
        const fold = t => String(t).toLowerCase()
        let common = firstTags.map(fold)
        const firstKey = common.slice().sort().join("\u0000")
        let sameTags = true
        for (let i = 1; i < rows.length; ++i) {
            const r = rows[i]
            for (const k of keys) {
                const f = out[k]
                if (!f.mixed && valueOf(r, k) !== f.value)
                    f.mixed = true
            }
            const tags = Array.from(valueOf(r, "tags")).map(fold)
            if (common.length > 0)
                common = common.filter(t => tags.indexOf(t) >= 0)
            if (sameTags && tags.slice().sort().join("\u0000") !== firstKey)
                sameTags = false
        }
        out.tags = {common: firstTags.filter(t => common.indexOf(fold(t)) >= 0), mixed: !sameTags}
        return out
    }

    function _pass() {
        if (!shown || _mode !== "several" || !selection)
            return
        if (!visible) {
            _passOwed = true
            return
        }
        _passOwed = false
        _shared = computeShared(selection.rows || [], _confirmed)
        _passCount += 1
    }

    // ---- edits --------------------------------------------------------------------------------

    // What an edit now goes to: [{ref, name: {project, asset_id} | null}] in Selection.refs order.
    function _targets() {
        if (_mode === "several" && selection) {
            const refs = selection.refs || []
            const rows = selection.rows || []
            return refs.map((r, i) => {
                const row = rows[i]
                const name = row && row.project && row.asset_id ? {project: row.project, asset_id: row.asset_id}
                                                                : nameOf(r)
                return {ref: r, name: name}
            })
        }
        if (_mode === "asset")
            return [{ref: _assetRef, name: nameOf(_assetRef)}]
        return []
    }

    // A marks or tags edit (`field` "rating", "label" or "tags"; `args` the asset.mark arguments
    // beyond project and asset_id), to what the scope chip says. False when nothing was sent.
    function edit(field, args) {
        if (!canWrite)
            return false
        const targets = _targets()
        if (targets.length === 0)
            return false
        editError = ""
        _unsent = 0
        _maybe = 0
        _maybeWhy = BatchWords.reason("closed")
        _unsentRound += 1
        _unsentShown = false
        const job = {field: field, args: args, targets: targets, next: 0, out: 0, failed: 0, firstError: "",
                     gen: _gen, confirmed: {}, workspace: _workspaceId(), session: _session, dropped: false}
        if (_running[field]) {
            const queue = _waiting[field] || []
            queue.push(job)
            _waiting[field] = queue
        } else {
            _start(job)
        }
        return true
    }

    function _start(job) {
        _running[job.field] = job
        if (job.targets.length > editsAtOnce) {
            _longJobs.push(job)
            if (job.gen === _gen)
                _progress = _progressText(job)
        }
        _pump(job)
    }

    function _progressText(job) {
        return "Changing " + job.targets.length + " assets…"
    }

    // The id of the workspace open now, or "".
    function _workspaceId() {
        return core && core.workspace ? String(core.workspace.id || "") : ""
    }

    // True while `job` may send: the connection is ready, on the job's workspace and session.
    function _canSend(job) {
        return connected && job.session === _session && job.workspace === _workspaceId()
    }

    // The line about what wasn't sent and what may not have been applied, or "" when there is none.
    function _unsentText() {
        return BatchWords.join([BatchWords.notDone(_unsent, _changes, "applied", _unsentWhy),
                                BatchWords.mayNot(_maybe, _changes, "applied", _maybeWhy)])
    }

    // Stops every batch that `stale(job)` names: a running one sends no more (it ends when its calls
    // out settle; those calls may not have been applied), a waiting one is dropped; the line says
    // how many changes weren't sent and how many may not have been applied, `why`.
    function _drop(stale, why) {
        let n = 0
        let m = 0
        let where = ""
        for (const field in _waiting) {
            const queue = _waiting[field] || []
            const keep = []
            for (const job of queue) {
                if (stale(job)) {
                    n += job.targets.length
                    where = job.workspace
                } else
                    keep.push(job)
            }
            _waiting[field] = keep
        }
        const ended = []
        for (const field in _running) {
            const job = _running[field]
            if (!job || !stale(job))
                continue
            if (!job.dropped) {
                job.dropped = true
                job.round = _unsentRound
                m += job.out
                where = job.workspace
            }
            n += job.targets.length - job.next
            job.next = job.targets.length
            if (job.out === 0)
                ended.push(job)
        }
        if (n > 0 || m > 0) {
            _unsent += n
            _maybe += m
            _unsentWhy = why
            _unsentWorkspace = where
            _unsentShown = true
            _unsentLost = true
            editError = _unsentText()
        }
        for (const job of ended)
            _finish(job)
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onConnectionChanged() {
            if (root.core.connection !== "ready") {
                root._session += 1
                root._drop(job => job.session !== root._session, BatchWords.reason("not_connected"))
            } else {
                // Ready again (in another workspace, its change has relabelled the line first).
                root._unsentLost = false
            }
        }
        function onWorkspaceChanged() {
            const id = root._workspaceId()
            root._actOnNoteAsk()
            const changed = BatchWords.reason("workspace_changed")
            root._drop(job => job.workspace !== id, changed)
            // Dropped as a lost connection on the way to another workspace: it changed.
            if (root._unsentLost && root._unsentShown && id !== root._unsentWorkspace && root._unsentWhy !== changed) {
                root._unsentWhy = changed
                root.editError = root._unsentText()
            }
        }
    }

    function _pump(job) {
        if (!_canSend(job) && job.next < job.targets.length) {
            // Not on the connection or workspace it was made for: nothing more goes.
            _drop(j => j === job, BatchWords.reason(_workspaceId() !== job.workspace ? "workspace_changed" : "not_connected"))
            return
        }
        while (job.out < editsAtOnce && job.next < job.targets.length) {
            const t = job.targets[job.next++]
            job.out += 1
            if (!t.name) {
                _settle(job, t.ref, null, {message: "This isn't an asset's ref."})
                continue
            }
            const args = Object.assign({project: t.name.project, asset_id: t.name.asset_id}, job.args)
            CoreCall.call(core, "asset.mark", args, {
                owner: root,
                ok: result => root._settle(job, t.ref, result ? result.structured : null, null),
                error: error => root._settle(job, t.ref, null, error || {})
            })
        }
    }

    function _settle(job, ref, structured, error) {
        // A connection failure stops the batch and the batches waiting in its session, whatever
        // `core.connection` reads yet. Dropped while this call is still counted out, so it is among
        // those that may not have been applied.
        const o = BatchWords.outcome(error, shownText)
        if (!job.dropped && error && error.code === "core.unreachable") {
            _drop(j => j === job || (j !== _running[j.field] && j.session === job.session),
                  o.kind === "unsent" ? o.why : BatchWords.reason("not_connected"))
        }
        job.out -= 1
        // A call out when its batch was dropped: answered with anything but a connection failure,
        // applied (or refused), so not among those that may not have been; answered that nothing
        // was sent, among those not applied; otherwise it may not have been, for the answer's reason.
        if (job.dropped && job.round === _unsentRound) {
            if (o.kind === "unknown") {
                _maybeWhy = o.why
            } else {
                _maybe -= 1
                if (o.kind === "unsent")
                    _unsent += 1
            }
        }
        if (error) {
            job.failed += 1
            if (job.firstError === "")
                job.firstError = String(error.message || error.code || "no reason given")
        } else if (structured && typeof structured === "object") {
            // Only the job's own field: the core runs each call on its own, so the answer's other
            // fields may be older than another batch's. Gathered in the job; merged once when the
            // batch ends (one pass per batch).
            const f = job.field
            job.confirmed[ref] = f === "rating" ? (typeof structured.rating === "number" ? structured.rating : 0)
                               : f === "label" ? (typeof structured.label === "string" ? structured.label : "")
                               : Array.isArray(structured.tags) ? structured.tags : []
        }
        // It ends when nothing is out and nothing is left to send (targets dropped included).
        if (job.out === 0 && job.next >= job.targets.length)
            _finish(job)
        else
            _pump(job)
    }

    function _finish(job) {
        // The confirmed field, for the refs still selected (or the asset still shown), at once, into
        // each ref's record; the record's other fields stay. Under the generation the edit was made
        // in, the selection is the one the batch was made for: no lookup. Otherwise one of the refs
        // selected now (a plain object: a Set of thousands is slow to build and to ask). Nothing of
        // a batch made in another workspace.
        const got = job.workspace === _workspaceId() ? Object.keys(job.confirmed) : []
        if (got.length > 0) {
            let now = null
            if (job.gen !== _gen) {
                now = Object.create(null)
                const refs = _mode === "several" && selection ? selection.refs || [] : _mode === "asset" ? [_assetRef] : []
                for (let i = 0; i < refs.length; ++i)
                    now[refs[i]] = true
            }
            const kept = Object.assign({}, _confirmed)
            const field = job.field
            let merged = 0
            for (const r of got) {
                if (now === null || now[r] === true) {
                    const record = Object.assign({}, kept[r])
                    record[field] = job.confirmed[r]
                    kept[r] = record
                    ++merged
                }
            }
            if (merged > 0) {
                _confirmed = kept
                if (_mode === "several")
                    Qt.callLater(root._pass)
            }
        }
        // The progress line names the long batch of this selection started last, until none is out;
        // a batch of an earlier selection doesn't count.
        const at = _longJobs.indexOf(job)
        if (at >= 0) {
            _longJobs.splice(at, 1)
            const live = _longJobs.filter(j => j.gen === _gen)
            _progress = live.length > 0 ? _progressText(live[live.length - 1]) : ""
        }
        // A dropped batch's last call settled: the line is brought up to date (unless an edit came
        // since, with its own line).
        if (job.dropped && job.round === _unsentRound && _unsentShown) {
            editError = _unsentText()
            _unsentShown = editError !== ""
        }
        // A failure line belongs to the selection the edit was made for; a dropped batch's line is
        // the one that says what wasn't sent.
        if (job.failed > 0 && job.gen === _gen && !job.dropped) {
            editError = BatchWords.notDone(job.failed, _changes, "applied", shownText(job.firstError, 300).replace(/\.$/, ""))
        }
        delete _running[job.field]
        const queue = _waiting[job.field] || []
        if (queue.length > 0)
            _start(queue.shift())
    }

    // The panel paints its own background, as every panel does: the dock under it is white.
    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    // ---- the one asset ------------------------------------------------------------------------

    AssetDetail {
        id: detail
        core: root.core
        assetRef: root._assetRef
        active: root.shown && root.visible && root._mode === "asset"
    }

    Connections {
        target: detail
        // A read from before the panel was last hidden doesn't count as landed.
        function onActiveChanged() {
            if (detail.active)
                root._landed = ""
        }
        function onUpdated() {
            const s = detail.summary
            if (s && typeof s.asset_id === "string" && s.asset_id !== "") {
                const display = s.display && typeof s.display === "object" ? s.display : null
                root._header = {name: root.shownText(s.asset_id, 200), ref: root.shownText(s.ref || root._assetRef, 300),
                                type: root.idWords(s.type || "", 60), status: StatusWords.word(s.status || "", root.shownText),
                                path: display && typeof display.path === "string" ? display.path : "",
                                mediaKind: display && display.media_kind ? String(display.media_kind) : "other"}
            }
            if (detail.loaded && !detail.gone && detail.error === undefined)
                root._landed = root.keyOf(root._assetRef)
        }
    }

    // ---- views --------------------------------------------------------------------------------

    // The panel's background, as the other panels': without it the dock's own white shows.
    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    // The open note (Task 20): how the last open request came out (OpenNote's shape, built by
    // ShellWindow.openTarget), or null. It sits at the top in every mode, above what is shown, and
    // takes no keyboard focus; the shell, not the note, acts on the request's `focus`.
    property var opened: null
    function showOpened(note, focus) {
        opened = note && typeof note === "object" ? note : null
    }
    readonly property real _openNoteSpace: openNote.visible ? openNote.y + openNote.height : 0
    OpenNote {
        id: openNote
        x: Theme.spacing
        y: Theme.spacing / 2
        width: Math.max(0, root.width - 2 * Theme.spacing)
        panel: root
        onFocusLeft: root._focusView()
    }

    Loader {
        id: assetLoader
        anchors.fill: parent
        anchors.topMargin: root._openNoteSpace
        active: root.shown && root._assetMade
        visible: root._mode === "asset"
        sourceComponent: assetComponent
    }

    Loader {
        id: severalLoader
        anchors.fill: parent
        anchors.topMargin: root._openNoteSpace
        active: root.shown && root._severalMade
        visible: root._mode === "several"
        sourceComponent: severalComponent
    }

    Loader {
        id: inboxLoader
        anchors.fill: parent
        anchors.topMargin: root._openNoteSpace
        active: root.shown && root._inboxMade
        visible: root._mode === "inbox"
        sourceComponent: inboxComponent
    }

    // With nothing selected, the line that says what wasn't sent (the selection may have been
    // cleared by the change that dropped it).
    Text {
        objectName: "editError"
        visible: root._mode === "none" && text !== ""
        anchors.top: nothingSelected.bottom
        anchors.topMargin: Theme.spacing / 2
        x: Theme.spacing
        width: Math.max(0, root.width - 2 * Theme.spacing)
        text: root.editError
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        maximumLineCount: 3
        elide: Text.ElideRight
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Text {
        id: nothingSelected
        objectName: "nothingSelected"
        visible: root._mode === "none"
        x: Theme.spacing
        y: Theme.spacing + root._openNoteSpace
        width: Math.max(0, root.width - 2 * Theme.spacing)
        text: "Nothing is selected."
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Component {
        id: severalComponent
        SeveralSelected {
            panel: root
        }
    }

    Component {
        id: inboxComponent
        InboxItemView {
            panel: root
        }
    }

    Component {
        id: assetComponent

        FocusScope {
            id: view

            readonly property alias tabBar: tabBar
            readonly property alias actionsArea: actions
            readonly property alias inspectorActions: inspectorActions

            function page(key) {
                for (let i = 0; i < pages.count; ++i) {
                    const loader = pages.itemAt(i)
                    if (loader && loader.key === key)
                        return loader.item
                }
                return null
            }

            function focusTabs() {
                const tab = tabBar.itemAt(tabBar.currentIndex)
                if (tab)
                    tab.forceActiveFocus(Qt.TabFocusReason)
            }

            // Page Up, Page Down, Home and End that the focused item doesn't use scroll the tab
            // shown: from a tab's own controls, and from the tab row (which keeps Home and End for
            // itself), so a tab with no control in it can be read too.
            Keys.onPressed: event => Scroll.key(view.page(root._tabKey), event)

            InspectorHeader {
                id: header
                x: Theme.spacing
                y: Theme.spacing / 2
                width: view.width - 2 * Theme.spacing
                path: root._header.path
                mediaKind: root._header.mediaKind
                name: root._header.name
                idText: root._header.ref
                typeText: root._header.type
                statusText: root._header.status
            }

            Column {
                id: lines
                x: Theme.spacing
                anchors.top: header.bottom
                width: view.width - 2 * Theme.spacing
                spacing: Theme.spacing / 2

                ScopeChip {
                    text: root.chipText
                }

                Text {
                    objectName: "inspectorState"
                    visible: text !== ""
                    width: parent.width
                    text: root.stateText
                    textFormat: Text.PlainText
                    color: root.detail.gone || root.detail.error !== undefined ? Theme.warning : Theme.textMuted
                    font.pixelSize: Theme.fontSize
                    elide: Text.ElideRight
                    maximumLineCount: 3
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                LButton {
                    objectName: "inspectorTryAgain"
                    visible: !root.detail.gone && root.detail.error !== undefined
                    requiresCore: true
                    text: "Try again"
                    onClicked: root.detail.reload()
                }
            }

            LTabs {
                id: tabBar
                objectName: "inspectorTabs"
                anchors.top: lines.bottom
                anchors.topMargin: Theme.spacing / 2
                x: Theme.spacing
                width: view.width - 2 * Theme.spacing
                label: "Inspector tabs"
                titles: root.tabs.map(t => t.title)
                currentIndex: Math.max(0, root.tabIndex(root._tabKey))
                onCurrentIndexChanged: {
                    const t = root.tabs[currentIndex]
                    if (t)
                        root._tabKey = t.key
                }
            }

            Item {
                id: pageArea
                anchors.top: tabBar.bottom
                anchors.topMargin: Theme.spacing / 2
                anchors.bottom: actions.top
                x: Theme.spacing
                width: view.width - 2 * Theme.spacing

                Repeater {
                    id: pages
                    model: root.tabs

                    Loader {
                        required property var modelData
                        required property int index
                        readonly property string key: modelData.key
                        objectName: "tabPage_" + modelData.key
                        anchors.fill: parent
                        visible: index === tabBar.currentIndex
                        // Made when first shown, then kept.
                        function make() {
                            if (visible && !item)
                                setSource(Qt.resolvedUrl(modelData.source), {panel: root})
                        }
                        onVisibleChanged: make()
                        Component.onCompleted: make()
                    }
                }
            }

            // The actions below the tabs.
            Item {
                id: actions
                objectName: "inspectorActions"
                anchors.bottom: parent.bottom
                x: Theme.spacing
                width: view.width - 2 * Theme.spacing
                height: childrenRect.height

                InspectorActions {
                    id: inspectorActions
                    panel: root
                    width: parent.width
                }
            }
        }
    }
}
