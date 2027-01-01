// The Asset browser (APP-147, APP-157, APP-138; Appendix J "Asset browser"): at the left one
// scrollable strip, the sources (SourceList: projects, "All", collections, saved searches
// and the Inbox) above the facets (FacetPanel); at the right the toolbar (search, sort, the
// thumbnail size, the view keys), the chips of the active filters (FilterChips) and the grid of
// the chosen source's assets.
//
// The source (P4c-R15, Appendix J): `project:<slug>`, `collection:<id>` (a collection or a saved
// search), `all` or `inbox`, chosen in the source list. When the panel is made it is browser.json's
// `last_source`, else the session's project (the top bar's switcher, else `core.project`), else
// none; a caller's choice (`setFilter`, `showAsset`, `chooseSource`) before the first show replaces
// it, and at first show the source is only checked against the lists, once they are read. While it
// shows the session's project it follows the switcher. A source the lists don't hold (checked when
// it is chosen and whenever they change: a collection deleted, here or elsewhere; a project gone)
// falls back to the session's project, else none, and the line over the grid says so
// (`sourceNotice`) until another source is chosen.
//
// Per source (browser.json, `ShellState.browserState`/`setBrowserState` in `stateDir`): the
// filters (the search's `text` among them), the sort and the tile size are kept per source key and
// restored when the source is chosen again; a source never seen starts with no filters (the Inbox:
// `{state: "new"}`; a saved search whose rule says `deprecated: "show"` or `"only"`: that, seen
// when the collections are read, and put on once they are unless a `deprecated` was chosen
// meanwhile, whatever other filter was), the first sort and 160 px, and keeps no entry while it
// has those. (The first source after none keeps the panel's values, its defaults when the panel is
// made, those the new source takes.) A filter, restored or set by setFilter, is kept only in the
// shape assets.query takes it (`QueryArgs`, `_filterValue`): `status` and `type` a text or a list
// of texts; `tags`, `label` and `flag` a list of texts (one text becomes a list of one);
// `rating_min` a whole number 0 to 5; `deprecated` show, hide or only; `notes` open, any or none;
// `text` a text; `state` none. The Inbox takes only its own filter, `state` (a text): no other
// key, so no facet filter, search or chip reaches it. The file is read when the panel is made
// (a local file, not a core read), and written at most once per `stateWriteMs` after a change, at
// once by `flushBrowserState()`, when the panel hides and when it goes, and never when what it
// would write is what was last read or written. A source's entry is dropped only when this panel
// sees the source deleted (its own Delete, or the `workspace` event of a collection the lists then
// no longer hold): the file is shared by every workspace, so a source the lists don't hold keeps
// its entry. Over `_sourcesKeptMax` (500) entries, those a list read lacks go first, in key order,
// then the others (those of a list unread or failed among them), never the source shown. `loupe` and every key the browser doesn't know, in an entry too, are kept (ShellState).
// Nothing is written before first show, nor with no `stateDir`.
//
// Reads start when the panel is first shown (P4c-R18: `shown` latches then), never before: until
// then its AssetListModel has no core, so nothing is asked and no topic is followed; its AssetDetail
// is active only while a stack is open or quick look shows, and the panel is visible, so a panel
// not in use holds no `asset:` subscription. Hidden, it lets quick look go and closes the stack; with
// its picture in the picture window the stack stays, and is read on, until that closes.
// The list follows the core's events itself (P4c-R15).
//
// States, in words: loading ("Reading the assets…"), empty ("Nothing here yet.", or with filters
// "Nothing here matches the filters."; each saying it may be out of date while the core isn't
// connected), a read that failed with nothing to show (the core's message, and "Try again"), and
// stale rows (a line over the grid). With no workspace or no project it says so. Changes the list
// ignored, to assets it doesn't list, are counted: "n changes: refresh" over the grid reloads the
// source (Appendix J "Following events").
//
// Keys: the panel's root is a ScopeKeys (P4c-R16, scope "browser_review"), so the browser and Review
// scope's keys reach it only through the focus chain, never while the search field has the focus.
// `view.quick_look` (Space held: QuickLook shows the active item, follows the selection while
// held, and closes on `released`), `view.window` (W: BrowserPicture), and the culling keys
// (below, "the culling keys and the context menu"). The grid's own keys are AssetGrid's. A double click
// on an asset opens it in Review's Large view, as E does, and one on a take of an open stack opens that
// take there; one on an Inbox item, which Review can't show, opens it in the picture window.
//
// Selection: the panel writes the shell's Selection (`refs` in the list's order, `rows`, `active`,
// `source`, then `selectionChanged()`) whenever the grid's selection changes, and when the source
// changes. `rows` are the grid's kept maps (AssetGrid.selectedRows), read again only for rows the
// model says changed. Open requests reach it
// through the shell's `openPanelOn` (`content[method](arg, focus)`):
//   showAsset(ref, focus)     one of three ways. Before the list has loaded it waits for it
//                             (with no source yet, or before the panel has been shown, the
//                             Inspector shows it the unlisted way meanwhile); the
//                             keyboard is taken at the call, never when the list comes in. A
//                             waiting call ends as a search does (below), except that a source
//                             appearing where there was none is what it waits for.
//                             - Listed: selects the asset, makes it current and scrolls it into
//                               view.
//                             - Not listed, and nothing more to list (or the source is a project
//                               and the ref names another): sets Selection.active (the Inspector
//                               shows it) and leaves the grid as it is: the unlisted way.
//                             - Not listed yet, the source having more: the unlisted way at once,
//                               then a search pages forward (the model's fetchMore, one page at a
//                               time) and, when a page brings the asset, selects it as listed.
//                               It ends unfound, the unlisted way staying, when the source has no
//                               more, a page fails, `showAssetPagesMax` pages have come in, or
//                               nothing could be asked and no page came in for
//                               `showAssetIdleTicksMax` ticks (a list that stopped paging: Task
//                               12's empty pages give no signal). It ends without selecting on a
//                               newer showAsset, the panel hiding, a change of source, filters or
//                               sort, quick look starting, and the user acting on the grid (its
//                               `userActed`). It keeps the ref, never a row, so what the model
//                               does doesn't end it: a reload (a reset), a removal, the grid's
//                               own restore of its place or pruning of the selection. While the
//                               list isn't loaded it waits. Pages the view asks meanwhile count
//                               as its pages; a scroll doesn't end it.
//                             Whether the source may list a ref is the source's own rule: a
//                             project source its project's refs only, `all` and a collection any,
//                             the Inbox none.
//   setFilter({field, value, source?}, focus)
//                             `field` is an assets.query argument: `project` chooses that
//                             project's source; `status`, `type`, `tags`, `rating_min`, `label`,
//                             `flag`, `notes` and `deprecated` replace that filter on the source.
//                             A value not in its field's shape (above) changes nothing, and a
//                             warning names the field.
//                             With `source` (a source key; Home's buckets name their project's),
//                             that source is chosen first (its kept state restored) and the
//                             filter put on top; without, the source shown stays.
//   keepInboxItem({import_id}, focus)
//                             Keep for that Inbox item (the Inspector's Keep, Task 18): found
//                             among the loaded rows of the Inbox source, it acts as P does
//                             (below, "the Inbox"); not there (another source, or the item gone),
//                             nothing opens and the message line says so. An argument that isn't
//                             {import_id: <a non-empty string>} changes nothing.
// With `focus` the grid takes the keyboard.
//
// The Inbox (CORE-179; Appendix J "Asset browser" and "Shared dialogs"): on the `inbox` source, and
// made only then (a Loader), a bar above the grid: the watch line (InboxWatchLine), the choice New /
// Kept / Dismissed (the Inbox's `state` filter, through `setInboxState`, kept per source as other
// filters are), "Keep…" and "Dismiss", which do what P and X do. X (and Shift+X) dismisses the
// selected items whose row is new, in calls of at most 500 ids, one at a time (the next when the
// previous is answered): none new, nothing is sent and the line says only new items can be
// dismissed; a failure stops the rest and the line counts what wasn't dismissed with the core's
// words; success says nothing (the items leave the list through the model's reload on the events);
// while one is out another X sends nothing and says so; a workspace change or a lost connection
// drops what wasn't sent and says how many. No confirmation: nothing is deleted, and a dismissed
// item can still be kept. P (and Shift+P) keeps the grid's current item, however many are
// selected: a refused item opens nothing and the line says why it wasn't copied
// (`refusedWords(code)`) and that it can only be dismissed; a kept one says what it was kept as;
// any other opens "Save to project" (SaveToProjectDialog, made the first time), with the projects
// read again, the types the index knows (the `type` facet of one `assets.query {facets: true,
// limit: 1}` over every project, with the entry's media kind's type when the index doesn't know it
// yet), and the entry's name made an asset id (`suggestedAssetId`). Its Keep sends `inbox.keep
// {import_id, project, asset_id, type}`; a `kept_as` answer closes it with "Already kept as …",
// any other with "Kept as <ref>." and the first warning; a refusal keeps it open with the core's
// words. A keep is a long call (PDF-R22): after `slowWaitMs` with no answer the dialog says "This
// is taking longer than usual." with "Hide" (PDF-R23), which closes it; the keep goes on and the
// line says how it went, the item named. It closes, and what it waits for is dropped, when the
// workspace changes, the connection isn't ready or the source changes. A right click on the Inbox
// changes nothing (no menu, no selection). Every other key stays inert there.
//
// The toolbar's "Open from LILITH…" opens the shared dialog (OpenFromLilithDialog, made the first
// time); what it gives goes to the shell's openTarget, with the focus.
//
// What the shell passes (DockedPanel, ShellWindow.createDock) is declared with a literal default or
// none, never a binding, and only `core` and `title` are required (setSource's initial properties).
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.UiKit
import "../../core/BatchWords.js" as BatchWords
import "../../core/CoreCall.js" as CoreCall
import "../../core/Refs.js" as Refs

ScopeKeys {
    id: root

    required property var core
    required property string title
    // The shared panels' state folder (Panels.js wantsStateDir, sharedState), where browser.json
    // is kept for every app.
    property string stateDir
    // True from the first time the panel is on the screen, then for good (P4c-R18).
    property bool shown
    // The shell's one Selection, set after Component.onCompleted (null in a panel test without one).
    property Selection selection: null
    // The shell (its project switcher), or null.
    property var shell: null

    // The thumbnail size of the source (browser.json's tile_px): a tier.
    property int tilePx: 160
    // The source's filters (assets.query arguments; `text` is the search field's) and sort.
    property var filters: ({})
    property int sortIndex: 0
    // "quality" or "speed": the Loupe and quick look setting (P4c-R27), read from browser.json at
    // first show and each time quick look opens (the Settings entry writes it).
    property string loupe: "quality"
    // The wait before browser.json is written after a change (ms). A test may lower it.
    property int stateWriteMs: 1000
    // How long a keep waits before its dialog says so (CoreCall.SLOW_WAIT_MS). A test may lower it.
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS

    readonly property alias toolbar: toolbar
    readonly property alias grid: grid
    readonly property alias quickLook: quickLook
    readonly property alias pictureWindow: pictureWindow
    readonly property Item takeStack: grid.takeStack
    readonly property alias assets: assets
    readonly property alias detail: detail
    readonly property alias stateLine: stateLine
    readonly property alias staleLine: staleLine
    readonly property alias changesLine: changesLine
    readonly property alias sources: sourceList
    readonly property alias facets: facetPanel
    readonly property alias chips: chips
    readonly property alias leftColumn: leftColumn
    readonly property alias sourceNoticeLine: sourceNoticeLine
    readonly property alias copyOut: copyOut
    // The Inbox bar and its watch line, null off the Inbox; "Save to project", null until first used.
    readonly property Item inboxBar: inboxBarLoader.item
    readonly property Item watchLine: inboxBar ? inboxBar.watchLine : null
    readonly property var keepDialog: _keepDialog
    // "Open from LILITH" (the toolbar's button), once made (null before).
    readonly property var openDialog: _openDialog
    // A dismiss is out (its calls go one at a time).
    readonly property bool dismissing: _dismissOut

    readonly property bool connected: !!core && core.connection === "ready"
    readonly property bool hasWorkspace: !!core && !!core.workspace
    readonly property string currentProject: {
        const sw = shell && shell.topBar ? shell.topBar.projectSwitcher : null
        if (sw && sw.current !== "")
            return sw.current
        return core && core.project ? String(core.project) : ""
    }
    // The browser source (Selection.source and AssetListModel.source): the chosen one.
    readonly property string source: _source
    // Why the source shown isn't the one chosen last (it stopped existing), or "".
    property string sourceNotice
    property string _source
    // The session's project the source last followed.
    property string _sessionSeen
    // Each source's kept state, by key: {filters, sort, tile_px} (browser.json's `sources`).
    property var _states: ({})
    // browser.json's `last_source`: the last source shown, kept while none is.
    property string _keptLast
    // The sources this panel saw deleted: they keep no entry.
    property var _deleted: ({})
    // What browser.json held when last read or written ({sources, last_source}, as `_canon` gives
    // it): a write of the same is skipped.
    property string _written
    // The most entries browser.json keeps.
    readonly property int _sourcesKeptMax: 500
    // The panel has been shown: browser.json may be written.
    property bool _started: false
    // browser.json has been read.
    property bool _stateRead: false
    // Component.onCompleted has run (`shown` may be set while the panel is made, before it).
    property bool _made: false
    // A caller chose the source or a filter (setFilter, showAsset, chooseSource): browser.json's
    // `last_source` is no longer wanted.
    property bool _callerChose: false
    // The ref quick look shows, or "".
    property string quickLookRef
    // A showAsset waiting for the list to load.
    property string _pendingShow
    // The asset shown the unlisted way: Selection.active names it until the user acts on the
    // grid, the source changes or another showAsset comes (the grid's pruning doesn't replace it).
    property string _unlistedRef
    // The source before the last change ("" when there was none).
    property string _lastSource
    // The workspace the selection was made in: another one clears it (a reconnect to the same keeps it).
    property string _selectionWorkspace
    // SHOW_ASSET_PAGES_MAX: the most pages one showAsset search lets come in before it ends
    // unfound (50 pages of 200 rows). A test may lower it.
    property int showAssetPagesMax: 50
    // The ticks of seekTimer (50 ms each) a search waits with nothing to ask and no page coming
    // in before it ends unfound: 600, about 30 s, so a slow page still lands. A test may lower it.
    property int showAssetIdleTicksMax: 600
    // The showAsset search under way: its ref ("" when none), the pages come in since it started,
    // and the ticks since one came in while none could be asked.
    property string _seekRef
    property int _seekPages: 0
    property int _seekIdle: 0

    scope: "browser_review"
    Component.onCompleted: {
        _sessionSeen = currentProject
        _source = currentProject !== "" ? "project:" + currentProject : ""
        _lastSource = source
        _selectionWorkspace = sourceList.workspaceId()
        _readState()
        _made = true
        if (shown)
            _firstShow()
    }
    Component.onDestruction: {
        if (writeWait.running)
            flushBrowserState()
    }
    onShownChanged: {
        if (shown && !_started && _made)
            _firstShow()
    }
    onCurrentProjectChanged: _followSession()
    bindings: JSON.parse(ShellState.shortcuts())

    Accessible.role: Accessible.Pane
    Accessible.name: title

    onAction: name => {
        if (name === "view.quick_look") {
            _endSeek()
            showQuickLook()
        } else if (name === "view.window") {
            _endSeek()
            pictureWindow.open()
        } else {
            _cullKey(name)
        }
    }
    onReleased: name => {
        if (name === "view.quick_look")
            quickLookRef = ""
    }
    onVisibleChanged: {
        if (!visible) {
            _endSeek()
            quickLookRef = ""
            if (!pictureWindow.window)
                grid.closeStack()
            if (_menu)
                _menu.close()
            if (writeWait.running)
                flushBrowserState()
        }
    }

    // ---- open requests ------------------------------------------------------------------------

    function showAsset(ref, focus) {
        const asked = String(ref || "")
        _callerChose = true
        _endSeek()
        _unlistedRef = ""
        // The keyboard at the call only (a waiting call is replayed without it).
        if (focus)
            grid.forceActiveFocus()
        if (source === "" || !assets.loaded || assets.source !== source) {
            _pendingShow = asked
            // With no source yet, or before the panel has ever been shown (its reads wait for
            // that), the Inspector shows it the unlisted way at once; the grid still selects it
            // when the list loads. A shown panel's list is on its way: the call waits for it.
            if (source === "" || !shown)
                _showActive(asked)
            return
        }
        const row = assets.rowOf(asked)
        if (row >= 0) {
            grid.selectRow(row, "only")
            return
        }
        _pendingShow = asked
        showUnlisted()
        // More to list (a page may be out, the view's): a search pages forward for it.
        const more = assets.canFetchMore(assets.index(-1, -1)) || assets.rowCount() < assets.total
        if (more && asked !== "" && _sourceMayList(asked)) {
            _seekRef = asked
            _seekPages = 0
            _seekIdle = 0
            _seekStep()
        }
    }

    // Whether the source may list `ref`, by the source's own rule: a project source only its
    // project's refs (`lil://<workspace>/<project>/<asset_id>…`: that project, and the workspace
    // of its first row), `all` and a collection any, the Inbox none (its rows are imports, not
    // refs).
    function _sourceMayList(ref) {
        if (source.startsWith("project:")) {
            const m = /^(lil:\/\/[^\/]+\/)([^\/]+)\//.exec(ref)
            return !!m && "project:" + m[2] === source && grid.refAt(0).startsWith(m[0])
        }
        return source === "all" || source.startsWith("collection:")
    }

    // One step of the search: found, select it; otherwise ask the next page when none is out, wait
    // (a page out, a reload), or end it unfound.
    function _seekStep() {
        if (_seekRef === "")
            return
        const row = assets.rowOf(_seekRef)
        if (row >= 0) {
            _endSeek()
            _unlistedRef = ""
            grid.selectRow(row, "only")
            return
        }
        const top = assets.index(-1, -1)
        if (assets.error || _seekPages >= showAssetPagesMax) {
            _endSeek()
        } else if (!assets.loaded) {
            // Listed anew (no rows, perhaps a total of 0): wait for the first page.
            if (++_seekIdle > showAssetIdleTicksMax)
                _endSeek()
        } else if (assets.canFetchMore(top)) {
            _seekIdle = 0
            assets.fetchMore(top)
        } else if (assets.rowCount() >= assets.total || ++_seekIdle > showAssetIdleTicksMax) {
            _endSeek()
        }
    }

    // Ends a search, and a showAsset waiting for the list.
    function _endSeek() {
        _pendingShow = ""
        _seekRef = ""
    }

    // A showAsset whose asset the source doesn't list: the Inspector shows it, the grid stays.
    function showUnlisted() {
        const ref = _pendingShow
        _pendingShow = ""
        _showActive(ref)
    }

    // Selection.active set to `ref`, shown the unlisted way.
    function _showActive(ref) {
        if (!selection || ref === "")
            return
        _unlistedRef = ref
        selection.active = ref
        selection.source = source
        selection.selectionChanged()
    }

    function setFilter(arg, focus) {
        const field = arg && arg.field !== undefined ? String(arg.field) : ""
        const value = arg ? arg.value : undefined
        // The source it is meant for: the one named, else the one shown.
        const named = arg && arg.source !== undefined && arg.source !== null && String(arg.source) !== ""
                      ? String(arg.source) : ""
        const isFilter = ["status", "type", "tags", "rating_min", "label", "flag", "notes", "deprecated"].indexOf(field) >= 0
                         && value !== undefined && value !== null
        // As plain JSON (a list through a `var` argument is a sequence), in its shape.
        const json = isFilter ? JSON.stringify(value) : undefined
        const v = json !== undefined ? _filterValue(field, JSON.parse(json), named || _source) : undefined
        if (isFilter && v === undefined) {
            console.warn("Asset browser: a value for the filter \"" + field + "\" isn't one it takes, so it is ignored.")
            return
        }
        _callerChose = true
        if (field === "project") {
            if (value !== undefined && value !== null && String(value) !== "")
                chooseSource("project:" + String(value))
        } else if (isFilter) {
            if (named !== "")
                chooseSource(named)
            const next = Object.assign({}, filters)
            next[field] = v
            setFilters(next)
        } else {
            console.log("Asset browser: a filter on \"" + Core.shownText(field, 40) + "\" is ignored.")
        }
        if (focus)
            grid.forceActiveFocus()
    }

    // `next` as plain JSON values: a list that came through a `var` signal argument is a sequence,
    // which isn't an Array to the code that reads the filters.
    // On the Inbox only its `state` is taken, and only one of its three values; without one the
    // state shown stays.
    function setFilters(next) {
        let f = JSON.parse(JSON.stringify(next || {}))
        if (_source === "inbox") {
            f = _cleanFilters(f, "inbox")
            if (f.state === undefined)
                f.state = _filterValue("state", filters.state, "inbox") || "new"
            if (_canon(f) === _canon(filters))
                return
        }
        grid.startFresh()
        filters = f
    }

    function removeFilter(field) {
        const next = Object.assign({}, filters)
        delete next[field]
        setFilters(next)
    }

    // ---- sources ------------------------------------------------------------------------------

    // Shows the source `key` (a source key, or "" for none): the source shown keeps its filters,
    // sort and size, and `key`'s are restored (a source never seen: its defaults; the first source
    // after none: the panel's values as they are).
    function chooseSource(key) {
        _callerChose = true
        _choose(key, true)
    }

    // `keepOld`: the source shown keeps its state (not when browser.json is read, before it is
    // restored). The source is then checked against the lists.
    function _choose(key, keepOld) {
        const next = String(key || "")
        sourceNotice = ""
        if (next === _source)
            return
        if (keepOld)
            _keepState()
        const fromNone = _source === ""
        _goneName = sourceList.nameOf(next)
        delete _deleted[next]
        _source = next
        if (next !== "")
            _keptLast = next
        _restoreState(next, fromNone)
        _scheduleWrite()
        _checkSource()
    }

    // The source's state as kept: {filters, sort, tile_px}.
    function _stateNow() {
        return {filters: Object.assign({}, filters), sort: toolbar.sorts[sortIndex].sort, tile_px: tilePx}
    }

    // A source never seen: its defaults (a saved search's own `deprecated` among them).
    function _defaultState(key) {
        const seed = _seedOf(key)
        return {filters: key === "inbox" ? {state: "new"} : seed !== "" ? {deprecated: seed} : {},
                sort: toolbar.sorts[0].sort, tile_px: 160}
    }

    // The collections list's entry of the source `key`, or undefined (not a collection, or the
    // list doesn't hold it, or isn't read yet).
    function _collectionOf(key) {
        return key.startsWith("collection:") ? sourceList.collections.find(c => "collection:" + c.id === key) : undefined
    }

    // A saved search's rule's `deprecated`, when it is "show" or "only" (the list's default being
    // "hide", the query must say it); else "".
    function _seedOf(key) {
        const c = _collectionOf(key)
        const d = c && c.rule && typeof c.rule === "object" ? c.rule.deprecated : undefined
        return d === "show" || d === "only" ? d : ""
    }

    // The source shown has no kept state and its collection wasn't listed when it was
    // restored: its rule's `deprecated` is put on when the list lands, beside any filter changed
    // meanwhile, unless a `deprecated` was chosen meanwhile.
    function _lateSeed() {
        if (_seedLate === "")
            return
        if (_seedLate !== _source) {
            _seedLate = ""
            return
        }
        if (!_collectionOf(_seedLate))
            return
        const seed = _seedOf(_seedLate)
        _seedLate = ""
        if (seed !== "" && filters.deprecated === undefined)
            setFilters(Object.assign({}, filters, {deprecated: seed}))
    }
    property string _seedLate

    // The source shown's state into its entry (the keys the browser doesn't know stay); none for a
    // source seen deleted, nor for one never seen that has its defaults.
    function _keepState() {
        if (_source === "" || _deleted[_source])
            return
        const now = _stateNow()
        const had = _states[_source]
        if (!had && _canon(now) === _canon(_defaultState(_source)))
            return
        _states[_source] = Object.assign({}, had || {}, now)
    }

    // The source `key` was deleted (seen by the source list): its entry goes.
    function _forgetSource(key) {
        _deleted[key] = true
        if (key in _states) {
            delete _states[key]
            _scheduleWrite()
        }
    }

    // The filter `key`'s value `v` on the source `source`, in the shape assets.query takes it
    // (`QueryArgs`, asset_read_tools.rs), or undefined: `status` and `type` a text or a list of
    // texts; `tags`, `label` and `flag` a list of texts (one text becomes a list of one);
    // `rating_min` a whole number 0 to 5; `deprecated` show, hide or only; `notes` open, any or
    // none; `text` a text; any other key none. The Inbox takes only `state`, a text.
    function _filterValue(key, v, source) {
        const texts = x => Array.isArray(x) && x.every(t => typeof t === "string")
        if (source === "inbox")
            return key === "state" && ["new", "kept", "dismissed"].indexOf(v) >= 0 ? v : undefined
        switch (key) {
        case "status":
        case "type":
            return typeof v === "string" ? v : texts(v) ? v.slice() : undefined
        case "tags":
        case "label":
        case "flag":
            return typeof v === "string" ? [v] : texts(v) ? v.slice() : undefined
        case "rating_min":
            return Number.isInteger(v) && v >= 0 && v <= 5 ? v : undefined
        case "deprecated":
            return ["show", "hide", "only"].indexOf(v) >= 0 ? v : undefined
        case "notes":
            return ["open", "any", "none"].indexOf(v) >= 0 ? v : undefined
        case "text":
            return typeof v === "string" ? v : undefined
        }
        return undefined
    }

    // The filters of `f` that `_filterValue` keeps on `source`; the others are left out.
    function _cleanFilters(f, source) {
        const out = {}
        for (const k in f) {
            const v = _filterValue(k, f[k], source)
            if (v !== undefined)
                out[k] = v
        }
        return out
    }

    // `v` as JSON text with each object's keys in order: two states compare by their text.
    function _canon(v) {
        if (Array.isArray(v))
            return "[" + v.map(_canon).join(",") + "]"
        if (v !== null && typeof v === "object")
            return "{" + Object.keys(v).sort().map(k => JSON.stringify(k) + ":" + _canon(v[k])).join(",") + "}"
        return JSON.stringify(v === undefined ? null : v)
    }

    // `key`'s kept state into the panel; a source never seen takes its defaults, unless it comes
    // after none (`keep`): then the panel's values stay, those `key` takes, over its defaults.
    function _restoreState(key, keep) {
        const kept = _states[key]
        _seedLate = !kept && key.startsWith("collection:") && !_collectionOf(key) ? key : ""
        if (!kept && keep) {
            const now = Object.assign(_defaultState(key).filters, _cleanFilters(filters, key))
            if (typeof now.text !== "string") {
                searchWait.stop()
                toolbar.searchField.text = ""
            }
            if (_canon(now) !== _canon(filters))
                filters = now
            return
        }
        const f = kept && kept.filters && typeof kept.filters === "object" && !Array.isArray(kept.filters)
                  ? _cleanFilters(kept.filters, key) : _defaultState(key).filters
        if (key === "inbox" && f.state === undefined)
            f.state = "new"
        const sort = kept ? kept.sort : null
        const at = sort && typeof sort === "object"
                   ? toolbar.sorts.findIndex(s => s.sort.field === sort.field && s.sort.dir === sort.dir) : 0
        const px = kept ? Number(kept.tile_px) : 160
        searchWait.stop()
        toolbar.searchField.text = typeof f.text === "string" ? f.text : ""
        grid.startFresh()
        sortIndex = Math.max(0, at)
        tilePx = Theme.tileSizes.indexOf(px) >= 0 ? px : 160
        filters = f
    }

    // While the source shown is the session's project's (or there is none), it follows the
    // switcher.
    function _followSession() {
        const old = _sessionSeen
        _sessionSeen = currentProject
        if (old === currentProject)
            return
        if (_source === "" || _source === "project:" + old)
            _choose(currentProject !== "" ? "project:" + currentProject : "", true)
    }

    // The first show: the source is checked against the lists (once they are read). browser.json
    // is read now only when there was no `stateDir` when the panel was made.
    function _firstShow() {
        _started = true
        _readState()
        _checkSource()
        _scheduleWrite()
    }

    // browser.json read: the loupe setting, each source's kept state and, unless a caller chose
    // already, the last source shown, with its state (else the source shown takes its own).
    function _readState() {
        if (_stateRead || stateDir === "")
            return
        _stateRead = true
        let kept = {}
        try {
            kept = JSON.parse(ShellState.browserState(stateDir)) || {}
        } catch (e) {
            kept = {}
        }
        if (kept.loupe === "quality" || kept.loupe === "speed")
            loupe = kept.loupe
        _states = kept.sources && typeof kept.sources === "object" ? kept.sources : {}
        const last = typeof kept.last_source === "string" ? kept.last_source : ""
        _written = _canon({sources: _states, last_source: last !== "" ? last : null})
        if (_callerChose) {
            if (_keptLast === "")
                _keptLast = last
            return
        }
        _keptLast = last !== "" ? last : _source
        if (last !== "" && last !== _source) {
            _choose(last, false)
        } else if (_source !== "" && _states[_source]) {
            _restoreState(_source, false)
        }
    }

    // A source shown that the lists no longer hold: back to the session's project, or none, and
    // said so.
    function _checkSource() {
        if (_source === "" || sourceList.exists(_source) !== false)
            return
        const gone = sourceList.nameOf(_source) || _goneName
        const back = currentProject !== "" && "project:" + currentProject !== _source
                     && sourceList.exists("project:" + currentProject) !== false ? "project:" + currentProject : ""
        _choose(back, true)
        sourceNotice = (gone !== "" ? "“" + gone + "” is" : "The source shown is") + " no longer there, so "
                       + (back !== "" ? "“" + (sourceList.nameOf(back) || Core.shownText(currentProject, 60)) + "” is shown."
                                      : "no source is shown.")
    }

    // The name of the source shown, as the lists last gave it (for the notice once it is gone).
    property string _goneName

    // ---- browser.json ---------------------------------------------------------------------------

    function _scheduleWrite() {
        if (_started && stateDir !== "")
            writeWait.restart()
    }

    // Writes browser.json now, unless it would hold what it held when last read or written: every
    // source's kept state (at most `_sourcesKeptMax`: those a list read lacks go first, in key
    // order, then the others but the one shown) and the last source shown.
    function flushBrowserState() {
        writeWait.stop()
        if (!_started || stateDir === "")
            return
        _keepState()
        const keys = Object.keys(_states)
        if (keys.length > _sourcesKeptMax) {
            // First the keys a list read lacks (`exists` false); then the rest, those of a list
            // unread or failed (`undefined`) among them. Never the source shown.
            const others = keys.filter(k => k !== _source)
            const lacked = k => sourceList.exists(k) === false
            const order = others.filter(k => lacked(k)).sort().concat(others.filter(k => !lacked(k)).sort())
            // Were more than the bound left after this, the file would be written over it this once.
            for (const k of order.slice(0, keys.length - _sourcesKeptMax))
                delete _states[k]
        }
        const last = _keptLast !== "" && sourceList.exists(_keptLast) !== false ? _keptLast : null
        const update = {sources: _states, last_source: last}
        const text = _canon(update)
        if (text === _written)
            return
        const why = ShellState.setBrowserState(stateDir, JSON.stringify(update))
        if (why !== "")
            console.log("Asset browser: its state wasn't kept: " + why)
        else
            _written = text
    }

    Timer {
        id: writeWait
        interval: root.stateWriteMs
        onTriggered: root.flushBrowserState()
    }

    // ---- quick look ---------------------------------------------------------------------------

    function _dropGoneQuickLook() {
        if (quickLookRef !== "" && assets.rowOf(quickLookRef) < 0)
            quickLookRef = ""
    }

    function showQuickLook() {
        const active = selection ? selection.active : ""
        const ref = active !== "" && assets.rowOf(active) >= 0 ? active
                  : grid.currentRef !== "" ? grid.currentRef : grid.selectedRefs()[0] || ""
        if (ref === "" || assets.rowOf(ref) < 0)
            return
        _readLoupe()
        quickLookRef = ref
    }

    // The Large view's setting, which Settings may have changed.
    function _readLoupe() {
        if (stateDir !== "")
            loupe = ShellState.loupeQuality(stateDir)
        return loupe
    }

    // ---- the culling keys and the context menu (APP-143) ---------------------------------------
    //
    // P, X and U (and Shift+P, Shift+X, which then move to the next take at once) mark the open
    // stack's current take: `asset.mark {project, asset_id, run_id, take, flag, review_view:
    // "grid"}`, `flag: null` for U. The stack shows only an open round's takes, so a sealed version
    // is never flagged (P4c-R8). With no take shown nothing is sent and the message line says
    // where a flag goes. 1 to 5 and 0 (`rating`, 0 clears) and 6 to 9 (`label`, set, not toggled)
    // mark every selected asset, asset-level, one call each. B adds the selection to the quick
    // collection, or takes it out when all of it is in (one `collection.save`; a moved asset is in
    // it under where it is now, and the save's answer is held at once, before the event's read).
    // E, C and N open Review on the current asset; G does nothing here. On the Inbox X and P (and
    // Shift+X, Shift+P) dismiss the selection and keep the current item instead (see "the Inbox"
    // below), and none of the others does anything.
    //
    // The per-asset calls (marks, and the menu's deprecate) go through one queue, in order, at
    // most `editsAtOnce` unanswered at a time; an edit made meanwhile waits behind them. One asset
    // has one call out at a time: a later call for it waits for the earlier one's answer, and
    // calls for other assets pass it. `asset.trash` asks a confirmation of every caller
    // (CORE-157), so it has a lane of its own: one call out at a time, the next sent when it is
    // answered (moved, denied, expired or failed); while one waits for its confirmation the queue
    // goes on. The shared dialog shows the confirmation: the shell opens the Confirmations panel
    // on it. What waits, in the queue and the lane, is dropped, not sent, when the workspace
    // changes or the core isn't ready, and the message line says how many, in BatchWords' words:
    // "4 edits weren't applied: the core isn't connected, so nothing was sent." A drop on a lost
    // connection that turns out to be a switch to another workspace says "the workspace changed"
    // instead, once the other workspace is shown.
    //
    // One key press (or menu choice) is one batch: when its last call is answered with failures,
    // one line says what happened to it, a sentence per outcome: the edits not sent and why
    // (dropped, or answered `core.unreachable` with a reason that says nothing was sent), those
    // that may not have been applied (answered `core.unreachable` otherwise: by its `data.reason`,
    // never its message), and those the core refused, with the first refusal's words ("N edits
    // weren't applied: …"). A batch with no failure says nothing. A batch of ratings or labels writes the Selection once (the Inspector
    // reads it), when the rows of the assets it changed are read again: an answered asset waits,
    // by its ref, until the list re-reads its row, a later batch's answer on it for the same key
    // comes, or the list is read afresh; one whose row already shows the answer doesn't wait.

    // Copy, Copy reference and drag-out (APP-068 to APP-070): the menu's Copy (one asset, its
    // approved version) and Copy reference (the selection's refs), and a mouse drag on a tile (that
    // tile's asset; one on a take says why it can't), all through CopyOut, whose words go on the
    // message line. No key copies (Ctrl+C is the text fields').

    // The most per-asset calls out unanswered at a time.
    readonly property int editsAtOnce: 8
    // The context menu (AssetMenu), made the first time it is used; null before.
    readonly property var assetMenu: _menu
    property var _menu: null
    // The calls waiting to go out: [{tool, args, ref, batch}]; how many are out unanswered; the
    // workspace they were queued in.
    property var _queue: []
    property int _out: 0
    property string _queueWorkspace
    // The trash's lane: its calls waiting, and the one out (null when none is).
    property var _trashQueue: []
    property var _trashOut: null
    // The calls out per ref (queue and lane).
    property var _busy: ({})
    // The answered assets waiting for their rows: {ref: [{batch, key}]}, and how many there are.
    property var _waits: ({})
    property int _waitCount: 0
    // How many rows the wait has read (for the tests: a change of thumbnails reads none).
    property int _waitRowReads: 0

    readonly property var _edits: ["edit", "edits"]
    readonly property var _entries: ["entry", "entries"]
    readonly property string _noTakeLine: "A flag goes on a take: press Return on a tile with a round waiting to see its takes."

    // The message line (the source list's). While `_sayAfter` is set, the line is said once the
    // event being handled is over (`sayLater`), after all its other handlers; a line said at once
    // replaces one still to come.
    property bool _sayAfter: false
    function _say(text) {
        if (_lostWorkspace !== null)
            _lostLine = text
        if (_sayAfter) {
            sayLater.text = text
            sayLater.restart()
            return
        }
        sayLater.stop()
        sourceList.message = text
    }

    // A drop on a lost connection (edits not sent, a dismiss's rest): the real Core switches
    // workspaces by dropping the connection first, so the count is said then, and the source list
    // clears its line when the other workspace comes. `_lostWorkspace` is the workspace of the
    // drop (null: none to keep), `_lostLine` the line said since; a workspace change to another
    // one says it again after the change's handlers. The next `ready` forgets it.
    property var _lostWorkspace: null
    property string _lostLine

    function _keepLost() {
        if (_lostWorkspace === null)
            _lostWorkspace = sourceList.workspaceId()
    }

    // A Timer of the panel's, so nothing fires into a destroyed panel.
    Timer {
        id: sayLater
        property string text
        interval: 0
        onTriggered: sourceList.message = text
    }

    // `ref`: the one asset or Inbox item the key acts on, for a picture shown outside the grid; without
    // it, 0 to 9, B and the Inbox's X act on the selection, and E, C and N on the current tile. P, X and U
    // act on the open stack's take, and the Inbox's P on the current item, either way.
    function _cullKey(name, ref) {
        if (source === "")
            return
        // The Inbox takes X and P (and their "and next" forms, as X and P), nothing else.
        if (source === "inbox") {
            switch (name) {
            case "flag.reject":
            case "flag.reject_next":
                return dismissSelected(ref)
            case "flag.pick":
            case "flag.pick_next":
                return keepCurrent()
            }
            return
        }
        const view = /^view\.(loupe|compare|survey)$/.exec(name)
        if (view)
            return _openReview(ref === undefined ? grid.currentRef : ref, view[1])
        switch (name) {
        case "flag.pick": return _flag("pick", false)
        case "flag.reject": return _flag("reject", false)
        case "flag.clear": return _flag(null, false)
        case "flag.pick_next": return _flag("pick", true)
        case "flag.reject_next": return _flag("reject", true)
        case "quick.toggle": return _quickToggle(ref)
        }
        const rate = /^rate\.([0-5])$/.exec(name)
        if (rate)
            return _mark({rating: Number(rate[1])}, ref)
        const label = /^label\.(red|yellow|green|blue)$/.exec(name)
        if (label)
            return _mark({label: label[1]}, ref)
    }

    // `ref`'s row map, read now; null when it isn't listed.
    function _rowOf(ref) {
        const row = assets.rowOf(ref)
        return row >= 0 ? assets.get(row) : null
    }

    // What a mark, B or the Inbox's X acts on: what is selected, or with `only` (the picture a window
    // shows) that alone, and nothing when it is "" or not listed any more.
    function _refsFor(only) {
        return only === undefined ? grid.selectedRefs() : assets.rowOf(only) >= 0 ? [only] : []
    }

    // `ref`'s {project, asset_id}, from its row; null when it isn't listed.
    function _target(ref) {
        const m = _rowOf(ref)
        return m && m.asset_id ? {project: String(m.project), asset_id: String(m.asset_id)} : null
    }

    function _flag(flag, next) {
        const s = takeStack
        const t = s.ready && s.currentTake > 0 && s.currentRunId !== "" ? _target(grid.expandedRef) : null
        if (!t) {
            _say(_noTakeLine)
            return
        }
        _send("asset.mark", [{ref: grid.expandedRef, args: Object.assign(t, {run_id: s.currentRunId, take: s.currentTake,
                                                                              flag: flag, review_view: "grid"})}], null)
        if (next)
            s.move(1)
    }

    // `mark` ({rating} or {label}) on the asset `only`, else on each selected one.
    function _mark(mark, only) {
        const items = []
        for (const ref of _refsFor(only)) {
            const m = only === undefined ? grid.rowMap(ref) : _rowOf(ref)
            if (m && m.asset_id)
                items.push({ref: ref, args: Object.assign({project: String(m.project), asset_id: String(m.asset_id)}, mark)})
        }
        _send("asset.mark", items, mark)
    }

    // `take`: {run, take}, or none.
    function _openReview(ref, view, take) {
        if (ref !== "" && shell && typeof shell.openPanelOn === "function")
            shell.openPanelOn("review", "showView", Object.assign({ref: ref, view: view}, take || {}), true)
    }

    // `<project>/<asset_id>` of each of `rows` (row maps), as collections hold them; a row of
    // another workspace is left out (`_writable`).
    function _names(rows) {
        return rows.filter(m => !!m && !!m.asset_id && _writable(String(m.ref)))
                   .map(m => String(m.project) + "/" + String(m.asset_id))
    }

    // Whether a write may name the asset `ref`: it is of the workspace shown (Refs.ofWorkspace). A
    // call names `{project, asset_id}` and goes to the workspace shown, so a row still listed from
    // the workspace a switch left would write a same-named asset there. Every write goes through
    // `_send` (marks, flags, deprecate, trash) or `_names` (collection saves), which both ask this.
    function _writable(ref) {
        return Refs.ofWorkspace(ref, sourceList.workspaceId())
    }

    // The stored names of the collection `c` by where each leads now: a `redirected` entry (a moved
    // asset) under its `to`, any other under its `ref`, whatever its state.
    function _stored(c) {
        const stored = {}
        for (const r of Array.isArray(c.refs) ? c.refs : []) {
            if (!r || typeof r.ref !== "string")
                continue
            const live = r.state === "redirected" && typeof r.to === "string" ? r.to : r.ref
            if (!stored[live])
                stored[live] = []
            stored[live].push(r.ref)
        }
        return stored
    }

    // The asset `only`, else the selected ones, into the quick collection, or out of it when all are in.
    function _quickToggle(only) {
        const names = _names(only === undefined ? grid.selectedRows() : _refsFor(only).map(_rowOf))
        if (names.length === 0)
            return
        const quick = sourceList.collectionsRead ? sourceList.collections.find(c => c.builtin === "quick") : undefined
        if (!quick) {
            _say("The collections aren't read yet, so the quick collection wasn't changed.")
            return
        }
        if (_stillSaving(quick))
            return
        _whole(quick, quick => {
            const stored = _stored(quick)
            if (names.every(n => stored[n])) {
                // Every stored name of each, so nothing of the asset stays behind; one array, in one pass.
                const remove = []
                for (const n of names)
                    for (const s of stored[n])
                        remove.push(s)
                _saveCollection(quick, {remove: remove}, names.length)
            } else {
                const add = names.filter(n => !stored[n])
                _saveCollection(quick, {add: add}, add.length)
            }
        })
    }

    // `then(c)` on the whole collection `c`: as held, or, when `collections.list` cut its refs
    // (`refs_truncated`, more than 100: ARCH-025) or listed it as a stub (`row_cut`, too large to
    // list: no refs at all), as `collection.get` reads it, which then replaces
    // the held entry. While that read is out, B and the menu on it send nothing (`_saving`); a read
    // that fails changes nothing and says why.
    function _whole(c, then) {
        if (!c.refs_truncated && !c.row_cut) {
            then(c)
            return
        }
        const What = _collectionName(c).charAt(0).toUpperCase() + _collectionName(c).slice(1)
        const asked = sourceList.workspaceId()
        const saving = asked + "/" + c.id
        _saving[saving] = true
        CoreCall.call(core, "collection.get", {id: c.id}, {
            owner: root,
            ok: r => {
                delete root._saving[saving]
                const whole = r && r.structured ? r.structured.collection : null
                if (sourceList.workspaceId() !== asked) {
                    root._say(What + " wasn't changed: the workspace changed.")
                } else if (!whole || whole.id !== c.id || whole.refs_truncated || whole.row_cut) {
                    root._say(What + " wasn't changed: the core's answer held no whole collection.")
                } else {
                    sourceList.replaceCollection(whole)
                    then(whole)
                }
            },
            error: e => {
                delete root._saving[saving]
                root._say(What + " wasn't changed: "
                          + Core.shownText(String(e && e.message ? e.message : "the core didn't answer."), 200))
            }
        })
    }

    // How lines name the collection `c`.
    function _collectionName(c) {
        return c.builtin === "quick" ? "the quick collection" : "“" + Core.shownText(String(c.name), 80) + "”"
    }

    // The saves out, by workspace and collection id: while one is, the held entry doesn't show
    // what it asked yet, so B (or "Add to collection") on it sends nothing and says so.
    property var _saving: ({})

    function _stillSaving(c) {
        if (!_saving[sourceList.workspaceId() + "/" + c.id])
            return false
        _say("Still saving " + _collectionName(c) + ".")
        return true
    }

    // One `collection.save` of `change` ({add} or {remove}) on the collection `c`, for `count`
    // assets; the line says what it did, or the core's words. Its answer (the collection as saved)
    // replaces the held entry at once, so the next B decides on it.
    function _saveCollection(c, change, count) {
        const what = _collectionName(c)
        const What = what.charAt(0).toUpperCase() + what.slice(1)
        if (!connected) {
            _say(What + " wasn't changed: the core isn't connected.")
            return
        }
        const asked = sourceList.workspaceId()
        const saving = asked + "/" + c.id
        _saving[saving] = true
        CoreCall.call(core, "collection.save", Object.assign({id: c.id}, change), {
            owner: root,
            ok: r => {
                delete root._saving[saving]
                const view = r && r.structured ? r.structured.collection : null
                if (view && sourceList.workspaceId() === asked)
                    sourceList.replaceCollection(view)
                root._say((change.add ? "Added " + count + " to " : "Removed " + count + " from ") + what + ".")
            },
            error: e => {
                delete root._saving[saving]
                root._say(What + " wasn't changed: "
                          + Core.shownText(String(e && e.message ? e.message : "the core didn't answer."), 200))
            }
        })
    }

    // Queues one call of `tool` per item ({ref, args}) as one batch, the trash's in its lane;
    // `mark` ({rating} or {label}) when the Selection is to be written once the rows are re-read.
    function _send(tool, items, mark) {
        items = items.filter(it => _writable(it.ref))
        if (items.length === 0)
            return
        const batch = {total: items.length, answered: 0, unsent: 0, failed: 0, ok: 0, first: "",
                       notSent: ({}), answeredUnsent: 0, maybe: 0, maybeWhy: "",
                       key: mark ? Object.keys(mark)[0] : "", waiting: 0, told: false, written: false}
        const lane = tool === "asset.trash" ? _trashQueue : _queue
        for (const it of items)
            lane.push({tool: tool, args: it.args, ref: it.ref, batch: batch})
        _queueWorkspace = sourceList.workspaceId()
        // A key on an asset whose trash call is out (its confirmation asked or to come): its call
        // is held behind it (one call per asset), and the line says so, once for the key press.
        if (tool !== "asset.trash" && _trashOut && items.some(it => it.ref === _trashOut.ref))
            _say("Waits for the trash confirmation.")
        _pump()
    }

    function _pump() {
        if (_queue.length === 0 && _trashQueue.length === 0)
            return
        if (!connected) {
            _drop(BatchWords.reason("not_connected"))
            return
        }
        // In order, but past an asset whose earlier call is out.
        let i = 0
        while (_out < editsAtOnce && i < _queue.length) {
            const e = _queue[i]
            if (_busy[e.ref]) {
                ++i
                continue
            }
            _queue.splice(i, 1)
            ++_out
            _call(e)
        }
        if (!_trashOut && _trashQueue.length > 0 && !_busy[_trashQueue[0].ref]) {
            _trashOut = _trashQueue.shift()
            _call(_trashOut)
        }
    }

    function _call(e) {
        _busy[e.ref] = (_busy[e.ref] || 0) + 1
        CoreCall.call(core, e.tool, e.args, {
            owner: root,
            ok: r => root._answered(e, (r && r.structured) || {}, null),
            error: err => root._answered(e, null, err || {}),
            pending: p => root._confirm(p)
        })
    }

    // A call waits for a confirmation: the shared dialog shows it (the Confirmations panel).
    function _confirm(p) {
        if (p && typeof p.confirmation_id === "string" && shell && typeof shell.openPanelOn === "function")
            shell.openPanelOn("confirmations", "showConfirmation", p.confirmation_id, true)
    }

    function _answered(e, s, err) {
        if (--_busy[e.ref] <= 0)
            delete _busy[e.ref]
        if (e === _trashOut)
            _trashOut = null
        else
            --_out
        const b = e.batch
        ++b.answered
        const o = BatchWords.outcome(err, Core.shownText)
        if (err && o.kind === "unsent") {
            b.notSent[o.why] = (b.notSent[o.why] || 0) + 1
            ++b.answeredUnsent
        } else if (err && o.kind === "unknown") {
            ++b.maybe
            b.maybeWhy = o.why
        } else if (err) {
            if (++b.failed === 1)
                b.first = Core.shownText(String(err.message || err.code || "the core didn't answer."), 200)
        } else {
            ++b.ok
            if (b.key !== "")
                _waitFor(e.ref, b, s)
        }
        _ended(b)
        // `core.unreachable` is what a call gets when the core couldn't be used: lil-qt's
        // `client_error` (crates/lil-qt/src/requests.rs) gives it for lil-client's `NotConnected`
        // and `WorkspaceChanged` (nothing sent) and `Closed` (the connection was lost or left, a
        // workspace switch included, while the call was out). Either way the queue's connection is
        // gone, so what waits is dropped, not sent, whatever `connection` reads yet: lil-client
        // tells the state apart from the calls' outcomes, in no fixed order. The drop's reason is
        // the answer's when it says nothing was sent, else that the core isn't connected.
        if (err && err.code === "core.unreachable")
            _drop(o.kind === "unsent" ? o.why : BatchWords.reason("not_connected"))
        else
            _pump()
    }

    // The batch's line once its last call is answered, and its Selection write once its last
    // waiting asset is settled; each at most once.
    function _ended(b) {
        if (b.answered + b.unsent < b.total)
            return
        if (!b.told) {
            b.told = true
            if (b.failed > 0 || b.maybe > 0 || b.answeredUnsent > 0) {
                const parts = Object.keys(b.notSent).map(why => BatchWords.notDone(b.notSent[why], _edits, "applied", why))
                parts.push(BatchWords.mayNot(b.maybe, _edits, "applied", b.maybeWhy))
                // The refusals, with the first one's words.
                parts.push(BatchWords.notDone(b.failed, _edits, "applied", b.first.replace(/\.$/, "")))
                _say(BatchWords.join(parts))
            }
        }
        if (b.key !== "" && b.ok > 0 && b.waiting === 0 && !b.written) {
            b.written = true
            // Reads the grid's kept row maps, which the grid's own `dataChanged` and `modelReset`
            // handlers drop: the rows written are fresh because those handlers, connected first to
            // the same model, run before this panel's. test_an_unchanged_asset_doesnt_wait shows it
            // for `dataChanged` (the Selection's rows read 4, 4, 4 after the re-read); no test here
            // shows it for a reset.
            writeSelection()
        }
    }

    // `ref` answered `s` in batch `b`: an earlier batch's wait on it for the same key is settled
    // (this answer is later), and it waits for its row's re-read; not when it isn't listed, nor
    // when its row already shows the answer (a mark that changes nothing gets no event, or the
    // re-read came first). One row read per answer.
    function _waitFor(ref, b, s) {
        if (_waits[ref])
            _settle(ref, b.key)
        const row = assets.rowOf(ref)
        if (row < 0)
            return
        const m = assets.get(row)
        if (m && (b.key === "rating" ? Number(m.rating || 0) === Number(s.rating || 0)
                                     : String(m.label || "") === String(s.label || "")))
            return
        if (!_waits[ref])
            _waits[ref] = []
        _waits[ref].push({batch: b, key: b.key})
        ++b.waiting
        ++_waitCount
    }

    // Settles `ref`'s waits for `key` (every key when undefined).
    function _settle(ref, key) {
        const list = _waits[ref]
        if (!list)
            return
        const done = list.filter(w => key === undefined || w.key === key)
        const left = list.filter(w => !(key === undefined || w.key === key))
        if (left.length > 0)
            _waits[ref] = left
        else
            delete _waits[ref]
        _waitCount -= done.length
        for (const w of done) {
            --w.batch.waiting
            _ended(w.batch)
        }
    }

    function _settleAll() {
        for (const ref of Object.keys(_waits))
            _settle(ref)
    }

    // Rows `first` to `last` were re-read (or are going): their waits are settled.
    function _rowsRead(first, last) {
        for (let r = first; r <= last && _waitCount > 0; ++r) {
            ++_waitRowReads
            const ref = grid.refAt(r)
            if (_waits[ref])
                _settle(ref)
        }
    }

    // What waits in the queue and the lane is dropped, not sent; the line says how many. A batch
    // that lost calls says what failed too once its calls out are answered (`_ended`). With
    // `after`, the lines are said after the event's other handlers: on a workspace change the
    // source list clears its line in its own handler, which may run before or after this one.
    function _drop(why, after) {
        const lost = _queue.concat(_trashQueue)
        if (lost.length === 0)
            return
        _queue = []
        _trashQueue = []
        for (const e of lost) {
            ++e.batch.unsent
            e.batch.notSent[why] = (e.batch.notSent[why] || 0) + 1
        }
        const n = lost.length
        if (!after)
            _keepLost()
        _sayAfter = !!after
        _say(BatchWords.notDone(n, _edits, "applied", why))
        for (const e of lost)
            _ended(e.batch)
        _sayAfter = false
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onConnectionChanged() {
            if (!root.connected) {
                root._closeMenu()
                root._drop(BatchWords.reason("not_connected"))
                root._closeKeep()
                root._dropDismiss(BatchWords.reason("not_connected"), false)
            } else {
                root._lostWorkspace = null
            }
        }
        function onWorkspaceChanged() {
            if (root._lostWorkspace !== null && sourceList.workspaceId() !== root._lostWorkspace) {
                // What was dropped on the lost connection was dropped by the switch: its reason
                // (BatchWords' own words) is said as the workspace's change.
                root._sayAfter = true
                root._say(root._lostLine.split(BatchWords.reason("not_connected"))
                          .join(BatchWords.reason("workspace_changed")))
                root._sayAfter = false
            }
            if (sourceList.workspaceId() !== root._menuWorkspace)
                root._closeMenu()
            if (root._queue.length + root._trashQueue.length > 0 && sourceList.workspaceId() !== root._queueWorkspace)
                root._drop(BatchWords.reason("workspace_changed"), true)
            if (sourceList.workspaceId() !== root._keepWorkspace)
                root._closeKeep()
            if (root._dismissOut && sourceList.workspaceId() !== root._dismissWorkspace)
                root._dropDismiss(BatchWords.reason("workspace_changed"), true)
            // Another workspace (not a reconnect to the same): the selection goes, as at a source
            // change, so nothing of the old workspace is offered to the Inspector, Review or a key;
            // so does a showAsset waiting or searching (its ref names the old workspace).
            if (sourceList.workspaceId() !== root._selectionWorkspace) {
                root._selectionWorkspace = sourceList.workspaceId()
                root._endSeek()
                root._unlistedRef = ""
                root.quickLookRef = ""
                pictureWindow.close()
                grid.closeStack()
                grid.setSelection([])
                root.writeSelection()
            }
        }
    }

    // ---- the Inbox ----------------------------------------------------------------------------

    // A refused Inbox item's reason (its `refused` code) in words; a code these don't know, as it
    // is. The spec lists the codes only (Appendix H), so the words are ours.
    function refusedWords(code) {
        switch (String(code)) {
        case "too_large": return "too large"
        case "link": return "a link, not a file"
        case "path_invalid": return "its path can't be used"
        case "instruction_surface": return "named like an agent's instruction file"
        }
        return Core.shownText(String(code), 60)
    }

    // The Inbox's state shown: "new", "kept" or "dismissed", through the filters (as setFilter).
    function setInboxState(state) {
        if (source !== "inbox" || ["new", "kept", "dismissed"].indexOf(state) < 0)
            return
        const v = _filterValue("state", state, "inbox")
        if (v !== undefined && filters.state !== v)
            setFilters({state: v})
    }

    // A listed Inbox row's map (AssetListModel.get), or null.
    function _inboxRow(id) {
        const row = source === "inbox" ? grid.rowOf(id) : -1
        return row >= 0 ? assets.get(row) : null
    }

    // "Keep…" can act: the grid's current item is listed and wasn't refused.
    readonly property bool _currentKeepable: {
        assets.loaded
        grid.count
        const m = _inboxRow(grid.currentRef)
        return !!m && !m.refused
    }
    readonly property bool _anySelected: grid.selectionRevision >= 0 && grid.selectedRefs().length > 0

    // ---- Keep ----

    property var _keepDialog: null
    // The Inbox item the dialog is for, the workspace it was opened in, and a serial that every
    // opening and closing (not by the user) moves on: an answer for an older one is dropped.
    property string _keepId
    property string _keepWorkspace
    property int _keepSerial: 0
    // Moved by a workspace, connection or source change only: a keep sent before is dropped.
    property int _keptSerial: 0
    // The file name of the Inbox item the dialog is for.
    property string _keepName
    property var _typesCall: null

    function keepCurrent() {
        if (source !== "inbox" || grid.currentRef === "")
            return
        const m = _inboxRow(grid.currentRef)
        if (m)
            _keepRow(m)
    }

    function keepInboxItem(arg, focus) {
        const id = arg && typeof arg === "object" && typeof arg.import_id === "string" ? arg.import_id : ""
        if (id === "")
            return
        if (focus)
            grid.forceActiveFocus()
        const m = _inboxRow(id)
        if (!m) {
            _say("That Inbox item isn't listed any more.")
            return
        }
        _keepRow(m)
    }

    function _keepRow(m) {
        if (m.refused) {
            _say("This item wasn't copied (" + refusedWords(m.refused) + "), so it can only be dismissed.")
            return
        }
        if (m.inbox_state === "kept") {
            _say("Already kept as " + Core.shownText(String(m.kept_as || ""), 300) + ".")
            return
        }
        if (!connected) {
            _say("Nothing was kept: the core isn't connected.")
            return
        }
        _openKeep(m)
    }

    // The asset type for a file of this media kind (lil-schema display.rs `media_kind_of` gives the
    // kind from the extension; lil-core interchange/handlers.rs `kind_of_format` gives image,
    // audio, video and model3d for the same formats); "" for a kind with none of its own. The
    // media kind `document` is PDFs and office files, not the asset type `document`, which is a
    // LILITH document (`.lildoc`, whose media kind is `other`): `_openKeep` names that type from
    // the extension.
    function _typeOfKind(kind) {
        switch (kind) {
        case "image": return "image"
        case "audio": return "audio"
        case "video": return "video"
        case "model_3d": return "model3d"
        }
        return ""
    }

    // An Inbox file's name made an asset id (lil_schema::refs::is_asset_id): the stem (the name
    // before its last ".", unless that is its first character), accents taken off (NFKD, then
    // the combining marks U+0300–U+036F dropped), lowercase, each run of anything but a-z and 0-9
    // one "_", no "_" at either end; "item_" before it when it doesn't start with a letter ("item"
    // when nothing is left); at most 63 characters, no "_" at the end; "_item" after a name Windows
    // keeps for a device (con, prn, aux, nul, com1-com9, lpt1-lpt9: lil-schema paths.rs
    // `is_reserved`, which the asset's folder must pass).
    function suggestedAssetId(name) {
        let stem = String(name || "")
        const dot = stem.lastIndexOf(".")
        if (dot > 0)
            stem = stem.slice(0, dot)
        let id = stem.normalize("NFKD").replace(/[̀-ͯ]/g, "").toLowerCase()
                     .replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "")
        if (!/^[a-z]/.test(id))
            id = id === "" ? "item" : "item_" + id
        id = id.slice(0, 63).replace(/_+$/, "")
        return /^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/.test(id) ? id + "_item" : id
    }

    function _openKeep(m) {
        if (!_keepDialog)
            _keepDialog = keepComponent.createObject(root, {parent: root.Window.contentItem})
        const d = _keepDialog
        _resetKeep()
        // Over the window the panel is in now (a floating dock moves the panel to another).
        d.parent = root.Window.contentItem
        const serial = _keepSerial
        _keepId = String(m.ref)
        _keepName = String(m.name || "")
        _keepWorkspace = sourceList.workspaceId()
        d.itemName = Core.shownText(_keepName, 4096)
        const kindType = _typeOfKind(String(m.media_kind || ""))
        d.defaultAssetId = suggestedAssetId(String(m.name || ""))
        // A LILITH document (kind_of_format "lildoc"): type `document` when the index lists it.
        d.defaultType = kindType !== "" ? kindType : /\.lildoc$/i.test(_keepName) ? "document" : ""
        d.types = kindType !== "" ? [kindType] : []
        // The projects read again; the types the index knows, over every project.
        sourceList.reread("projects")
        _typesCall = CoreCall.call(core, "assets.query", {facets: true, limit: 1}, {
            owner: root,
            ok: r => {
                if (serial !== root._keepSerial)
                    return
                root._typesCall = null
                const f = r && r.structured && r.structured.facets
                const types = []
                for (const e of (f && Array.isArray(f.type) ? f.type : [])) {
                    if (e && typeof e.value === "string" && e.value.trim() !== "" && types.indexOf(e.value) < 0)
                        types.push(e.value)
                }
                if (kindType !== "" && types.indexOf(kindType) < 0)
                    types.push(kindType)
                d.types = types
            },
            error: () => {
                if (serial === root._keepSerial)
                    root._typesCall = null
            }
        })
        d.open()
    }

    // The answer of a keep sent is dropped only when the workspace, the connection or the source
    // changed since (`_keptSerial`). Otherwise, while the dialog is still the opening it was sent
    // from and open, the answer goes there; if it was closed or opened for another item since, the
    // line says the outcome with the item named, and the dialog is left alone.
    function _sendKeep(project, assetId, type) {
        const opening = _keepSerial
        const sent = _keptSerial
        const name = Core.shownText(_keepName, 200)
        const d = _keepDialog
        const here = () => opening === root._keepSerial && d.visible
        CoreCall.call(core, "inbox.keep", {import_id: _keepId, project: project, asset_id: assetId, type: type}, {
            owner: root,
            slowAfterMs: root.slowWaitMs,
            slow: () => {
                if (sent === root._keptSerial && here())
                    d.slow = true
            },
            ok: r => {
                if (sent !== root._keptSerial)
                    return
                const there = here()
                if (there) {
                    d.busy = false
                    d.close()
                }
                const s = (r && r.structured) || {}
                if (typeof s.kept_as === "string" && s.kept_as !== "") {
                    root._say("Already kept as " + Core.shownText(s.kept_as, 300) + ".")
                } else {
                    const w = Array.isArray(s.warnings) && s.warnings.length > 0 ? String(s.warnings[0]) : ""
                    root._say((there ? "Kept as " : "Kept " + name + " as ") + Core.shownText(String(s.ref || ""), 300) + "."
                              + (w !== "" ? " " + Core.shownText(w, 200) : ""))
                }
            },
            error: e => {
                if (sent !== root._keptSerial)
                    return
                const text = Core.shownText(String(e && (e.message || e.code) || "the core didn't answer."), 2000)
                if (here()) {
                    d.busy = false
                    d.errorText = text
                } else {
                    root._say(name + " wasn't kept: " + text)
                }
            }
        })
    }

    // The dialog closes and what it waits for is dropped, a keep sent included (another workspace,
    // source or connection).
    function _closeKeep() {
        ++_keptSerial
        _resetKeep()
    }

    // The dialog closes and its opening's reads are dropped (it opens again, or closes).
    function _resetKeep() {
        ++_keepSerial
        if (_typesCall) {
            _typesCall.cancel()
            _typesCall = null
        }
        if (_keepDialog) {
            _keepDialog.busy = false
            _keepDialog.close()
        }
    }

    Component {
        id: keepComponent
        SaveToProjectDialog {
            core: root.core
            projects: sourceList.projects
            onAccepted: (project, assetId, type) => root._sendKeep(project, assetId, type)
        }
    }

    // ---- "Open from LILITH" (APP-010) ----

    // The dialog, made at first use, over the window the panel is in now; what it gives is opened
    // by the shell.
    property var _openDialog: null
    function openFromLilith() {
        if (!_openDialog)
            _openDialog = openDialogComponent.createObject(root, {parent: root.Window.contentItem})
        _openDialog.parent = root.Window.contentItem
        _openDialog.opener = toolbar.openButton
        _openDialog.open()
    }

    Component {
        id: openDialogComponent
        OpenFromLilithDialog {
            core: root.core
            onChosen: refOrPath => {
                if (root.shell)
                    root.shell.openTarget({target: refOrPath, intent: "open", focus: true})
            }
        }
    }

    // ---- Dismiss ----

    property bool _dismissOut: false
    // The calls still to send (lists of at most 500 ids), the workspace they were asked in, and a
    // serial a drop moves on (the answer of the call out is then dropped).
    property var _dismissQueue: []
    property string _dismissWorkspace
    property int _dismissSerial: 0
    readonly property int dismissAtOnce: 500

    // Dismisses the selected items, or `only` the one named.
    function dismissSelected(only) {
        if (source !== "inbox")
            return
        if (_dismissOut) {
            _say("Still dismissing.")
            return
        }
        const refs = _refsFor(only)
        if (refs.length === 0)
            return
        if (!connected) {
            _say("Nothing was dismissed: the core isn't connected.")
            return
        }
        // Each row's `inbox_state` alone (role 24, AssetListModel's ROLES), not its whole map.
        const ids = refs.filter(r => grid.roleAt(grid.rowOf(r), 24) === "new")
        if (ids.length === 0) {
            _say("Only new items can be dismissed.")
            return
        }
        const calls = []
        for (let i = 0; i < ids.length; i += dismissAtOnce)
            calls.push(ids.slice(i, i + dismissAtOnce))
        _dismissQueue = calls
        _dismissWorkspace = sourceList.workspaceId()
        _dismissOut = true
        _dismissNext()
    }

    function _dismissNext() {
        if (_dismissQueue.length === 0) {
            _dismissOut = false
            return
        }
        const ids = _dismissQueue[0]
        _dismissQueue = _dismissQueue.slice(1)
        const serial = _dismissSerial
        CoreCall.call(core, "inbox.dismiss", {import_ids: ids}, {
            owner: root,
            ok: () => {
                if (serial === root._dismissSerial)
                    root._dismissNext()
            },
            error: e => {
                if (serial !== root._dismissSerial)
                    return
                const rest = root._dismissQueue.reduce((a, c) => a + c.length, 0)
                ++root._dismissSerial
                root._dismissQueue = []
                root._dismissOut = false
                // By BatchWords' outcome: nothing sent (all of them, the answer's reason), this
                // call's may not have been applied (the rest weren't sent: the core isn't
                // connected), or the core refused it (all of them, its words).
                const o = BatchWords.outcome(e, Core.shownText)
                const words = Core.shownText(String(e && (e.message || e.code) || "the core didn't answer."), 200)
                root._say(o.kind === "unsent" ? BatchWords.notDone(ids.length + rest, root._entries, "dismissed", o.why)
                          : o.kind === "unknown"
                            ? BatchWords.join([BatchWords.mayNot(ids.length, root._entries, "dismissed", o.why),
                                               BatchWords.notDone(rest, root._entries, "dismissed",
                                                                  BatchWords.reason("not_connected"))])
                          : BatchWords.notDone(ids.length + rest, root._entries, "dismissed", words.replace(/\.$/, "")))
            }
        })
    }

    // What wasn't sent is dropped, and the line says how many (the call out may still land).
    function _dropDismiss(why, after) {
        if (!_dismissOut)
            return
        const n = _dismissQueue.reduce((a, c) => a + c.length, 0)
        ++_dismissSerial
        _dismissQueue = []
        _dismissOut = false
        if (n === 0)
            return
        if (!after)
            _keepLost()
        _sayAfter = !!after
        _say(BatchWords.notDone(n, _entries, "dismissed", why))
        _sayAfter = false
    }

    Connections {
        target: assets
        // A row read again settles its waits; a change of thumbnails alone (its one role,
        // AssetListModel's `thumb`) reads nothing. A re-read names no role.
        function onDataChanged(topLeft, bottomRight, roles) {
            if (root._waitCount === 0)
                return
            if (roles && roles.length > 0 && roles.every(r => r === grid._thumbRole))
                return
            root._rowsRead(topLeft.row, bottomRight.row)
        }
        function onRowsAboutToBeRemoved(parent, first, last) {
            if (root._waitCount > 0)
                root._rowsRead(first, last)
        }
        // Rows read afresh: every wait is settled.
        function onModelReset() {
            root._settleAll()
        }
    }

    // ---- the menu ----

    // The workspace the menu was opened in.
    property string _menuWorkspace

    // What the menu was opened on went away (another source or workspace, the core not ready):
    // it closes and forgets it, so an entry chosen after sends nothing.
    function _closeMenu() {
        if (!_menu)
            return
        _menu.close()
        _menu.ref = ""
        _menu.refs = []
        _menu.rows = []
    }

    // Opens the menu at `row` (the grid's menuRequested), at (`x`, `y`) in the grid, on the
    // selection; never on the Inbox.
    function openAssetMenu(row, x, y) {
        if (source === "" || source === "inbox")
            return
        const ref = grid.refAt(row)
        if (ref === "")
            return
        if (!_menu)
            _menu = menuComponent.createObject(root)
        _menuWorkspace = sourceList.workspaceId()
        _menu.ref = ref
        _menu.refs = grid.selectedRefs()
        _menu.rows = grid.selectedRows()
        _menu.popup(grid, x, y)
    }

    function _menuItems() {
        const items = []
        const refs = _menu.refs
        const rows = _menu.rows
        for (let i = 0; i < refs.length; ++i) {
            const m = rows[i]
            if (m && m.asset_id)
                items.push({ref: refs[i], row: m, args: {project: String(m.project), asset_id: String(m.asset_id)}})
        }
        return items
    }

    function _deprecate(deprecated) {
        _send("asset.deprecate", _menuItems().filter(it => !deprecated || it.row.deprecated !== true)
              .map(it => ({ref: it.ref, args: Object.assign(it.args, {deprecated: deprecated})})), null)
    }

    function _trash() {
        _send("asset.trash", _menuItems(), null)
    }

    // What CopyOut copies of the row `m` (an AssetListModel.get map): its approved version.
    function _copyItem(ref, m) {
        return {ref: ref, project: String(m.project), asset_id: String(m.asset_id), type: String(m.type || ""),
                version: String(m.approved_version || ""), thumb: String(m.display_path || "")}
    }

    function _copy() {
        const items = _menuItems()
        if (items.length === 1)
            copyOut.copy(_copyItem(items[0].ref, items[0].row))
    }

    function _copyReference() {
        copyOut.copyReference(_menuItems().map(it => it.ref))
    }

    // The grid's tileDragged: the tile's asset, with its thumbnail as the drag image.
    function _dragTile(row, tile) {
        const m = assets.get(row)
        const ref = grid.refAt(row)
        if (!m || !m.asset_id || ref === "")
            return
        const t = tile ? tile.thumb : null
        copyOut.drag(_copyItem(ref, m), t && t.state === "ready" ? String(t.url) : "")
    }

    CopyOut {
        id: copyOut
        core: root.core
        onSaid: (words, warning) => root._say(words)
        // Taken back only while the line still shows it.
        onUnsaid: words => {
            if (sourceList.message === words)
                root._say("")
        }
    }

    function _addToCollection(id) {
        // B's rule: only the assets not in it yet are added (a moved one is in under its `to`).
        const c = sourceList.collections.find(c => c.id === id)
        const names = _names(_menu.rows)
        if (!c || names.length === 0 || _stillSaving(c))
            return
        _whole(c, c => {
            const stored = _stored(c)
            const add = names.filter(n => !stored[n])
            if (add.length === 0)
                _say("Already in " + _collectionName(c) + ".")
            else
                _saveCollection(c, {add: add}, add.length)
        })
    }

    Component {
        id: menuComponent
        AssetMenu {
            core: root.core
            collections: sourceList.collections
            collectionsRead: sourceList.collectionsRead
            onOpenInReviewChosen: ref => root._openReview(ref, "grid")
            onCollectionChosen: id => root._addToCollection(id)
            onDeprecateChosen: deprecated => root._deprecate(deprecated)
            onTrashChosen: root._trash()
            onCopyChosen: root._copy()
            onCopyReferenceChosen: root._copyReference()
        }
    }

    // ---- the selection ------------------------------------------------------------------------

    function writeSelection() {
        if (!selection)
            return
        const all = grid.selectedRefs()
        const maps = grid.selectedRows()
        // A ref no longer listed (between a removal and the grid's pruning) is left out.
        const refs = []
        const rows = []
        for (let i = 0; i < all.length; ++i) {
            if (maps[i]) {
                refs.push(all[i])
                rows.push(maps[i])
            }
        }
        selection.refs = refs
        selection.rows = rows
        selection.active = _unlistedRef !== "" ? _unlistedRef
                         : grid.currentRef !== "" && grid.isSelected(grid.currentRef) ? grid.currentRef
                         : refs.length > 0 ? refs[0] : ""
        selection.source = source
        selection.selectionChanged()
        // Quick look shows the selected item while Space is held.
        if (quickLookRef !== "")
            showQuickLook()
    }

    // A source change clears the selection at once (nothing of the old source is written under
    // the new one's name), and so does a change to another workspace (`onWorkspaceChanged`). A
    // showAsset waiting for a source to appear is kept, and stays shown.
    onSourceChanged: {
        const keep = _lastSource === "" ? _pendingShow : ""
        if (_lastSource !== "")
            _endSeek()
        _lastSource = source
        _unlistedRef = keep
        grid.startFresh()
        grid.setSelection([])
        quickLookRef = ""
        pictureWindow.close()
        _closeMenu()
        _closeKeep()
        writeSelection()
    }
    onFiltersChanged: {
        _endSeek()
        quickLookRef = ""
        _scheduleWrite()
    }
    onSortIndexChanged: {
        _endSeek()
        _scheduleWrite()
    }
    onTilePxChanged: _scheduleWrite()

    AssetListModel {
        id: assets
        // No core until first shown: nothing is read and no topic followed before (P4c-R18).
        core: root.shown ? root.core : null
        source: root.source
        filtersJson: JSON.stringify(root.filters)
        sortJson: JSON.stringify(toolbar.sorts[root.sortIndex].sort)
        anchorRef: grid.currentRef
        onLoadedChanged: {
            if (loaded && root._pendingShow !== "")
                root.showAsset(root._pendingShow, false)
        }
        // A page in: the search looks for its asset on the next turn (the view's own handling
        // done). A reset (a reload) doesn't end it: it keeps a ref, and seekTimer goes on.
        // Quick look closes when its asset leaves the list.
        onRowsRemoved: root._dropGoneQuickLook()
        onModelReset: root._dropGoneQuickLook()
        onRowsInserted: {
            if (root._seekRef === "")
                return
            ++root._seekPages
            root._seekIdle = 0
            seekNow.restart()
        }
    }

    // The search's steps: the next turn after a page comes in (seekNow), and every 50 ms while it
    // lasts (seekTimer: a page that adds no row gives no signal, nor does a reload's end, and
    // canFetchMore none).
    Timer {
        id: seekNow
        interval: 0
        onTriggered: root._seekStep()
    }
    Timer {
        id: seekTimer
        objectName: "seekTimer"
        interval: 50
        repeat: true
        running: root._seekRef !== ""
        onTriggered: root._seekStep()
    }

    // The one AssetDetail of the panel (APP-147): the expanded stack's asset, else quick look's.
    AssetDetail {
        id: detail
        core: root.shown ? root.core : null
        assetRef: grid.expandedRef !== "" ? grid.expandedRef
                : root.quickLookRef !== "" && root.source !== "inbox" ? root.quickLookRef : ""
        active: assetRef !== "" && (root.visible || !!pictureWindow.window)
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    // The left column: one scrollable strip, the sources above the facets.
    Flickable {
        id: leftColumn
        objectName: "leftColumn"
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        width: Theme.sideColumnWidth
        contentWidth: width
        contentHeight: leftStrip.implicitHeight + 2 * Theme.spacing
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        QQC.ScrollBar.vertical: QQC.ScrollBar {}

        Column {
            id: leftStrip
            x: Theme.spacing
            y: Theme.spacing
            width: leftColumn.width - 2 * Theme.spacing
            spacing: Theme.spacing

            SourceList {
                id: sourceList
                width: parent.width
                core: root.shown ? root.core : null
                active: root.shown
                chosen: root.source
                filters: root.filters
                onSourceChosen: key => root.chooseSource(key)
                onSourceDeleted: key => root._forgetSource(key)
                onReveal: item => root.revealInColumn(item)
                onRowsChanged: {
                    const name = nameOf(root._source)
                    if (name !== "")
                        root._goneName = name
                    root._lateSeed()
                    root._checkSource()
                }
            }

            Text {
                width: parent.width
                visible: facetPanel.visible
                topPadding: Theme.spacing
                text: "Filters"
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize + 1
                font.bold: true
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }

            FacetPanel {
                id: facetPanel
                width: parent.width
                height: contentHeight
                // Not for the Inbox, whose items have no marks.
                visible: root.source !== "" && root.source !== "inbox"
                filters: root.filters
                facetsJson: assets.facetsJson
                source: root.source
                failed: !!assets.error
                onFiltersEdited: next => root.setFilters(next)
                onCurrentItemChanged: {
                    if (activeFocus && currentItem)
                        root.revealInColumn(currentItem)
                }
            }
        }
    }

    // Scrolls the left column so that `item` (a row inside it) is in view.
    function revealInColumn(item) {
        const p = item.mapToItem(leftStrip, 0, 0)
        const top = p.y + leftStrip.y
        const bottom = top + item.height
        if (top < leftColumn.contentY)
            leftColumn.contentY = Math.max(0, top - Theme.spacing)
        else if (bottom > leftColumn.contentY + leftColumn.height)
            leftColumn.contentY = Math.min(leftColumn.contentHeight - leftColumn.height, bottom - leftColumn.height + Theme.spacing)
    }

    BrowserToolbar {
        id: toolbar
        objectName: "browserToolbar"
        anchors.left: leftColumn.right
        anchors.right: parent.right
        tilePx: root.tilePx
        sortIndex: root.sortIndex
        // The Inbox lists its new items as the core gives them: no search, no sort.
        searchOff: root.source === "inbox" ? "The Inbox can't be searched." : ""
        inboxKeys: root.source === "inbox"
        sortOff: root.source === "inbox" ? "The Inbox can't be sorted." : ""
        onSearchEdited: searchWait.restart()
        onOpenFromLilith: root.openFromLilith()
        onSortChosen: sort => {
            grid.startFresh()
            // By value: the signal hands over a copy of the toolbar's sort (a map, keys in any order).
            root.sortIndex = Math.max(0, toolbar.sorts.findIndex(s => s.sort.field === sort.field && s.sort.dir === sort.dir))
        }
        onTileSizeChosen: px => root.tilePx = px
    }

    // The active filters, over the grid.
    FilterChips {
        id: chips
        objectName: "filterChips"
        anchors.top: toolbar.bottom
        anchors.left: leftColumn.right
        anchors.right: parent.right
        anchors.leftMargin: Theme.spacing
        anchors.rightMargin: Theme.spacing
        filters: root.filters
        onFiltersEdited: next => root.setFilters(next)
    }

    // The source chosen last is gone, and which is shown instead.
    Rectangle {
        id: sourceNoticeLine
        objectName: "sourceNotice"
        anchors.top: chips.bottom
        anchors.topMargin: chips.visible ? Theme.spacing / 2 : 0
        anchors.left: leftColumn.right
        anchors.right: parent.right
        height: visible ? noticeText.implicitHeight + Theme.spacing : 0
        visible: root.sourceNotice !== ""
        color: Theme.surfaceRaised

        Text {
            id: noticeText
            anchors.verticalCenter: parent.verticalCenter
            x: Theme.spacing
            width: parent.width - 2 * Theme.spacing
            text: root.sourceNotice
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }

    // The search waits for a pause in the typing.
    Timer {
        id: searchWait
        interval: 300
        onTriggered: {
            const text = toolbar.searchField.text.trim()
            if ((root.filters.text || "") === text)
                return
            const next = Object.assign({}, root.filters)
            if (text === "")
                delete next.text
            else
                next.text = text
            root.setFilters(next)
        }
    }

    // Rows are shown that may be out of date.
    Rectangle {
        id: staleLine
        objectName: "staleLine"
        anchors.top: sourceNoticeLine.bottom
        anchors.left: leftColumn.right
        anchors.right: parent.right
        height: visible ? Math.max(staleText.implicitHeight, staleTryAgain.visible ? staleTryAgain.implicitHeight : 0)
                          + Theme.spacing : 0
        visible: assets.stale && grid.count > 0
        color: Theme.surfaceRaised

        Text {
            id: staleText
            anchors.verticalCenter: parent.verticalCenter
            x: Theme.spacing
            width: parent.width - 2 * Theme.spacing - (staleTryAgain.visible ? staleTryAgain.width + Theme.spacing : 0)
            text: !root.connected ? "Not connected to the core: these assets may be out of date."
                : assets.error ? "The list couldn't be read again, so it may be out of date: "
                                 + Core.shownText(String(assets.error.message || assets.error.code || ""), 200)
                : "These assets may be out of date; they are being read again."
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        // A page failed with rows shown: the same "Try again" as with none.
        LButton {
            id: staleTryAgain
            objectName: "staleTryAgain"
            anchors.right: parent.right
            anchors.rightMargin: Theme.spacing
            anchors.verticalCenter: parent.verticalCenter
            visible: !!assets.error
            text: "Try again"
            onClicked: assets.reload()
        }
    }

    // Changes to assets the list doesn't show were ignored: a reload shows them.
    Rectangle {
        id: changesLine
        objectName: "changesLine"
        anchors.top: staleLine.bottom
        anchors.left: leftColumn.right
        anchors.right: parent.right
        height: visible ? changesRefresh.implicitHeight + Theme.spacing : 0
        visible: assets.ignoredChanges > 0
        color: Theme.surfaceRaised

        LButton {
            id: changesRefresh
            objectName: "changesRefresh"
            x: Theme.spacing
            anchors.verticalCenter: parent.verticalCenter
            text: MoneyText.count(String(assets.ignoredChanges))
                  + (assets.ignoredChanges === 1 ? " change" : " changes") + ": refresh"
            Accessible.description: "Reads the source again, to show the changes to assets it doesn't list"
            onClicked: assets.reload()
        }
    }

    // The Inbox bar: made only while the Inbox is shown.
    Loader {
        id: inboxBarLoader
        anchors.top: changesLine.bottom
        anchors.left: leftColumn.right
        anchors.right: parent.right
        height: item ? item.implicitHeight : 0
        active: root.shown && root.source === "inbox"
        sourceComponent: inboxBarComponent
    }

    Component {
        id: inboxBarComponent
        Item {
            id: bar
            objectName: "inboxBar"
            readonly property alias watchLine: watch
            implicitHeight: Math.max(stateChoice.implicitHeight, keepButton.implicitHeight) + Theme.spacing

            InboxWatchLine {
                id: watch
                objectName: "inboxWatchLine"
                core: root.core
                anchors.left: parent.left
                anchors.leftMargin: Theme.spacing
                anchors.right: controls.left
                anchors.rightMargin: 2 * Theme.spacing
                anchors.verticalCenter: parent.verticalCenter
            }

            Row {
                id: controls
                anchors.right: parent.right
                anchors.rightMargin: Theme.spacing
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.spacing

                // New / Kept / Dismissed: one always chosen; its name says which.
                LComboBox {
                    id: stateChoice
                    objectName: "inboxStateChoice"
                    readonly property var states: ["new", "kept", "dismissed"]
                    width: 150
                    model: ["New", "Kept", "Dismissed"]
                    label: "Show: " + displayText
                    currentIndex: Math.max(0, states.indexOf(root.filters.state || "new"))
                    onActivated: index => {
                        root.setInboxState(states[index])
                        currentIndex = Qt.binding(() => Math.max(0, states.indexOf(root.filters.state || "new")))
                    }
                }

                LButton {
                    id: keepButton
                    objectName: "inboxKeep"
                    text: "Keep…"
                    core: root.core
                    requiresCore: true
                    enabled: root._currentKeepable
                    onClicked: root.keepCurrent()
                }

                LButton {
                    objectName: "inboxDismiss"
                    text: "Dismiss"
                    core: root.core
                    requiresCore: true
                    enabled: root._anySelected
                    onClicked: root.dismissSelected()
                }
            }

            // `watching`, a snapshot or a resync of `inbox`: the watch line reads the watch again.
            Connections {
                target: sourceList
                function onInboxEvent(data) {
                    if (data.kind === "watching")
                        watch.reread()
                }
                function onInboxResynced() {
                    watch.reread()
                }
            }
        }
    }

    AssetGrid {
        id: grid
        objectName: "assetGrid"
        anchors.top: inboxBarLoader.bottom
        anchors.left: leftColumn.right
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.spacing / 2
        focus: true
        model: assets
        detail: detail
        tilePx: root.tilePx
        menuless: root.source === "inbox"
        Component.onCompleted: refusedWords = root.refusedWords
        onSelectionEdited: root.writeSelection()
        onMenuRequested: (row, x, y) => root.openAssetMenu(row, x, y)
        onTileDragged: (row, tile) => root._dragTile(row, tile)
        onTakeDragged: root._say(Exports.whyNot("take"))
        onOpenAsked: root.source === "inbox" ? pictureWindow.open() : root._openReview(currentRef, "loupe")
        onTakeOpenAsked: root._openReview(expandedRef, "loupe", {run: takeStack.currentRunId, take: takeStack.currentTake})
        // The user acting on the grid ends a showAsset search (the grid's own changes don't), and
        // the act at once replaces an asset shown the unlisted way (nothing is written otherwise).
        onUserActed: {
            root._endSeek()
            if (root._unlistedRef !== "") {
                root._unlistedRef = ""
                root.writeSelection()
            }
        }
    }

    // Loading, empty, a failed read with nothing to show, no workspace or no project.
    Column {
        anchors.centerIn: grid
        width: Math.min(grid.width - 2 * Theme.spacing, 420)
        spacing: Theme.spacing
        visible: stateLine.text !== ""

        Text {
            id: stateLine
            objectName: "browserState"
            width: parent.width
            text: {
                if (!root.core || (root.connected && !root.hasWorkspace))
                    return "Open a workspace to browse its assets."
                if (root.source === "")
                    return "Choose a project in the top bar to see its assets."
                if (!root.shown || grid.count > 0)
                    return ""
                if (assets.error)
                    return "The assets couldn't be read: " + Core.shownText(String(assets.error.message || assets.error.code || ""), 300)
                if (!assets.loaded)
                    return root.connected ? "Reading the assets…" : "Waiting for the core…"
                // The Inbox's `state` is its own, not a filter the user chose (it takes no other).
                return (Object.keys(root.filters).some(k => k !== "state")
                        ? "Nothing here matches the filters." : "Nothing here yet.")
                       + (root.connected ? "" : " Not connected to the core, so this may be out of date.")
            }
            textFormat: Text.PlainText
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            color: assets.error && grid.count === 0 ? Theme.danger : Theme.textMuted
            font.pixelSize: Theme.fontSize + 1
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        LButton {
            objectName: "browserTryAgain"
            anchors.horizontalCenter: parent.horizontalCenter
            visible: !!assets.error && grid.count === 0 && root.source !== ""
            text: "Try again"
            onClicked: assets.reload()
        }
    }

    QuickLook {
        id: quickLook
        objectName: "quickLook"
        anchors.fill: grid
        detail: root.source !== "inbox" ? detail : null
        loupe: root.loupe
        row: root.quickLookRef !== "" && assets.rowOf(root.quickLookRef) >= 0 ? assets.get(assets.rowOf(root.quickLookRef)) : null
    }

    BrowserPicture {
        id: pictureWindow
        browser: root
        onWindowChanged: {
            if (!window && !root.visible)
                grid.closeStack()
        }
    }
}
