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
// when the collections are read, and put on once they are if the filters weren't changed
// meanwhile), the first sort and 160 px, and keeps no entry while it has those. (The first source
// after none keeps the panel's values, its defaults when the panel is made, those the new source
// takes.) A filter, restored or set by setFilter, is kept only in the shape assets.query takes it
// (`QueryArgs`, `_filterValue`): `status` and `type` a text or a list of texts; `tags`, `label` and
// `flag` a list of texts (one text becomes a list of one); `rating_min` a whole number 0 to 5;
// `deprecated` show, hide or only; `notes` open, any or none; `text` a text, not on the Inbox (it
// has no search); `state` only on the Inbox; no other key. The file is read when the panel is made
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
// not in use holds no `asset:` subscription. Hidden, it lets quick look go and closes the stack.
// The list follows the core's events itself (P4c-R15).
//
// States, in words: loading ("Reading the assets…"), empty ("Nothing here yet.", or with filters
// "Nothing here matches the filters.", never on the Inbox; each saying it may be out of date while
// the core isn't connected), a read that failed with nothing to show (the core's message, and "Try again"), and
// stale rows (a line over the grid). With no workspace or no project it says so.
//
// Keys: the panel's root is a ScopeKeys (P4c-R16, scope "browser_review"), so the browser and Review
// scope's keys reach it only through the focus chain, never while the search field has the focus.
// This task handles `view.quick_look` (Space held: QuickLook shows the active item, follows the
// selection while held, and closes on `released`); Task 16 adds the others to `onAction`. The
// grid's own keys are AssetGrid's.
//
// Selection: the panel writes the shell's Selection (`refs` in the list's order, `rows`, `active`,
// `source`, then `selectionChanged()`) whenever the grid's selection changes, and when the source
// changes. `rows` are the grid's kept maps (AssetGrid.selectedRows), read again only for rows the
// model says changed. Open requests reach it
// through the shell's `openPanelOn` (`content[method](arg, focus)`):
//   showAsset(ref, focus)     one of three ways. Before the list has loaded it waits for it
//                             (with no source yet, the Inspector shows it meanwhile); the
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
// With `focus` the grid takes the keyboard.
//
// What the shell passes (DockedPanel, ShellWindow.createDock) is declared with a literal default or
// none, never a binding, and only `core` and `title` are required (setSource's initial properties).
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.UiKit

ScopeKeys {
    id: root

    required property var core
    required property string title
    // The app's state folder (Panels.js wantsStateDir), where browser.json is kept.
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
    // first show (the Settings entry writes it).
    property string loupe: "quality"
    // The wait before browser.json is written after a change (ms). A test may lower it.
    property int stateWriteMs: 1000

    readonly property alias toolbar: toolbar
    readonly property alias grid: grid
    readonly property alias quickLook: quickLook
    readonly property Item takeStack: grid.takeStack
    readonly property alias assets: assets
    readonly property alias detail: detail
    readonly property alias stateLine: stateLine
    readonly property alias staleLine: staleLine
    readonly property alias sources: sourceList
    readonly property alias facets: facetPanel
    readonly property alias chips: chips
    readonly property alias leftColumn: leftColumn
    readonly property alias sourceNoticeLine: sourceNoticeLine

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
            grid.closeStack()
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
            // With no source yet, the Inspector shows it while it waits.
            if (source === "")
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
    function setFilters(next) {
        grid.startFresh()
        filters = JSON.parse(JSON.stringify(next || {}))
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

    // A source never seen: its defaults (a saved search's own `deprecated`, M-1, among them).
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

    // M-1: the source shown has no kept state and its collection wasn't listed when it was
    // restored: its rule's `deprecated` is put on when the list lands, if the filters are still
    // those it was restored with (`_seedAt`, as `_canon` gives them).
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
        if (seed !== "" && filters.deprecated === undefined && _canon(filters) === _seedAt)
            setFilters(Object.assign({}, filters, {deprecated: seed}))
    }
    property string _seedLate
    property string _seedAt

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
    // (`QueryArgs`, asset_read_tools.rs; L-1, L-5), or undefined: `status` and `type` a text or a
    // list of texts; `tags`, `label` and `flag` a list of texts (one text becomes a list of one);
    // `rating_min` a whole number 0 to 5; `deprecated` show, hide or only; `notes` open, any or
    // none; `text` a text, but not on the Inbox (it has no search); `state` only on the Inbox; any
    // other key none.
    function _filterValue(key, v, source) {
        const texts = x => Array.isArray(x) && x.every(t => typeof t === "string")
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
            return typeof v === "string" && source !== "inbox" ? v : undefined
        case "state":
            return typeof v === "string" && source === "inbox" ? v : undefined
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
            _seedAt = _canon(filters)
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
        _seedAt = _canon(filters)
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
        quickLookRef = ref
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
    // the new one's name). A showAsset waiting for a source to appear is kept, and stays shown.
    onSourceChanged: {
        const keep = _lastSource === "" ? _pendingShow : ""
        if (_lastSource !== "")
            _endSeek()
        _lastSource = source
        _unlistedRef = keep
        grid.startFresh()
        grid.setSelection([])
        quickLookRef = ""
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
        active: assetRef !== "" && root.visible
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
        // The Inbox lists its new items as the core gives them: no search, no sort (L-4).
        searchOff: root.source === "inbox" ? "The Inbox can't be searched." : ""
        sortOff: root.source === "inbox" ? "The Inbox can't be sorted." : ""
        onSearchEdited: searchWait.restart()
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

    AssetGrid {
        id: grid
        objectName: "assetGrid"
        anchors.top: staleLine.bottom
        anchors.left: leftColumn.right
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.spacing / 2
        focus: true
        model: assets
        detail: detail
        tilePx: root.tilePx
        onSelectionEdited: root.writeSelection()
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
                // The Inbox's `state` is its own, not a filter the user chose; it has no other.
                return (root.source !== "inbox" && Object.keys(root.filters).some(k => k !== "state")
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
}
