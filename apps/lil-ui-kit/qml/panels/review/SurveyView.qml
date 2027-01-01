// Review's Survey view, "Narrow down" in the window (APP-142, APP-156; P4c-R14; Appendix J "Review"):
// the takes of the Grid's current round that aren't rejected, in the round's order, at most nine
// (APP-142), side by side.
// The set is made when Survey opens and when the Grid's current round changes; nothing fills in
// after: a cell leaves when the detail's re-read shows its take rejected (by X here, or by anything
// else) or gone, never at the key press, and the cells left are laid out again. A line above says what X
// does, and how many of the round's takes are left ("3 of 4 left"); past nine it says instead "Showing
// the first 9 of N takes." (N: the round's takes that weren't rejected when the set was made). With none
// left: "No takes are left in this view." and, quietly, "Press G for the grid."
//
// Layout by count: 1 → 1 × 1, 2 → 2 × 1, 3 or 4 → 2 × 2, 5 or 6 → 3 × 2, 7 to 9 → 3 × 3, filling the
// view. Each cell is a ZoomView at the large sizes (`quality: true`), with no zoom (`interactive:
// false`) and no tab stop, and under it the take, its flag and its rating as the Grid's cell words
// them. Survey is one tab stop, a list named "Narrow down round N" whose cells are list items named as
// the Grid's cells, the active one with ", active" after its name. Plain Left and Right move the
// active cell by one, Up and Down by a row, Home and End to the first and the last (Survey's own
// keys: it takes every navigation key, modified ones doing nothing, so the GridView's own navigation
// never moves its current item); a click makes a cell active, and a double click asks for its picture
// in the picture window (`openAsked()`). The active cell has a ring, in the focus colour while Survey
// has the keyboard and muted otherwise, as the Grid's cell.
//
// The active cell's take is the Grid's current take: a cell made active makes its take current, so
// the panel's take keys act on it with `review_view: "survey"`; when the Grid's current take moves
// to another cell's take, that cell becomes active; to a take not in the set, Survey writes the
// active cell's take back. Shift+P and Shift+X (APP-143): the panel sends the mark for the active
// take, then calls `step(1)`: the next cell of the set becomes active (the last cell stays), so the
// Grid never leaves the set and Survey never changes round by them. When the active cell leaves,
// the one that followed it becomes active, or the last; `activeGone()` says so first, unless another
// cell's take was made current meanwhile.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "TakeRoles.js" as TakeRoles

FocusScope {
    id: root

    // The ReviewPanel: its detail, grid and readTake().
    property var panel: null

    readonly property alias list: list
    property int activeIndex: -1
    readonly property var activeTake: {
        _rev
        return activeIndex >= 0 && activeIndex < cells.count
            ? {run_id: cells.get(activeIndex).run_id, take: cells.get(activeIndex).take} : null
    }
    readonly property int columns: cells.count <= 1 ? 1 : cells.count <= 4 ? 2 : 3
    // The takes the set's round has, rejected ones too.
    readonly property int roundCount: {
        _rev
        const r = panel ? panel.grid.rounds.find(x => x.run_id === _runId) : null
        return r ? r.count : 0
    }
    readonly property int rows: cells.count <= 2 ? 1 : cells.count <= 6 ? 2 : 3

    // The set's round (run id and number), and how many of its takes weren't rejected then.
    property string _runId
    property int _round: 0
    property int _total: 0
    // Bumped at each settle, so the cells read their words again.
    property int _rev: 0

    signal activeGone()
    signal openAsked()

    objectName: "surveyView"

    // Survey takes the keyboard (ReviewPanel._takeKeyboard).
    function takeKeyboard() {
        list.forceActiveFocus(Qt.OtherFocusReason)
    }

    // The cells' takes, [[run_id, take]], in order.
    function cellTakes() {
        const out = []
        for (let i = 0; i < cells.count; ++i)
            out.push([cells.get(i).run_id, cells.get(i).take])
        return out
    }

    function _indexOf(runId, take) {
        for (let i = 0; i < cells.count; ++i) {
            if (cells.get(i).run_id === runId && cells.get(i).take === take)
                return i
        }
        return -1
    }

    // The round's takes that aren't rejected, [take], in order.
    function _takesOf(runId) {
        const grid = panel.grid
        const r = grid.rounds.find(x => x.run_id === runId)
        const m = panel.detail.takes
        const out = []
        if (!r || !m)
            return out
        for (let p = 0; p < r.count; ++p) {
            const ix = m.index(r.first + p, 0)
            if (m.data(ix, TakeRoles.role("flag")) !== "reject")
                out.push(m.data(ix, TakeRoles.role("take")))
        }
        return out
    }

    // A cell made active makes its take the Grid's current take.
    function activate(i) {
        if (i < 0 || i >= cells.count)
            return
        activeIndex = i
        list.currentIndex = i
        const c = cells.get(i)
        const grid = panel.grid
        if (!(grid.currentRunId === c.run_id && grid.currentTake === c.take))
            grid.choose(c.run_id, c.take, false)
    }

    // The cell `by` on from the active one becomes active, within the set (the Shift forms, above).
    function step(by) {
        if (cells.count > 0)
            activate(Math.max(0, Math.min(cells.count - 1, activeIndex + by)))
    }

    // The set of the Grid's current round (above).
    function _makeSet() {
        const grid = panel.grid
        const r = grid.rounds.find(x => x.run_id === grid.currentRunId)
        const takes = r ? _takesOf(r.run_id) : []
        _runId = r ? r.run_id : ""
        _round = r ? r.round : 0
        _total = takes.length
        cells.clear()
        for (const t of takes.slice(0, 9))
            cells.append({run_id: _runId, take: t})
        activeIndex = cells.count > 0 ? Math.max(0, _indexOf(grid.currentRunId, grid.currentTake)) : -1
    }

    // After a re-read or a change of the Grid's current take. Deferred: a take chosen in the grid
    // changes its run and its take one after the other.
    function _settle() {
        if (!panel)
            return
        const grid = panel.grid
        if (grid.currentRunId !== "" && grid.currentRunId !== _runId) {
            _makeSet()
        } else {
            // The cells whose take is rejected or gone leave; the active one's follower takes over.
            const keep = _takesOf(_runId)
            let active = activeIndex
            let fallback = -1
            for (let i = cells.count - 1; i >= 0; --i) {
                if (keep.indexOf(cells.get(i).take) >= 0)
                    continue
                cells.remove(i)
                if (i < active)
                    --active
                else if (i === active)
                    fallback = i
            }
            if (fallback >= 0) {
                if (_indexOf(grid.currentRunId, grid.currentTake) < 0)
                    activeGone()
                active = Math.min(fallback, cells.count - 1)
            }
            activeIndex = cells.count > 0 ? Math.max(0, active) : -1
        }
        const g = _indexOf(grid.currentRunId, grid.currentTake)
        if (g >= 0)
            activeIndex = g
        else if (activeIndex >= 0)
            activate(activeIndex)
        list.currentIndex = activeIndex
        _rev++
    }

    Timer {
        id: settleLater
        interval: 0
        onTriggered: root._settle()
    }

    Connections {
        target: root.panel ? root.panel.detail : null
        function onUpdated() { settleLater.restart() }
    }

    Connections {
        target: root.panel ? root.panel.grid : null
        function onCurrentRunIdChanged() { settleLater.restart() }
        function onCurrentTakeChanged() { settleLater.restart() }
        function onRoundsChanged() { settleLater.restart() }
    }

    Component.onCompleted: {
        if (!panel)
            return
        _makeSet()
        _settle()
    }

    ListModel { id: cells }

    DoubleClick { id: clicks }

    Item {
        id: top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        height: visible ? Theme.fontSize + 8 : 0
        visible: cells.count > 0 || root._total > 9

        LineText {
            objectName: "surveyLine"
            anchors.left: parent.left
            anchors.right: left.left
            anchors.rightMargin: Theme.spacing
            text: root._total > 9 ? "Showing the first 9 of " + root._total + " takes."
                                  : "Press X to take a picture away. The others get larger."
        }

        LineText {
            id: left
            objectName: "surveyLeft"
            anchors.right: parent.right
            visible: root._total <= 9
            text: visible ? cells.count + " of " + root.roundCount + " left" : ""
        }
    }

    component LineText: Text {
        height: parent.height
        textFormat: Text.PlainText
        elide: Text.ElideRight
        verticalAlignment: Text.AlignVCenter
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    GridView {
        id: list
        objectName: "surveyList"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: top.bottom
        anchors.bottom: parent.bottom
        focus: true
        activeFocusOnTab: true
        interactive: false
        // On, so the walk takes the cells as the list's rows; every navigation key is Survey's own
        // (below), so the GridView's own navigation never moves `currentIndex`.
        keyNavigationEnabled: true
        clip: true
        model: cells
        cellWidth: width / root.columns
        cellHeight: height / root.rows
        highlightFollowsCurrentItem: false

        Accessible.role: Accessible.List
        Accessible.name: "Narrow down round " + root._round

        Keys.onPressed: event => {
            const navigation = [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down, Qt.Key_Home, Qt.Key_End,
                                Qt.Key_PageUp, Qt.Key_PageDown].indexOf(event.key) >= 0
            if ((event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) !== 0) {
                // A modified navigation key moves nothing (no review key uses one).
                if (navigation)
                    event.accepted = true
                return
            }
            const n = cells.count
            const i = root.activeIndex
            const cols = root.columns
            let to = -1
            switch (event.key) {
            case Qt.Key_Left: to = i - 1; break
            case Qt.Key_Right: to = i + 1; break
            case Qt.Key_Up: to = i - cols; break
            case Qt.Key_Down: to = i + cols; break
            case Qt.Key_Home: to = 0; break
            case Qt.Key_End: to = n - 1; break
            case Qt.Key_PageUp:
            case Qt.Key_PageDown: break
            default: return
            }
            event.accepted = true
            if (n > 0 && to >= 0 && to < n)
                root.activate(to)
        }

        delegate: Item {
            id: cell

            required property int index
            required property string run_id
            required property int take

            readonly property var info: { root._rev; return root.panel ? root.panel.readTake(run_id, take) : null }
            readonly property string flag: info ? info.flag : ""
            readonly property int rating: info ? info.rating : 0
            readonly property bool active: index === root.activeIndex
            readonly property int labelHeight: Theme.fontSize + 8

            objectName: "surveyCell"
            width: list.cellWidth
            height: list.cellHeight

            Accessible.role: Accessible.ListItem
            Accessible.name: "Round " + root._round + ", take " + take + ", "
                             + (flag === "pick" ? "picked" : flag === "reject" ? "rejected" : "not flagged") + ", "
                             + (rating > 0 ? "rated " + rating + " of 5" : "not rated") + (active ? ", active" : "")

            TapHandler {
                onTapped: eventPoint => {
                    root.activate(cell.index)
                    list.forceActiveFocus(Qt.MouseFocusReason)
                    if (clicks.tapped(eventPoint.scenePosition, cell.run_id + "#" + cell.take))
                        root.openAsked()
                }
            }

            Rectangle {
                objectName: "surveyActiveRing"
                anchors.fill: picture
                anchors.margins: -3
                visible: cell.active
                color: "transparent"
                border.color: list.activeFocus ? Theme.focus : Theme.textMuted
                border.width: Theme.focusWidth
                radius: Theme.radius
            }

            ZoomView {
                id: picture
                objectName: "surveyPicture"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.bottom: label.top
                anchors.margins: Theme.spacing / 2 + 2
                quality: true
                interactive: false
                activeFocusOnTab: false
                path: cell.info ? cell.info.path : ""
                name: cell.info ? Core.shownText(cell.info.file, 200) : ""
                mediaKind: cell.info ? cell.info.media_kind : "other"
            }

            LBadge {
                objectName: "surveyFlag"
                // On the picture's corner, as in the Grid's cell.
                x: picture.x + Math.max(0, picture.pictureRect.x) + 4
                y: picture.y + Math.max(0, picture.pictureRect.y) + 4
                visible: cell.flag === "pick" || cell.flag === "reject"
                text: cell.flag === "pick" ? "Pick" : "Reject"
                kind: cell.flag === "pick" ? "ok" : "danger"
            }

            Text {
                id: label
                objectName: "surveyLabel"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.leftMargin: Theme.spacing / 2 + 2
                height: cell.labelHeight
                text: "Take " + cell.take + (cell.rating > 0 ? "  " + "★★★★★".slice(0, Math.min(5, cell.rating)) : "")
                textFormat: Text.PlainText
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
                color: cell.active ? Theme.text : Theme.textMuted
                font.pixelSize: Theme.fontSize
            }
        }
    }

    Column {
        anchors.centerIn: list
        width: Math.min(list.width - 2 * Theme.spacing, 480)
        spacing: Theme.spacing / 2
        visible: cells.count === 0

        Text {
            objectName: "surveyEmpty"
            width: parent.width
            text: "No takes are left in this view."
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
            color: Theme.text
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            objectName: "surveyEmptyHint"
            width: parent.width
            text: "Press G for the grid."
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }
}
