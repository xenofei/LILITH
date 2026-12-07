// The Asset browser (APP-147, APP-157, APP-138; Appendix J "Asset browser"), first half: the toolbar
// (search, sort, the thumbnail size, the view keys) over a grid of the current project's assets,
// the project being the only browser source until Task 15 adds the others. The current project is
// the top bar's (the shell's project switcher: what a call naming no project uses), else
// `core.project`.
//
// Reads start when the panel is first shown (P4c-R18: `shown` latches then), never before: until
// then its AssetListModel has no core, so nothing is asked and no topic is followed; its AssetDetail
// is active only while a stack is open or quick look shows, and the panel is visible, so a panel
// not in use holds no `asset:` subscription. Hidden, it lets quick look go and closes the stack.
// The list follows the core's events itself (P4c-R15).
//
// States, in words: loading ("Reading the assets…"), empty ("Nothing here yet.", or with filters
// "Nothing here matches the filters.", each saying it may be out of date while the core isn't
// connected), a read that failed with nothing to show (the core's message, and "Try again"), and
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
//   setFilter({field, value}, focus)
//                             `field` is an assets.query argument: `project` (the current project
//                             does nothing; another is ignored and logged until Task 15's sources),
//                             or `status`, `type`, `tags`, `rating_min`, `label`, `flag`, which
//                             replace that filter on the current source.
// With `focus` the grid takes the keyboard.
//
// What the shell passes (DockedPanel, ShellWindow.createDock) is declared with a literal default or
// none, never a binding, and only `core` and `title` are required (setSource's initial properties).
import QtQuick
import Lilith.Core
import Lilith.UiKit

ScopeKeys {
    id: root

    required property var core
    required property string title
    // The app's state folder (Panels.js wantsStateDir); browser.json is Task 15's.
    property string stateDir
    // True from the first time the panel is on the screen, then for good (P4c-R18).
    property bool shown
    // The shell's one Selection, set after Component.onCompleted (null in a panel test without one).
    property Selection selection: null
    // The shell (its project switcher), or null.
    property var shell: null

    // The thumbnail size of the source (browser.json's tile_px from Task 15): a tier.
    property int tilePx: 160
    // The source's filters (assets.query arguments; `text` is the search field's) and sort.
    property var filters: ({})
    property int sortIndex: 0
    // "quality" or "speed": the Loupe and quick look setting (P4c-R27; browser.json from Task 15).
    property string loupe: "quality"

    readonly property alias toolbar: toolbar
    readonly property alias grid: grid
    readonly property alias quickLook: quickLook
    readonly property Item takeStack: grid.takeStack
    readonly property alias assets: assets
    readonly property alias detail: detail
    readonly property alias stateLine: stateLine
    readonly property alias staleLine: staleLine

    readonly property bool connected: !!core && core.connection === "ready"
    readonly property bool hasWorkspace: !!core && !!core.workspace
    readonly property string currentProject: {
        const sw = shell && shell.topBar ? shell.topBar.projectSwitcher : null
        if (sw && sw.current !== "")
            return sw.current
        return core && core.project ? String(core.project) : ""
    }
    // The browser source (Selection.source and AssetListModel.source): the current project.
    readonly property string source: currentProject !== "" ? "project:" + currentProject : ""
    readonly property var _searchless: {
        const f = Object.assign({}, filters)
        delete f.text
        return f
    }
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
    Component.onCompleted: _lastSource = source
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
        }
    }

    // ---- open requests ------------------------------------------------------------------------

    function showAsset(ref, focus) {
        const asked = String(ref || "")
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

    // Whether the source may list `ref`: for a project, a ref of that workspace and project (as
    // its first row's is); never for the Inbox (its rows are imports, not refs); anything else
    // may be in any other source.
    function _sourceMayList(ref) {
        if (source === "inbox")
            return false
        if (!source.startsWith("project:"))
            return true
        const prefix = /^lil:\/\/[^\/]+\/[^\/]+\//.exec(ref)
        return !!prefix && grid.refAt(0).startsWith(prefix[0])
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
        if (field === "project") {
            if (String(value) !== currentProject)
                console.log("Asset browser: a filter on another project (" + Core.shownText(String(value), 60)
                            + ") is ignored; the browser shows the current project only.")
        } else if (["status", "type", "tags", "rating_min", "label", "flag"].indexOf(field) >= 0
                   && value !== undefined && value !== null) {
            const next = Object.assign({}, filters)
            next[field] = field === "rating_min" ? Number(value)
                        : field === "tags" || field === "label" || field === "flag" ? [String(value)]
                        : String(value)
            setFilters(next)
        } else {
            console.log("Asset browser: a filter on \"" + Core.shownText(field, 40) + "\" is ignored.")
        }
        if (focus)
            grid.forceActiveFocus()
    }

    function setFilters(next) {
        grid.startFresh()
        filters = next
    }

    function removeFilter(field) {
        const next = Object.assign({}, filters)
        delete next[field]
        setFilters(next)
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
    }
    onSortIndexChanged: _endSeek()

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

    BrowserToolbar {
        id: toolbar
        objectName: "browserToolbar"
        anchors.left: parent.left
        anchors.right: parent.right
        tilePx: root.tilePx
        sortIndex: root.sortIndex
        filters: root._searchless
        onSearchEdited: searchWait.restart()
        onSortChosen: sort => {
            grid.startFresh()
            // By value: the signal hands over a copy of the toolbar's sort (a map, keys in any order).
            root.sortIndex = Math.max(0, toolbar.sorts.findIndex(s => s.sort.field === sort.field && s.sort.dir === sort.dir))
        }
        onTileSizeChosen: px => root.tilePx = px
        onFilterRemoved: field => root.removeFilter(field)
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
        anchors.top: toolbar.bottom
        anchors.left: parent.left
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
        anchors.left: parent.left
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
                return (Object.keys(root.filters).length > 0 ? "Nothing here matches the filters." : "Nothing here yet.")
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
