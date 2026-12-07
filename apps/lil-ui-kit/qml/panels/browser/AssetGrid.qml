// The Asset browser's grid (APP-147, APP-156): a GridView of AssetTile over an AssetListModel, with
// Task 0's settings (spike 13 S0.2: `reuseItems: false`, `cacheBuffer: 0`, Qt's own flick velocity).
//
// Keyboard: one tab stop (role List, "Assets"). The arrows, Home, End, Page Up and Page Down move the
// current tile and select it alone; with Shift they select from the anchor to it; with Ctrl they
// move the current tile and leave the selection. Ctrl+Space adds the current tile to the selection
// or takes it out. Return or Enter on a tile with rounds waiting opens its stack (TakeStack, the
// latest open round's takes over the tile's row); while it is open Left and Right move between its
// takes, Return, Enter or Escape close it, and Up, Down, Home, End and the Page keys close it and
// move as usual. Return on a tile with no round waiting, and Escape with no stack open, aren't
// taken, so they reach what is above the grid. The scope's keys (Space, P, 1 ...) aren't the
// grid's: they reach the panel's ScopeKeys through the focus chain.
//
// Mouse: a click selects the tile alone, Ctrl+click adds or removes it, Shift+click selects the
// range from the anchor; a click on a tile's stack button opens or closes its stack; a click on a
// take makes it current, and a click elsewhere on the open stack (its round label) or on another
// tile closes it. Hovering a tile shows its tooltip (one for the grid), whose last line is
// the status log's `by`.
//
// Selection is kept by `ref`, never by row (Task 12's rules): `isSelected(ref)`, `selectedRefs()` in
// the list's order, `currentRef`. A reload's model reset keeps the view's place (the recipe in Task
// 12's report: the place saved in onModelAboutToBeReset, put back on the next turn of the event
// loop after onModelReset; here a zero-interval Timer of the grid's rather than Qt.callLater, so no
// deferred call runs after the grid is gone) and finds the current tile again with `rowOf`; a new source, filter or sort
// (`startFresh()`) goes to the top. As the view scrolls or the tile size changes it tells the model
// `visibleRange(first, last, tier, scalePct)`, so only the tiles in view ask for thumbnails.
//
// `selectionEdited()` says the user changed the selection or the current tile; the panel writes the
// shell's Selection then.
import QtQuick
import QtQuick.Templates as T
import Lilith.Core
import Lilith.UiKit

GridView {
    id: grid

    // The picture's side: a tier of Theme.tileSizes.
    property int tilePx: 160
    // The panel's AssetDetail, which the stack reads.
    property var detail: null

    // The selection, by ref; `selectionRevision` changes with every edit (the tiles' bindings read it).
    property var _selected: ({})
    property int selectionRevision: 0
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

    cellWidth: tilePx + 2 * Theme.spacing
    cellHeight: tilePx + 2 * Theme.spacing + 2 * Theme.fontSize + 10
    reuseItems: false
    cacheBuffer: 0
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    activeFocusOnTab: true
    keyNavigationEnabled: true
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

    // The selected refs, in the list's order (those no longer listed are left out).
    function selectedRefs() {
        return Object.keys(_selected).map(r => ({ref: r, row: rowOf(r)})).filter(x => x.row >= 0)
            .sort((a, b) => a.row - b.row).map(x => x.ref)
    }

    function setSelection(refs) {
        const next = {}
        for (const r of refs)
            next[r] = true
        _selected = next
        ++selectionRevision
    }

    function clearSelection() {
        setSelection([])
        anchorRef = ""
        selectionEdited()
    }

    // Makes `row` current and scrolls it into view.
    function setCurrent(row) {
        if (row < 0 || row >= count)
            return
        currentIndex = row
        currentRef = refAt(row)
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
            setSelection([ref])
            anchorRef = ref
        } else if (how === "toggle") {
            const next = Object.assign({}, _selected)
            if (next[ref])
                delete next[ref]
            else
                next[ref] = true
            _selected = next
            ++selectionRevision
            anchorRef = ref
        } else if (how === "range") {
            let from = rowOf(anchorRef)
            if (from < 0) {
                from = currentIndex >= 0 ? currentIndex : row
                anchorRef = refAt(from)
            }
            const refs = []
            for (let r = Math.min(from, row); r <= Math.max(from, row); ++r)
                refs.push(refAt(r))
            setSelection(refs)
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

    // A tile's TapHandler: `pos` in the tile's coordinates.
    function tileTapped(row, pos, modifiers) {
        forceActiveFocus(Qt.MouseFocusReason)
        const item = itemAtIndex(row)
        const button = item ? item.stackButtonRect() : null
        if (button && pos.x >= button.x && pos.x < button.x + button.width
                && pos.y >= button.y && pos.y < button.y + button.height) {
            toggleStack(row)
            return
        }
        if (expandedRef !== "" && refAt(row) !== expandedRef)
            closeStack()
        if (modifiers & Qt.ControlModifier)
            selectRow(row, "toggle")
        else if (modifiers & Qt.ShiftModifier)
            selectRow(row, "range")
        else
            selectRow(row, "only")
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
        const ctrl = (event.modifiers & Qt.ControlModifier) !== 0
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0
        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
        if (expandedRef !== "") {
            if (event.key === Qt.Key_Left || event.key === Qt.Key_Right) {
                stack.move(event.key === Qt.Key_Left ? -1 : 1)
                event.accepted = true
                return
            }
            if (enter || event.key === Qt.Key_Escape) {
                closeStack()
                event.accepted = true
                return
            }
            if (target(event.key, 0) >= 0)
                closeStack()
        }
        if (enter) {
            if (currentIndex >= 0 && hasOpenRound(currentIndex)) {
                openStack(currentIndex)
                event.accepted = true
            }
            return
        }
        if (event.key === Qt.Key_Space && ctrl) {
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
        event.accepted = true
        // With no current tile yet, a move starts at the first tile (End at the last).
        const row = currentIndex >= 0 ? to : event.key === Qt.Key_End ? count - 1 : 0
        if (ctrl && !shift)
            setCurrent(row)
        else
            selectRow(row, shift ? "range" : "only")
    }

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

    onContentYChanged: rangeLater()
    onHeightChanged: rangeLater()
    onWidthChanged: {
        rangeLater()
        if (expandedRef !== "")
            tidyTimer.restart()
    }
    onCountChanged: rangeLater()
    onTilePxChanged: {
        rangeLater()
        if (currentIndex >= 0)
            positionTimer.restart()
    }
    onModelChanged: rangeLater()
    onCurrentIndexChanged: {
        if (!_resetting)
            currentRef = refAt(currentIndex)
    }

    // The place kept across a reload, and the current tile found again by its ref.
    function restoreAfterReset() {
        _resetting = false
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
        tellRange()
    }

    // Leaves out of the selection what the list no longer holds (a trashed asset, a reload without it).
    function pruneSelection() {
        if (!model || !model.loaded)
            return
        const kept = Object.keys(_selected).filter(r => rowOf(r) >= 0)
        if (kept.length !== Object.keys(_selected).length) {
            setSelection(kept)
            selectionEdited()
        }
    }

    Connections {
        target: grid.model
        ignoreUnknownSignals: true
        function onModelAboutToBeReset() {
            grid._resetting = true
            grid._savedY = grid._fresh ? grid.originY : grid.contentY
            grid._savedRef = grid._fresh ? "" : grid.currentRef
        }
        function onModelReset() { restoreTimer.restart() }
        function onRowsRemoved() {
            tidyTimer.restart()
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
        onTriggered: if (grid.currentIndex >= 0) grid.positionViewAtIndex(grid.currentIndex, GridView.Contain)
    }
    // A row removed, or the grid's width changed: the selection pruned and the stack placed again.
    Timer {
        id: tidyTimer
        interval: 0
        onTriggered: {
            grid.pruneSelection()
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
        onWidthChanged: if (open) grid.placeStack()

        // Its own tap, which the tiles under it don't get (WithinBounds takes the press for itself).
        TapHandler {
            gesturePolicy: TapHandler.WithinBounds
            onTapped: (eventPoint, button) => {
                grid.forceActiveFocus(Qt.MouseFocusReason)
                const i = stack.indexAt(eventPoint.position.x, eventPoint.position.y)
                if (i >= 0)
                    stack.currentIndex = i
                else
                    grid.closeStack()
            }
        }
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
    // and who set the status last.
    T.ToolTip {
        id: tip
        objectName: "tileTooltip"
        parent: grid
        delay: 600
        padding: 6
        readonly property var row: grid.hoveredIndex >= 0 && grid.model ? grid.model.get(grid.hoveredIndex) : null
        readonly property Item tile: grid.hoveredIndex >= 0 ? grid.itemAtIndex(grid.hoveredIndex) : null
        visible: !!row && !!tile && grid.expandedRef === ""
        x: tile ? Math.min(grid.width - width, Math.max(0, tile.x - grid.contentX + Theme.spacing)) : 0
        y: tile ? tile.y - grid.contentY + tile.height - Theme.spacing : 0
        text: {
            if (!row)
                return ""
            const name = Core.shownText(row.name !== "" ? row.name : row.asset_id, 200)
            if (row.untrusted)
                return name + "\nInbox item (untrusted)"
            const lines = [name, row.status.replace(/_/g, " ")
                                 + (row.approved_version !== "" ? " · version " + row.approved_version : "")]
            if (row.last_change_by !== "")
                lines.push("Status set by " + Core.shownText(row.last_change_by, 80))
            return lines.join("\n")
        }
        contentItem: Text {
            text: tip.text
            textFormat: Text.PlainText
            wrapMode: Text.NoWrap
            elide: Text.ElideRight
            maximumLineCount: 3
            width: Math.min(implicitWidth, 360)
            color: Theme.text
            font.pixelSize: Theme.fontSize
        }
        background: Rectangle {
            color: Theme.surfaceRaised
            radius: Theme.radius
            border.width: 1
            border.color: Theme.textMuted
        }
    }
}
