// Review's Grid view (APP-112, APP-161, APP-163; P4c-R24; Appendix J "Review"): the shown asset's
// open rounds, oldest first (the `takes` model's order: by round number, then take), each under a
// heading "Round 2 · 4 takes" and its takes in a grid of TakeCells. A closed or trashed round has
// no cells. It reads AssetDetail's `takes` model (`detail.takes`) and copies none of its rows: each
// round's cells are that model through a filter on the round's run (a SortFilterProxyModel), so a
// take's flag, rating, QA and thumbnail follow the detail as it changes. What it keeps of its own is
// one entry per open round, `rounds` ([{round, run_id, first, count}]: `first` the round's first row
// in `takes`), and apart from it `picks` ({run_id: [take]}, each round's takes flagged pick,
// ascending), both read again on the detail's `updated()` from the roles they need (TakeRoles.js;
// through `data()`, never `get()`, which would read `thumb` and ask for thumbnails), each given anew
// only when it differs. The ListView's model is a ListModel of `{round, run_id}` changed in place
// (a round added, removed or renumbered is one insert, remove or set), so a flag, a rating or a
// pick keeps every round's delegate, every cell and the scroll, and a take or a round added keeps
// the rounds' delegates and the scroll (the cells are made again then: the bridge resets the whole
// `takes` model when its row count changes). The view moves only when the current take was in view
// and would leave it, or when it vanished.
//
// One take is current (`currentRunId`, `currentTake`); there is no selection of several takes
// (the takes chosen are those flagged pick). The grid is one tab stop (a ListView of rounds, role
// Table); Left and Right move to the previous and next take, across a round's end; Up and Down move
// a line, into the round before or after at the same column (or its last take); Home and End go to
// the first and the last take; a click makes a cell current. The current take is kept through a
// re-read by its run and number; when it has gone, the take at the place it had in the order (kept
// as `currentPlace`, never worked out again from old offsets against new rows; the last when there
// are fewer) is current; with no open round there is none. The current cell is scrolled into view; after a
// click only once a second one can no longer follow, so that it lands on the same cell, and not at all
// when the user scrolls before that.
//
// `currentGone()`: a re-read no longer has the current take (it says so before another is current).
// `openAsked()`: the current take should open in the picture window: a double click on its cell, Enter,
// or the button on its picture (WindowButton).
// `currentQaText` is the current take's QA checks ("seams: fail; size: pass", plain; the first 50,
// then "and N more"), for the panel's QA line.
//
// Thumbnails (P4c-R14): a cell shows the tier nearest above its picture's size (`tier`); only the
// cells in view ask, through `detail.takes.visibleRange(first, last, tier, scalePct)` over the rows
// whose lines intersect the view (rows of the closed rounds between have no cell, so they ask
// nothing).
import QtQuick
import QtQml.Models
import Lilith.Core
import Lilith.UiKit
import "TakeRoles.js" as TakeRoles
import "RunRows.js" as RunRows

ListView {
    id: root

    // The panel's AssetDetail.
    property var detail: null
    // The picture's side in a cell, and the thumbnail tier it shows: the tier nearest above it.
    property int picturePx: 160
    readonly property int tier: Theme.tileSizes.find(t => t >= picturePx) || Theme.tileSizes[Theme.tileSizes.length - 1]
    readonly property int scalePct: Math.max(100, Math.min(400, Math.round(Screen.devicePixelRatio * 100)))
    readonly property int cellWidth: picturePx
    // A cell: the picture, the take's line, two lines of QA chips.
    readonly property int chipsHeight: 2 * (Theme.fontSize + 6) + 4
    readonly property int cellHeight: picturePx + Theme.fontSize + 8 + chipsHeight
    readonly property int gap: Theme.spacing * 2
    readonly property int columns: Math.max(1, Math.floor((width - 2 * Theme.spacing + gap) / (cellWidth + gap)))

    // The open rounds and their picks (above), and the current take and its place in the order.
    property var rounds: []
    property var picks: ({})
    property string currentRunId
    property int currentTake: 0
    property int currentPlace: -1
    // The current take's QA checks, "seams: fail; size: pass"; "" for none.
    property string currentQaText
    readonly property int currentRound: {
        const r = rounds.find(x => x.run_id === currentRunId)
        return r ? r.round : 0
    }
    readonly property int takeCount: rounds.reduce((n, r) => n + r.count, 0)

    signal currentGone()
    signal openAsked()

    // AssetDetail's `takes` roles (TakeRoles.js).
    readonly property int _runIdRole: TakeRoles.role("run_id")
    readonly property int _roundRole: TakeRoles.role("round")
    readonly property int _openRole: TakeRoles.role("open")
    readonly property int _takeRole: TakeRoles.role("take")
    readonly property int _flagRole: TakeRoles.role("flag")
    readonly property int _qaRole: TakeRoles.role("qa")

    objectName: "roundGrid"
    model: roundModel
    // No round is the ListView's own current item: the current take is the grid's (above).
    currentIndex: -1
    clip: true
    spacing: Theme.spacing
    focus: true
    activeFocusOnTab: true
    boundsBehavior: Flickable.StopAtBounds
    leftMargin: Theme.spacing
    rightMargin: Theme.spacing
    topMargin: Theme.spacing
    bottomMargin: Theme.spacing

    Accessible.role: Accessible.Table
    Accessible.name: "Takes" + (currentTake > 0 ? ", round " + currentRound + ", take " + currentTake + " is current" : "")

    Connections {
        target: root.detail
        function onUpdated() { root.refresh() }
    }

    onWidthChanged: Qt.callLater(showCurrent)
    onPicturePxChanged: Qt.callLater(_resized)
    onContentYChanged: {
        Qt.callLater(updateRange)
        // The user scrolls (the wheel, a drag): what the click waits to show isn't scrolled back to.
        if (moving)
            showLater.stop()
    }
    onHeightChanged: Qt.callLater(updateRange)
    onColumnsChanged: Qt.callLater(updateRange)
    onCountChanged: Qt.callLater(updateRange)
    onContentHeightChanged: Qt.callLater(updateRange)

    Keys.onPressed: event => {
        const plain = (event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) === 0
        if (!plain)
            return
        switch (event.key) {
        case Qt.Key_Left: move(-1); break
        case Qt.Key_Right: move(1); break
        case Qt.Key_Up: moveLine(-1); break
        case Qt.Key_Down: moveLine(1); break
        case Qt.Key_Home: toFlat(0); break
        case Qt.Key_End: toFlat(takeCount - 1); break
        case Qt.Key_Return:
        case Qt.Key_Enter:
            if (currentTake > 0 && !event.isAutoRepeat)
                openAsked()
            break
        default: return
        }
        event.accepted = true
    }

    // ---- the rounds ---------------------------------------------------------------------------

    // The ListView's rounds, `{round, run_id}`, in `rounds`' order (RunRows.sync).
    ListModel { id: roundModel }

    // The current cell is made and meets the view.
    function _currentInView() {
        const cell = cellOf(currentRunId, currentTake)
        if (!cell)
            return false
        const y = cell.mapToItem(contentItem, 0, 0).y
        return y + cell.height > contentY && y < contentY + height
    }

    // The open rounds and picks read again from the detail's takes; the current take kept (above).
    function refresh() {
        const wasInView = _currentInView()
        const m = detail ? detail.takes : null
        const n = m ? m.rowCount() : 0
        const list = []
        const picked = {}
        let held = currentTake === 0
        let cur = null
        for (let i = 0; i < n; ++i) {
            const ix = m.index(i, 0)
            if (!m.data(ix, _openRole)) {
                cur = null
                continue
            }
            const round = m.data(ix, _roundRole)
            if (!cur || cur.round !== round) {
                cur = {round: round, run_id: String(m.data(ix, _runIdRole)), first: i, count: 0}
                list.push(cur)
                picked[cur.run_id] = []
            }
            cur.count++
            held = held || (cur.run_id === currentRunId && m.data(ix, _takeRole) === currentTake)
            if (m.data(ix, _flagRole) === "pick")
                picked[cur.run_id].push(m.data(ix, _takeRole))
        }
        for (const id in picked)
            picked[id].sort((a, b) => a - b)
        if (!held)
            currentGone()
        if (JSON.stringify(picked) !== JSON.stringify(picks))
            picks = picked
        if (JSON.stringify(list) !== JSON.stringify(rounds)) {
            rounds = list
            RunRows.sync(roundModel, list)
            // The rounds' delegates made now, as a new model would make them.
            forceLayout()
        }
        const place = flatOf(currentRunId, currentTake)
        const vanished = place < 0
        if (vanished)
            toFlat(takeCount === 0 ? -1 : Math.min(Math.max(currentPlace, 0), takeCount - 1), true)
        else
            currentPlace = place
        readCurrentQa()
        // The view moves only for a current take that vanished, or was in view and would leave it.
        if (vanished)
            Qt.callLater(showCurrent)
        else if (wasInView)
            Qt.callLater(() => {
                forceLayout()
                if (!root._currentInView())
                    root.showCurrent()
            })
        Qt.callLater(updateRange)
    }

    // `currentQaText` from the current take's row.
    function readCurrentQa() {
        const f = flatOf(currentRunId, currentTake)
        const at = f >= 0 ? placeOf(f) : null
        const q = at ? detail.takes.data(detail.takes.index(rounds[at.index].first + at.pos, 0), _qaRole) : null
        // The first 50 checks, then how many more (as QaChips.allText).
        const keys = q && typeof q === "object" ? Object.keys(q) : []
        currentQaText = keys.slice(0, 50).map(k => Core.shownText(String(k), 80) + ": "
                                          + Core.shownText(typeof q[k] === "string" ? q[k] : JSON.stringify(q[k]), 80)).join("; ")
                        + (keys.length > 50 ? "; and " + (keys.length - 50) + " more" : "")
    }

    // The take at `row` of `takes`.
    function takeAt(row) {
        const m = detail.takes
        return m.data(m.index(row, 0), _takeRole)
    }

    // The place of run `runId`'s take `take` in the order of the open rounds' takes, or -1.
    function flatOf(runId, take) {
        if (!detail || take <= 0)
            return -1
        let before = 0
        for (const r of rounds) {
            if (r.run_id === runId) {
                for (let p = 0; p < r.count; ++p) {
                    if (takeAt(r.first + p) === take)
                        return before + p
                }
                return -1
            }
            before += r.count
        }
        return -1
    }

    // {index, pos}: the round of place `f` in the order, and the take's place in it.
    function placeOf(f) {
        let before = 0
        for (let i = 0; i < rounds.length; ++i) {
            if (f < before + rounds[i].count)
                return {index: i, pos: f - before}
            before += rounds[i].count
        }
        return null
    }

    // The take at place `f` (clamped) is current; -1 for none. `quiet`: not scrolled to.
    function toFlat(f, quiet) {
        const at = f >= 0 && takeCount > 0 ? placeOf(Math.max(0, Math.min(takeCount - 1, f))) : null
        if (!at) {
            currentRunId = ""
            currentTake = 0
            currentPlace = -1
            currentQaText = ""
            return
        }
        const r = rounds[at.index]
        currentRunId = r.run_id
        currentTake = takeAt(r.first + at.pos)
        currentPlace = Math.max(0, Math.min(takeCount - 1, f))
        readCurrentQa()
        if (!quiet)
            showCurrent()
    }

    // Makes run `runId`'s take `take` current; with `focus` the grid takes the keyboard (a click).
    // `quiet`: not scrolled to.
    function choose(runId, take, focus, quiet) {
        if (flatOf(runId, take) < 0)
            return
        currentRunId = runId
        currentTake = take
        currentPlace = flatOf(runId, take)
        readCurrentQa()
        if (focus)
            forceActiveFocus(Qt.MouseFocusReason)
        if (!quiet)
            showCurrent()
    }

    DoubleClick { id: clicks }

    Timer {
        id: showLater
        interval: Qt.styleHints.mouseDoubleClickInterval
        onTriggered: root.showCurrent()
    }

    // A click on a take's cell, at `at` in the window (above).
    function cellTapped(runId, take, at) {
        choose(runId, take, true, true)
        if (clicks.tapped(at, runId + "#" + take)) {
            showLater.stop()
            openAsked()
        } else {
            showLater.restart()
        }
    }

    // The button on a take's picture.
    function openTake(runId, take) {
        choose(runId, take, true, true)
        openAsked()
    }

    // Round `runId` from its heading on, with its first take current; false when it isn't open here.
    function showRun(runId) {
        const i = rounds.findIndex(r => r.run_id === runId)
        if (i < 0)
            return false
        choose(runId, takeAt(rounds[i].first), false)
        positionViewAtIndex(i, ListView.Beginning)
        return true
    }

    // The next (1) or previous (-1) take, across a round's end; the first and the last stay.
    function move(by) {
        if (takeCount === 0)
            return
        const f = flatOf(currentRunId, currentTake)
        toFlat(f < 0 ? 0 : Math.max(0, f + by))
    }

    // A line down (1) or up (-1), into the round after or before at the same column.
    function moveLine(by) {
        const f = flatOf(currentRunId, currentTake)
        const at = f >= 0 ? placeOf(f) : null
        if (!at) {
            toFlat(0)
            return
        }
        const cols = columns
        let i = at.index
        let pos = at.pos
        const count = rounds[i].count
        const line = Math.floor(pos / cols)
        const lastLine = Math.floor((count - 1) / cols)
        if (by > 0) {
            if (line < lastLine) {
                pos = Math.min(pos + cols, count - 1)
            } else if (i + 1 < rounds.length) {
                ++i
                pos = Math.min(pos % cols, rounds[i].count - 1)
            }
        } else {
            if (line > 0) {
                pos -= cols
            } else if (i > 0) {
                --i
                const c = rounds[i].count
                pos = Math.min(Math.floor((c - 1) / cols) * cols + pos % cols, c - 1)
            }
        }
        let start = 0
        for (let k = 0; k < i; ++k)
            start += rounds[k].count
        toFlat(start + pos)
    }

    // The cell of run `runId`'s take `take`, when it is made; null otherwise.
    function cellOf(runId, take) {
        const i = rounds.findIndex(r => r.run_id === runId)
        const item = i >= 0 ? itemAtIndex(i) : null
        return item ? item.cellOf(take) : null
    }

    // Other pictures' size: the rounds laid out anew, and the current take still in view.
    function _resized() {
        for (let i = 0; i < rounds.length; ++i) {
            const item = itemAtIndex(i)
            if (item)
                item.layOut()
        }
        forceLayout()
        showCurrent()
    }

    // The current cell scrolled into view; its top, when it is taller than the view.
    function showCurrent() {
        const f = flatOf(currentRunId, currentTake)
        const at = f >= 0 ? placeOf(f) : null
        if (!at)
            return
        let item = itemAtIndex(at.index)
        if (!item) {
            positionViewAtIndex(at.index, ListView.Beginning)
            forceLayout()
            item = itemAtIndex(at.index)
        }
        if (!item)
            return
        const top = item.y + item.cellsTop + Math.floor(at.pos / columns) * (cellHeight + gap) - 3
        const bottom = top + cellHeight + 6
        if (top < contentY)
            contentY = top
        else if (bottom > contentY + height)
            contentY = Math.min(top, bottom - height)
        Qt.callLater(updateRange)
    }

    // The rows of `takes` whose cells are in view ask for their thumbnails.
    function updateRange() {
        if (!detail)
            return
        // The rounds in view are made now, not at the next polish.
        forceLayout()
        let lo = -1
        let hi = -1
        const viewTop = contentY
        const viewBottom = contentY + height
        const pitch = cellHeight + gap
        for (let i = 0; i < rounds.length; ++i) {
            const item = itemAtIndex(i)
            if (!item)
                continue
            const r = rounds[i]
            const lines = Math.ceil(r.count / columns)
            const gridTop = item.y + item.cellsTop
            if (gridTop + lines * pitch - gap <= viewTop || gridTop >= viewBottom)
                continue
            const first = Math.max(0, Math.min(lines - 1, Math.floor((viewTop - gridTop) / pitch)))
            const last = Math.max(0, Math.min(lines - 1, Math.floor((viewBottom - 1 - gridTop) / pitch)))
            const a = r.first + first * columns
            const b = r.first + Math.min(r.count - 1, last * columns + columns - 1)
            lo = lo < 0 ? a : Math.min(lo, a)
            hi = Math.max(hi, b)
        }
        detail.takes.visibleRange(Math.max(0, lo), hi, tier, scalePct)
    }

    // ---- a round ------------------------------------------------------------------------------

    delegate: Item {
        id: roundItem

        required property int round
        required property string run_id
        required property int index
        // This round's entry in `rounds` ({round, run_id, first, count}).
        readonly property var entry: root.rounds.find(r => r.run_id === run_id) || ({count: 0})

        // Where the cells start, under the heading.
        readonly property real cellsTop: cellsGrid.y

        // The cell of take `take`, or null.
        function cellOf(take) {
            for (let i = 0; i < cellsGrid.children.length; ++i) {
                const c = cellsGrid.children[i]
                if (c.objectName === "takeCell" && c.take === take)
                    return c
            }
            return null
        }

        // The cells placed now, not at the next polish.
        function layOut() {
            cellsGrid.forceLayout()
        }

        objectName: "round_" + round
        width: ListView.view.width - ListView.view.leftMargin - ListView.view.rightMargin
        height: cellsGrid.y + cellsGrid.height + Theme.spacing

        Accessible.role: Accessible.Row
        Accessible.name: heading.text

        Text {
            id: heading
            objectName: "roundHeading"
            width: parent.width
            text: "Round " + roundItem.round + " · " + roundItem.entry.count
                  + (roundItem.entry.count === 1 ? " take" : " takes")
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            font.bold: true
        }

        Grid {
            id: cellsGrid
            y: heading.height + Theme.spacing
            columns: root.columns
            columnSpacing: root.gap
            rowSpacing: root.gap

            Repeater {
                model: SortFilterProxyModel {
                    model: root.detail ? root.detail.takes : null
                    filters: [
                        ValueFilter {
                            roleName: "run_id"
                            value: roundItem.run_id
                        }
                    ]
                }
                delegate: TakeCell {
                    grid: root
                    picturePx: root.picturePx
                    tier: root.tier
                    chipsHeight: root.chipsHeight
                }
            }
        }
    }
}
