// The Asset browser's grid (APP-147, APP-156): a GridView of AssetTile over an AssetListModel, with
// Task 0's settings (spike 13 S0.2: `reuseItems: false`, `cacheBuffer: 0`, Qt's own flick velocity).
//
// Keyboard: one tab stop (role List, "Assets"). The arrows, Home, End, Page Up and Page Down move the
// current tile and select it alone; with Shift they select from the anchor to it; with Ctrl they
// move the current tile and leave the selection. Ctrl+Space adds the current tile to the selection
// or takes it out. Return or Enter on a tile with rounds waiting opens its stack (TakeStack, the
// latest open round's takes over the tile's row); while it is open Left and Right move between its
// takes, Return, Enter or Escape close it, and Up, Down, Home, End and the Page keys close it and
// move as usual. Return on a tile with no round waiting, Escape with no stack open, and any key
// with Alt held aren't taken, so they reach what is above the grid. The scope's keys (Space, P,
// 1 ...) aren't the grid's: they reach the panel's ScopeKeys through the focus chain. An open stack
// is always the current tile's: whatever makes another tile current closes it. The Menu key or
// Shift+F10 asks for the context menu at the current tile (brought into view first), a right click
// on a tile asks for it there, and one on the open stack asks for the stack's asset's
// (`menuRequested`; the panel opens AssetMenu): a tile not selected is selected alone first. With
// `menuless` (the Inbox) none of them does anything, the selection and the focus included.
//
// Mouse: a click selects the tile alone, Ctrl+click adds or removes it, Shift+click selects the
// range from the anchor; a click on a tile's stack button opens or closes its stack; a click on a
// take makes it current, and a click elsewhere on the open stack (its round label) or on another
// tile closes it. A double click (two plain clicks; DoubleClick) on a tile says `openAsked()` and one on
// a take `takeOpenAsked()`: the first click has made it current, and what it cut off is scrolled into
// view only when no second click can come (or at the next key), so that it stays under the pointer. A
// left-button mouse drag on a tile, past the platform's drag distance, drags that
// tile's asset out (`tileDragged`; the panel's CopyOut does the rest): a tile not selected is
// selected alone first, and only the pressed tile's asset is dragged. One on a take of the open
// stack drags nothing (`takeDragged`; a take can't be copied). A mouse drag doesn't flick the grid
// (`acceptedButtons: Qt.NoButton`): the wheel, the scroll bar, the keys and touch still scroll it.
// With `menuless` (the Inbox) a drag does nothing. Hovering a tile shows its tooltip (one for the
// grid), whose last line is
// the status log's `by`; it is read again when the model says its row changed, and let go when
// rows are removed or the list is reset.
//
// Selection is kept by `ref`, never by row (Task 12's rules): `isSelected(ref)`, `selectedRefs()` in
// the list's order, `selectedRows()` (each one's AssetListModel.get map), `currentRef`. An edit
// costs what it changes: the refs are kept in the list's order as the selection is built (no sort,
// no walk of the whole selection on a key press), a Shift range moves by the rows between the old
// and the new current tile only, and each selected row's map is read once and kept until the
// model says that row changed (`dataChanged` of any role but `thumb`), it leaves the selection, or
// the list is reset. A reload's model reset keeps the view's place (the recipe in Task
// 12's report: the place saved in onModelAboutToBeReset, put back on the next turn of the event
// loop after onModelReset; here a zero-interval Timer of the grid's rather than Qt.callLater, so no
// deferred call runs after the grid is gone) and finds the current tile again with `rowOf`; a new source, filter or sort
// (`startFresh()`) goes to the top. As the view scrolls or the tile size changes it tells the model
// `visibleRange(first, last, tier, scalePct)`, so only the tiles in view ask for thumbnails.
//
// `currentGone()` says that the current tile's asset, or the open stack's current take, has just gone, not
// by the user's move, and before another is current. `selectionEdited()` says the user changed the selection or the current tile; the panel writes the
// shell's Selection then.
import QtQuick
import QtQuick.Templates as T
import Lilith.Core
import Lilith.UiKit
import "../../core/Refs.js" as Refs
import "../../core/StatusWords.js" as StatusWords

GridView {
    id: grid

    // The picture's side: a tier of Theme.tileSizes.
    property int tilePx: 160
    // The panel's AssetDetail, which the stack reads.
    property var detail: null
    // A refused Inbox item's reason in words, `refusedWords(code)` (the panel's), for the tiles and
    // the tooltip; null: the code as it is.
    property var refusedWords: null
    // No context menu here (the Inbox): a right click, the Menu key and Shift+F10 change nothing,
    // the selection included.
    property bool menuless: false

    // The selection, by ref (edited in place; `selectionRevision` changes with every edit, and the
    // tiles' bindings read it); its refs in the list's order; whether it is exactly the range from
    // `anchorRef` to `_rangeEndRef`; and each selected row's map, by ref.
    property var _selected: ({})
    property var _order: []
    property string _rangeEndRef
    property bool _isRange: false
    property var _maps: ({})
    property int selectionRevision: 0
    // Task 12's ROLES: `thumb` is role 19 (a change of it alone leaves a row's map as it is).
    readonly property int _thumbRole: Qt.UserRole + 19
    // Changes when the hovered row is read again.
    property int _hoverRevision: 0
    // The current tile's ref (kept across a reload), and the anchor of a Shift range.
    property string currentRef
    property string anchorRef
    // The asset whose stack is open, or "".
    property string expandedRef
    readonly property alias takeStack: stack
    readonly property alias tooltip: tip
    // The tile under the pointer, or -1.
    property int hoveredIndex: -1

    readonly property int columns: Math.max(1, Math.floor(width / cellWidth))
    readonly property int scalePct: Math.max(100, Math.min(400, Math.round(Screen.devicePixelRatio * 100)))

    // The place a reload's reset keeps, and whether the next reset starts fresh (a new source,
    // filter or sort).
    property real _savedY: 0
    property string _savedRef
    property bool _fresh: true
    property bool _resetting: false
    // A tile made current between a reset and its restore (showAsset once the list loads): kept.
    property bool _currentDuringReset: false

    signal selectionEdited()
    signal currentGone()
    // The user acted on the grid: a key it acts on, a tap on a tile, its stack button or the stack,
    // or the stack button's accessible press. Emitted once per action, before the action's effect
    // (the panel ends a showAsset search on it).
    signal userActed()
    // The context menu is asked for at `row`, at (`x`, `y`) in the grid: a right click on a tile,
    // or the Menu key or Shift+F10 at the current tile. A tile not selected is selected alone
    // first; on a selected one the selection stays.
    signal menuRequested(int row, real x, real y)
    // A mouse drag began on the tile `tile` at `row` (now selected), or on a take of the open stack.
    signal tileDragged(int row, var tile)
    signal takeDragged()
    // A double click on the current tile, or on the open stack's current take.
    signal openAsked()
    signal takeOpenAsked()

    cellWidth: tilePx + 2 * Theme.spacing
    cellHeight: tilePx + 2 * Theme.spacing + 2 * Theme.fontSize + 10
    reuseItems: false
    cacheBuffer: 0
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    // A mouse drag is a drag-out, not a flick.
    acceptedButtons: Qt.NoButton
    activeFocusOnTab: true
    keyNavigationEnabled: true
    highlightFollowsCurrentItem: !clickWait.running
    currentIndex: -1

    Accessible.role: Accessible.List
    Accessible.name: "Assets"

    delegate: AssetTile {}

    // ---- rows and refs ------------------------------------------------------------------------

    function refAt(row) {
        return model && row >= 0 && row < count ? String(model.data(model.index(row, 0), Qt.UserRole)) : ""
    }
    // A role of a row by its number in Task 12's table (6 is runs_waiting).
    function roleAt(row, role) {
        return model && row >= 0 && row < count ? model.data(model.index(row, 0), Qt.UserRole + role) : undefined
    }
    function rowOf(ref) {
        return model && ref !== "" ? model.rowOf(ref) : -1
    }

    function isSelected(ref) {
        return _selected[ref] === true
    }

    // The selected refs, in the list's order.
    function selectedRefs() {
        return _order.slice()
    }

    // A selected row's map (AssetListModel.get), read once and kept; null when it isn't listed.
    function rowMap(ref) {
        let m = _maps[ref]
        if (m === undefined) {
            const row = rowOf(ref)
            m = row >= 0 ? model.get(row) : null
            if (m)
                _maps[ref] = m
        }
        return m || null
    }

    // The selected rows' maps, in `selectedRefs()` order.
    function selectedRows() {
        return _order.map(r => rowMap(r))
    }

    // The selection becomes `refs` (in the list's order), keeping the maps of those still in it.
    function _setOrder(refs, isRange, endRef) {
        const selected = {}
        const maps = {}
        for (const r of refs) {
            selected[r] = true
            if (r in _maps)
                maps[r] = _maps[r]
        }
        _selected = selected
        _maps = maps
        _order = refs
        _isRange = isRange
        _rangeEndRef = endRef
        ++selectionRevision
    }

    function setSelection(refs) {
        _setOrder(refs.slice(), false, "")
    }

    // Row `row` added to the selection (its map read with it); its ref.
    function _add(row) {
        const m = model.get(row)
        const ref = String(m.ref)
        _selected[ref] = true
        _maps[ref] = m
        return ref
    }

    function _drop(ref) {
        delete _selected[ref]
        delete _maps[ref]
    }

    // The selection becomes the rows from the anchor `a` to `row`. When it was the range from the
    // same anchor, only the rows between its old end and `row` are read or dropped.
    function _selectRange(a, row) {
        const lo = Math.min(a, row)
        const hi = Math.max(a, row)
        const c = _isRange ? rowOf(_rangeEndRef) : -1
        if (c >= 0 && _order.length === Math.abs(c - a) + 1) {
            const oldLo = Math.min(a, c)
            const keepLo = Math.max(lo, oldLo)
            const keepHi = Math.min(hi, Math.max(a, c))
            const from = keepLo - oldLo
            const to = keepHi - oldLo + 1
            if (_order.length - (to - from) > 256) {
                // Many dropped: the kept ones copied (deleting thousands of keys costs more).
                const selected = {}
                const maps = {}
                for (let i = from; i < to; ++i) {
                    const r = _order[i]
                    selected[r] = true
                    if (r in _maps)
                        maps[r] = _maps[r]
                }
                _selected = selected
                _maps = maps
            } else {
                for (let i = 0; i < from; ++i)
                    _drop(_order[i])
                for (let i = to; i < _order.length; ++i)
                    _drop(_order[i])
            }
            const before = []
            const after = []
            for (let r = lo; r < keepLo; ++r)
                before.push(_add(r))
            for (let r = keepHi + 1; r <= hi; ++r)
                after.push(_add(r))
            _order = before.concat(_order.slice(from, to), after)
            _rangeEndRef = refAt(row)
            ++selectionRevision
            return
        }
        const refs = []
        for (let r = lo; r <= hi; ++r) {
            const ref = refAt(r)
            refs.push(ref)
            if (!(ref in _maps))
                _maps[ref] = model.get(r)
        }
        _setOrder(refs, true, refAt(row))
    }

    // `ref` (at `row`) in or out of the selection, the list's order kept.
    function _toggle(ref, row) {
        if (_selected[ref]) {
            _drop(ref)
            const i = _order.indexOf(ref)
            if (i >= 0)
                _order.splice(i, 1)
        } else {
            _selected[ref] = true
            let lo = 0
            let hi = _order.length
            while (lo < hi) {
                const mid = (lo + hi) >> 1
                if (rowOf(_order[mid]) < row)
                    lo = mid + 1
                else
                    hi = mid
            }
            _order.splice(lo, 0, ref)
        }
        _isRange = false
        ++selectionRevision
    }

    function clearSelection() {
        setSelection([])
        anchorRef = ""
        selectionEdited()
    }

    // Makes `row` current and scrolls it into view, unless a first click just chose it (clickWait).
    function setCurrent(row) {
        if (row < 0 || row >= count)
            return
        currentIndex = row
        currentRef = refAt(row)
        if (!clickWait.running)
            positionViewAtIndex(row, GridView.Contain)
        if (_resetting)
            _currentDuringReset = true
    }

    // Selects `row`: "only" (it alone), "toggle" (added or taken out), "range" (from the anchor to
    // it), or "keep" (the selection stays); it becomes current.
    function selectRow(row, how) {
        if (row < 0 || row >= count)
            return
        const ref = refAt(row)
        if (how === "only") {
            _setOrder([ref], true, ref)
            anchorRef = ref
        } else if (how === "toggle") {
            _toggle(ref, row)
            anchorRef = ref
        } else if (how === "range") {
            let from = rowOf(anchorRef)
            if (from < 0) {
                from = currentIndex >= 0 ? currentIndex : row
                anchorRef = refAt(from)
                _isRange = false
            }
            _selectRange(from, row)
        }
        setCurrent(row)
        selectionEdited()
    }

    // ---- the stack ----------------------------------------------------------------------------

    function hasOpenRound(row) {
        return Number(roleAt(row, 6) || 0) > 0
    }

    function openStack(row) {
        if (!hasOpenRound(row))
            return false
        if (currentIndex !== row)
            selectRow(row, "only")
        expandedRef = refAt(row)
        placeStack()
        return true
    }

    function closeStack() {
        expandedRef = ""
    }

    function toggleStack(row) {
        if (expandedRef !== "" && expandedRef === refAt(row))
            closeStack()
        else
            openStack(row)
    }

    // Lays the stack over the expanded tile's row, from the tile, kept inside the grid's width.
    function placeStack() {
        const row = rowOf(expandedRef)
        if (row < 0) {
            if (expandedRef !== "" && model && model.loaded)
                closeStack()
            return
        }
        // The tile's own place in the content when it is made, else where the grid lays it.
        const tile = itemAtIndex(row)
        const x0 = tile ? tile.x : (row % columns) * cellWidth
        stack.y = tile ? tile.y : Math.floor(row / columns) * cellHeight
        stack.x = Math.max(0, Math.min(x0, width - stack.width))
    }

    // ---- input --------------------------------------------------------------------------------

    DoubleClick { id: clicks }

    // Runs while a second click may still come: nothing is scrolled meanwhile but by the user, whose
    // scrolling ends it.
    Timer {
        id: clickWait
        interval: Qt.styleHints.mouseDoubleClickInterval
        onTriggered: if (grid.currentIndex >= 0) grid.positionViewAtIndex(grid.currentIndex, GridView.Contain)
    }

    // A click with `modifiers` at `at` (in the window) on `what`: true when it ends a double click.
    function _isDouble(at, what, modifiers) {
        clickWait.stop()
        if (modifiers & (Qt.ControlModifier | Qt.ShiftModifier)) {
            clicks.forget()
            return false
        }
        const second = clicks.tapped(at, what)
        if (!second)
            clickWait.restart()
        return second
    }

    // A tile's TapHandler: `pos` in the tile's coordinates.
    function tileTapped(row, pos, modifiers) {
        userActed()
        forceActiveFocus(Qt.MouseFocusReason)
        const item = itemAtIndex(row)
        const button = item ? item.stackButtonRect() : null
        if (button && pos.x >= button.x && pos.x < button.x + button.width
                && pos.y >= button.y && pos.y < button.y + button.height) {
            clicks.forget()
            clickWait.stop()
            toggleStack(row)
            return
        }
        const second = _isDouble(item ? item.mapToItem(null, pos.x, pos.y) : pos, refAt(row), modifiers)
        if (expandedRef !== "" && refAt(row) !== expandedRef)
            closeStack()
        if (modifiers & Qt.ControlModifier)
            selectRow(row, "toggle")
        else if (modifiers & Qt.ShiftModifier)
            selectRow(row, "range")
        else
            selectRow(row, "only")
        if (second)
            openAsked()
    }

    // A click on the take at `index` of the open stack (-1: none), as tileTapped.
    function takeTapped(index, at, modifiers) {
        userActed()
        forceActiveFocus(Qt.MouseFocusReason)
        if (index < 0)
            return
        const second = _isDouble(at, expandedRef + "#" + index, modifiers)
        stack.currentIndex = index
        if (second)
            takeOpenAsked()
    }

    // A tile's right click: `pos` in the tile's coordinates.
    function tileMenu(row, pos) {
        if (menuless)
            return
        forceActiveFocus(Qt.MouseFocusReason)
        const item = itemAtIndex(row)
        const p = item ? item.mapToItem(grid, pos.x, pos.y) : Qt.point(0, 0)
        askMenu(row, p.x, p.y)
    }

    // A tile's DragHandler became active: the tile's asset is dragged, as a tap acts first.
    function tileDragStarted(row, tile) {
        if (menuless || row < 0 || row >= count)
            return
        userActed()
        forceActiveFocus(Qt.MouseFocusReason)
        if (expandedRef !== "" && refAt(row) !== expandedRef)
            closeStack()
        if (!isSelected(refAt(row)))
            selectRow(row, "only")
        tileDragged(row, tile)
    }

    // The menu asked for at `row` (at `x`, `y` in the grid), as a tap acts: userActed first.
    function askMenu(row, x, y) {
        if (menuless || row < 0 || row >= count)
            return
        userActed()
        if (!isSelected(refAt(row)))
            selectRow(row, "only")
        menuRequested(row, x, y)
    }

    // Where a key moves the current tile from `from`, or -1 when it isn't a move key.
    function target(key, from) {
        const last = count - 1
        const page = Math.max(1, Math.floor(height / cellHeight)) * columns
        switch (key) {
        case Qt.Key_Left: return Math.max(0, from - 1)
        case Qt.Key_Right: return Math.min(last, from + 1)
        case Qt.Key_Up: return from - columns >= 0 ? from - columns : from
        case Qt.Key_Down: return from + columns <= last ? from + columns : from
        case Qt.Key_Home: return 0
        case Qt.Key_End: return last
        case Qt.Key_PageUp: return Math.max(0, from - page)
        case Qt.Key_PageDown: return Math.min(last, from + page)
        default: return -1
        }
    }

    Keys.onPressed: event => {
        clickWait.stop()
        // Alt with any key isn't the grid's; GridView's own arrow keys are off for that press.
        const alt = (event.modifiers & Qt.AltModifier) !== 0
        keyNavigationEnabled = !alt
        if (alt)
            return
        const ctrl = (event.modifiers & Qt.ControlModifier) !== 0
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0
        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
        // The menu at the current tile, brought into view first: under its picture.
        if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && shift && !ctrl)) {
            if (currentIndex >= 0 && !itemAtIndex(currentIndex)) {
                positionViewAtIndex(currentIndex, GridView.Contain)
                forceLayout()
            }
            const tile = currentIndex >= 0 ? itemAtIndex(currentIndex) : null
            if (tile) {
                const p = tile.mapToItem(grid, Theme.spacing, tile.height - Theme.spacing)
                askMenu(currentIndex, Math.max(0, Math.min(width, p.x)), Math.max(0, Math.min(height, p.y)))
                event.accepted = true
            }
            return
        }
        // userActed, once, before what the key does.
        let told = false
        const act = () => {
            if (!told) {
                told = true
                userActed()
            }
        }
        if (expandedRef !== "") {
            if (event.key === Qt.Key_Left || event.key === Qt.Key_Right) {
                act()
                stack.move(event.key === Qt.Key_Left ? -1 : 1)
                event.accepted = true
                return
            }
            if (enter || event.key === Qt.Key_Escape) {
                act()
                closeStack()
                event.accepted = true
                return
            }
            if (target(event.key, 0) >= 0) {
                act()
                closeStack()
            }
        }
        if (enter) {
            if (currentIndex >= 0 && hasOpenRound(currentIndex)) {
                act()
                openStack(currentIndex)
                event.accepted = true
            }
            return
        }
        if (event.key === Qt.Key_Space && ctrl) {
            act()
            if (currentIndex >= 0)
                selectRow(currentIndex, "toggle")
            event.accepted = true
            return
        }
        if (count === 0)
            return
        const to = target(event.key, Math.max(0, currentIndex))
        if (to < 0)
            return
        act()
        event.accepted = true
        // With no current tile yet, a move starts at the first tile (End at the last).
        const row = currentIndex >= 0 ? to : event.key === Qt.Key_End ? count - 1 : 0
        if (ctrl && !shift)
            setCurrent(row)
        else
            selectRow(row, shift ? "range" : "only")
    }

    Keys.onReleased: event => keyNavigationEnabled = true

    // ---- the model ----------------------------------------------------------------------------

    // A new source, filter or sort: the next reset goes to the top and forgets the current tile.
    function startFresh() {
        _fresh = true
        closeStack()
        currentIndex = -1
        currentRef = ""
        anchorRef = ""
    }

    // Tells the model the rows in view and their thumbnail tier, once per turn of the event loop.
    function tellRange() {
        if (!model || typeof model.visibleRange !== "function")
            return
        const firstRow = Math.max(0, Math.floor(contentY / cellHeight))
        const lastRow = Math.floor((contentY + height - 1) / cellHeight)
        model.visibleRange(firstRow * columns, (lastRow + 1) * columns - 1, tilePx, scalePct)
    }
    function rangeLater() { rangeTimer.restart() }

    onContentYChanged: {
        rangeLater()
        // The user scrolls (the wheel, a touch): what the click waits to show isn't scrolled back to.
        if (moving)
            clickWait.stop()
    }
    onHeightChanged: rangeLater()
    onWidthChanged: {
        rangeLater()
        if (expandedRef !== "")
            tidyTimer.restart()
    }
    onCountChanged: rangeLater()
    // The new size laid out, then the current tile kept in view, the stack placed on its tile and
    // the rows in view told at the new tier (positionTimer).
    onTilePxChanged: {
        rangeLater()
        positionTimer.restart()
    }
    onModelChanged: rangeLater()
    onCurrentIndexChanged: {
        if (_resetting)
            return
        currentRef = refAt(currentIndex)
        if (expandedRef !== "" && rowOf(expandedRef) !== currentIndex)
            closeStack()
    }

    // The place kept across a reload, and the current tile found again by its ref.
    function restoreAfterReset() {
        _resetting = false
        // The rows may be in another order now: the selection's order is found again (once).
        _isRange = false
        sortSelection()
        if (_currentDuringReset) {
            _currentDuringReset = false
            positionViewAtIndex(currentIndex, GridView.Contain)
        } else {
            contentY = _savedY
            currentRef = _savedRef
            currentIndex = rowOf(_savedRef)
        }
        if (expandedRef !== "")
            placeStack()
        pruneSelection()
        followCurrent()
        tellRange()
    }

    // After a removal or a reset: a current ref the list no longer holds follows the tile that is
    // current now (none: ""), so it (and the model's anchor bound to it) never names a gone asset.
    function followCurrent() {
        if (!model || !model.loaded || currentRef === "" || rowOf(currentRef) >= 0)
            return
        currentRef = currentIndex >= 0 && currentIndex < count ? refAt(currentIndex) : ""
    }

    // Leaves out of the selection what the list no longer holds (a trashed asset, a reload without it),
    // and a ref whose row is now another workspace's same-named asset (the list finds a row by
    // project and asset id alone): no asset inherits a selection made in another workspace.
    function pruneSelection() {
        if (!model || !model.loaded)
            return
        const kept = _order.filter(r => {
            const row = rowOf(r)
            return row >= 0 && Refs.workspaceOf(refAt(row)) === Refs.workspaceOf(r)
        })
        if (kept.length !== _order.length) {
            _setOrder(kept, _isRange, _rangeEndRef)
            selectionEdited()
        }
    }

    // The selection put back in the list's order (after a reset).
    function sortSelection() {
        if (!model || !model.loaded || _order.length < 2)
            return
        const rows = {}
        for (const r of _order)
            rows[r] = rowOf(r)
        _order = _order.slice().sort((a, b) => rows[a] - rows[b])
    }

    Connections {
        target: grid.model
        ignoreUnknownSignals: true
        function onModelAboutToBeReset() {
            grid._resetting = true
            grid._savedY = grid._fresh ? grid.originY : grid.contentY
            grid._savedRef = grid._fresh ? "" : grid.currentRef
        }
        function onModelReset() {
            grid._maps = {}
            grid.hoveredIndex = -1
            restoreTimer.restart()
        }
        function onRowsAboutToBeRemoved(parent, first, last) {
            const at = grid.rowOf(grid.expandedRef !== "" ? grid.expandedRef : grid.currentRef)
            if (at >= first && at <= last)
                grid.currentGone()
        }
        function onRowsRemoved() {
            grid.hoveredIndex = -1
            tidyTimer.restart()
        }
        // A row read again: its map is read again when next asked for, and the tooltip on it.
        function onDataChanged(topLeft, bottomRight, roles) {
            if (roles && roles.length > 0 && roles.every(r => r === grid._thumbRole))
                return
            for (let r = topLeft.row; r <= bottomRight.row; ++r)
                delete grid._maps[grid.refAt(r)]
            if (grid.hoveredIndex >= topLeft.row && grid.hoveredIndex <= bottomRight.row)
                ++grid._hoverRevision
        }
        function onLoadedChanged() {
            if (grid.model.loaded)
                grid._fresh = false
        }
    }

    // Work for the next turn of the event loop, once however often it is asked for. Timers of the
    // grid's, so none fires after the grid is destroyed (a Qt.callLater would, into a dead context).
    Timer {
        id: rangeTimer
        interval: 0
        onTriggered: grid.tellRange()
    }
    Timer {
        id: restoreTimer
        interval: 0
        onTriggered: grid.restoreAfterReset()
    }
    Timer {
        id: positionTimer
        interval: 0
        onTriggered: {
            grid.forceLayout()
            if (grid.currentIndex >= 0)
                grid.positionViewAtIndex(grid.currentIndex, GridView.Contain)
            if (grid.expandedRef !== "")
                grid.placeStack()
            grid.tellRange()
        }
    }
    // A row removed, or the grid's width changed: the selection pruned and the stack placed again.
    Timer {
        id: tidyTimer
        interval: 0
        onTriggered: {
            grid.pruneSelection()
            grid.followCurrent()
            if (grid.expandedRef !== "")
                grid.placeStack()
        }
    }

    // ---- the stack and the tooltip ------------------------------------------------------------

    // In the content, over the tiles, so it scrolls with them (a row of the list for A11yWalk).
    TakeStack {
        id: stack
        objectName: "takeStack"
        parent: grid.contentItem
        detail: grid.detail
        assetRef: grid.expandedRef
        shownName: {
            const row = grid.rowOf(grid.expandedRef)
            return row >= 0 ? Core.shownText(String(grid.roleAt(row, 2) || ""), 200) : ""
        }
        tilePx: grid.tilePx
        cellWidth: grid.cellWidth
        cellHeight: grid.cellHeight
        maxWidth: grid.width
        still: clickWait.running
        onWidthChanged: if (open) grid.placeStack()
        onTakeTapped: (index, at, modifiers) => grid.takeTapped(index, at, modifiers)
        onCurrentGone: grid.currentGone()

        // A tap on the stack but not on a take (its round label) closes it; the tiles under it
        // don't get it (WithinBounds takes the press for itself). A right click anywhere on the
        // stack, a take included, asks for the menu of the stack's asset; the stack stays open.
        TapHandler {
            gesturePolicy: TapHandler.WithinBounds
            acceptedButtons: Qt.LeftButton | Qt.RightButton
            onTapped: (eventPoint, button) => {
                if (button === Qt.RightButton) {
                    grid.forceActiveFocus(Qt.MouseFocusReason)
                    const at = stack.mapToItem(grid, eventPoint.position.x, eventPoint.position.y)
                    grid.askMenu(grid.rowOf(grid.expandedRef), at.x, at.y)
                    return
                }
                grid.userActed()
                grid.forceActiveFocus(Qt.MouseFocusReason)
                const i = stack.indexAt(eventPoint.position.x, eventPoint.position.y)
                if (i >= 0)
                    stack.currentIndex = i
                else
                    grid.closeStack()
            }
        }

        // A mouse drag on a take drags nothing: it says why. (A take's own TapHandler gives way.)
        DragHandler {
            objectName: "takeDrag"
            target: null
            acceptedDevices: PointerDevice.Mouse
            acceptedButtons: Qt.LeftButton
            enabled: !grid.menuless
            onActiveChanged: {
                if (active && stack.indexAt(centroid.pressPosition.x, centroid.pressPosition.y) >= 0)
                    grid.takeDragged()
            }
        }
    }

    // The tooltip's widest line, measured (a Text with no width set: its implicit width).
    Text {
        id: tipMeasure
        visible: false
        text: tip.text
        textFormat: Text.PlainText
        font.pixelSize: Theme.fontSize
    }

    HoverHandler {
        id: hover
        onPointChanged: {
            const p = parent.mapToItem(grid.contentItem, point.position.x, point.position.y)
            grid.hoveredIndex = hovered ? grid.indexAt(p.x, p.y) : -1
        }
        onHoveredChanged: if (!hovered) grid.hoveredIndex = -1
    }

    // The hovered tile's tooltip (plain text, as every name is): its name, its status and version,
    // why it is out of date when it is, and who set the status last, a line each. Its size is its
    // text's, at most 360 px wide (a longer line is elided), and it stays inside the grid: under
    // the tile, or over its foot at the bottom.
    T.ToolTip {
        id: tip
        objectName: "tileTooltip"
        parent: grid
        delay: 600
        padding: 6
        readonly property var row: {
            grid._hoverRevision
            return grid.hoveredIndex >= 0 && grid.model ? grid.model.get(grid.hoveredIndex) : null
        }
        readonly property Item tile: grid.hoveredIndex >= 0 ? grid.itemAtIndex(grid.hoveredIndex) : null
        visible: !!row && !!tile && grid.expandedRef === ""
        readonly property var lines: text === "" ? [] : text.split("\n")
        // Each line's width: the widest line's, at most what 360 px leaves.
        readonly property real lineWidth: Math.min(360 - leftPadding - rightPadding, tipMeasure.implicitWidth)
        implicitWidth: lineWidth + leftPadding + rightPadding
        implicitHeight: implicitContentHeight + topPadding + bottomPadding
        x: tile ? Math.max(0, Math.min(grid.width - width, tile.x - grid.contentX + Theme.spacing)) : 0
        y: tile ? Math.max(0, Math.min(grid.height - height, tile.y - grid.contentY + tile.height - Theme.spacing)) : 0
        text: {
            if (!row)
                return ""
            const name = Core.shownText(row.name !== "" ? row.name : row.asset_id, 200)
            if (row.untrusted)
                return name + (row.refused ? "\nInbox item, not copied: "
                                             + (typeof grid.refusedWords === "function" ? grid.refusedWords(row.refused)
                                                                                         : Core.shownText(row.refused, 60))
                                           : "\nInbox item (untrusted)")
            const lines = [name, StatusWords.word(row.status, Core.shownText)
                                 + (row.approved_version !== "" ? " · version " + Core.shownText(row.approved_version, 40) : "")]
            if (row.stale && row.status !== "stale")
                lines.push(StatusWords.outOfDateWhy)
            if (row.last_change_by !== "")
                lines.push("Status set by " + Core.shownText(row.last_change_by, 80))
            return lines.join("\n")
        }
        contentItem: Column {
            Repeater {
                model: tip.lines
                delegate: Text {
                    required property string modelData
                    objectName: "tipLine"
                    width: tip.lineWidth
                    text: modelData
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                }
            }
        }
        background: Rectangle {
            color: Theme.surfaceRaised
            radius: Theme.radius
            border.width: 1
            border.color: Theme.textMuted
        }
    }
}
