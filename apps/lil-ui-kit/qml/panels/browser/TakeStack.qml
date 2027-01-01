// A tile's stack (APP-147): the asset's latest open round, its takes in a strip laid over the
// tile's row, starting at the tile (APP-163: a candidate is a take, grouped by round). AssetGrid
// places it, opens it (Return, or the tile's stack button) and closes it; Left and Right move
// between its takes while it is open, so a later task's culling keys have a current take.
//
// The takes are read through the panel's one AssetDetail (`detail`), which follows the expanded
// asset only while the stack is open (or quick look shows); no tile has one of its own. The round
// shown is the highest round number with `open` takes (P4c-R24 numbers every run by `created`, so
// the latest open round is the newest run still open). The strip is the `takes` model itself, so a
// take's thumbnail and flag follow the detail as it changes; rows of other rounds take no room.
//
// It is never wider than the grid (`maxWidth`): it stays one row, the round label at its left, and
// when the takes don't fit they scroll sideways inside it (the wheel, a drag), the current take
// kept in view as Left and Right move it. It shows the detail's takes only while the detail is
// its own asset's (`detail.assetRef`, by asset); while the detail follows another, it is reading.
//
// It is a row of the grid for the accessibility walk (role Row, named "Takes of <name>, round N"),
// so the grid stays one tab stop; each take is a static item named "Take N" with its flag. A read
// that failed says so with "Try again" (AssetDetail.reload()). A click on a take says
// `takeTapped(index, at, modifiers)`: its place in `takes`, and where in the window. `currentGone()`: a
// re-read no longer has the current take (it says so before another is current); a new round's take of
// the same number is another one.
import QtQuick
import Lilith.Core
import Lilith.UiKit

Rectangle {
    id: root

    // The panel's AssetDetail, following the expanded asset.
    property var detail: null
    // The expanded asset's ref and its name as shown; "" when closed.
    property string assetRef
    property string shownName
    property int tilePx: 160
    property real cellWidth: tilePx + 2 * Theme.spacing
    property real cellHeight: tilePx + 60
    // The widest it may be: the grid's width.
    property real maxWidth: Infinity
    // Nothing is scrolled while it is set (the grid's first click); then the current take is, unless the
    // user scrolled the takes meanwhile.
    property bool still: false
    property bool _scrolled: false

    signal takeTapped(int index, point at, int modifiers)
    signal currentGone()

    readonly property bool open: assetRef !== ""
    // The detail follows this stack's asset (whatever version its ref names).
    readonly property bool detailIsMine: !!detail && open && assetKey(detail.assetRef) === assetKey(assetRef)
    // The latest open round: its number (0 when the asset has none, or isn't read yet), and its
    // takes in order: [{row, take, run_id, file, flag}].
    property int round: 0
    property var takes: []
    readonly property int takeCount: takes.length
    // The current take's place in `takes` (-1 for none), and what it names.
    property int currentIndex: -1
    readonly property var current: currentIndex >= 0 && currentIndex < takes.length ? takes[currentIndex] : null
    readonly property int currentTake: current ? current.take : 0
    readonly property string currentRunId: current ? current.run_id : ""
    readonly property string currentFile: current ? current.file : ""
    // The current take's item (objectName "take<N>"), or null.
    readonly property Item currentItem: current ? itemForTake(current.take) : null

    readonly property bool ready: detailIsMine && detail.loaded && !detail.gone && round > 0
    readonly property string stateText: !detail || !open ? ""
        : !detailIsMine ? "Reading the takes…"
        : detail.error && !detail.loaded ? "The takes couldn't be read: " + Core.shownText(String(detail.error.message || detail.error.code || ""), 200)
        : !detail.loaded ? "Reading the takes…"
        : detail.gone ? "This asset is gone."
        : round === 0 ? "No round is open."
        : ""

    // A ref's asset: the ref without its version.
    function assetKey(ref) {
        return String(ref || "").replace(/@.*$/, "")
    }

    // Moves the current take by `by` (Left -1, Right +1), staying in the round.
    function move(by) {
        if (takes.length === 0)
            return
        currentIndex = Math.max(0, Math.min(takes.length - 1, (currentIndex < 0 ? 0 : currentIndex) + by))
    }

    function itemForTake(take) {
        for (let i = 0; i < strip.children.length; ++i) {
            const c = strip.children[i]
            if (c.objectName === "take" + take)
                return c
        }
        return null
    }

    // The take under a point given in this item's coordinates, as its place in `takes`, or -1.
    function indexAt(x, y) {
        const p = mapToItem(strip, x, y)
        const c = strip.childAt(p.x, p.y)
        if (!c || c.takeNumber === undefined)
            return -1
        return takes.findIndex(t => t.take === c.takeNumber)
    }

    // Scrolls the takes so the current one is in view.
    function showCurrent() {
        if (still)
            return
        const t = currentIndex >= 0 && currentIndex < takes.length ? takes[currentIndex] : null
        const item = t ? itemForTake(t.take) : null
        if (!item)
            return
        const left = strip.x + item.x - 3
        const right = strip.x + item.x + item.width + 3
        if (left < takeFlick.contentX)
            takeFlick.contentX = Math.max(0, left)
        else if (right > takeFlick.contentX + takeFlick.width)
            takeFlick.contentX = Math.max(0, Math.min(takeFlick.contentWidth - takeFlick.width, right - takeFlick.width))
    }

    // The round and its takes, read again from the detail's takes.
    function refresh() {
        const model = detailIsMine ? detail.takes : null
        const n = model && open ? model.rowCount() : 0
        let latest = 0
        for (let i = 0; i < n; ++i) {
            const r = model.get(i)
            if (r.open && r.round > latest)
                latest = r.round
        }
        const list = []
        let first = -1, last = -1
        for (let i = 0; i < n && latest > 0; ++i) {
            const r = model.get(i)
            if (r.round !== latest)
                continue
            if (first < 0)
                first = i
            last = i
            list.push({row: i, take: r.take, run_id: r.run_id, file: r.file, flag: r.flag})
        }
        const was = current
        if (was && detailIsMine && detail.loaded && !list.some(t => t.run_id === was.run_id && t.take === was.take))
            currentGone()
        const keep = was ? was.take : 0
        round = latest
        takes = list
        const at = list.findIndex(t => t.take === keep)
        currentIndex = list.length === 0 ? -1 : at >= 0 ? at : 0
        // The strip's places now, not at the next polish: itemForTake and indexAt read them.
        strip.forceLayout()
        showCurrent()
        if (model && first >= 0)
            model.visibleRange(first, last, tilePx, Math.max(100, Math.min(400, Math.round(Screen.devicePixelRatio * 100))))
    }

    onAssetRefChanged: {
        currentIndex = -1
        takeFlick.contentX = 0
        refresh()
    }
    onDetailIsMineChanged: refresh()
    onTilePxChanged: refresh()
    onCurrentIndexChanged: showCurrent()
    onWidthChanged: showCurrent()
    onStillChanged: {
        if (still)
            _scrolled = false
        else if (!_scrolled)
            showCurrent()
    }

    Connections {
        target: root.detail
        function onUpdated() { root.refresh() }
    }

    visible: open
    width: Math.min(maxWidth, ready ? takeFlick.x + takeFlick.contentWidth + Theme.spacing - 3 : Math.max(cellWidth, 260))
    height: cellHeight
    radius: Theme.radius
    color: Theme.surface
    border.width: 1
    border.color: Theme.accent
    z: 10

    Accessible.role: Accessible.Row
    Accessible.name: "Takes of " + shownName + (round > 0 ? ", round " + round : "")
                     + (current ? ", take " + current.take + " is current" : "")

    Text {
        id: roundLabel
        objectName: "roundLabel"
        x: Theme.spacing
        y: Theme.spacing
        width: Math.min(root.tilePx, 72)
        height: root.tilePx
        visible: root.ready
        text: "▼ Round " + root.round
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        verticalAlignment: Text.AlignVCenter
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }

    // The takes, scrolled sideways when they don't fit (3 px of room around them for the ring).
    Flickable {
        id: takeFlick
        objectName: "takeFlick"
        x: roundLabel.x + roundLabel.width + Theme.spacing - 3
        y: Theme.spacing - 3
        width: Math.max(0, root.width - x - Theme.spacing + 3)
        height: strip.height + 6
        contentWidth: strip.implicitWidth + 6
        contentHeight: height
        visible: root.ready
        clip: true
        flickableDirection: Flickable.HorizontalFlick
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentWidth > width
        onContentXChanged: if (root.still) root._scrolled = true

        // The wheel, either way, scrolls the takes (and not the grid under them).
        WheelHandler {
            enabled: takeFlick.interactive
            onWheel: event => {
                const d = event.angleDelta.x !== 0 ? event.angleDelta.x : event.angleDelta.y
                const step = (root.tilePx + Theme.spacing) / 2
                takeFlick.contentX = Math.max(0, Math.min(takeFlick.contentWidth - takeFlick.width,
                                                          takeFlick.contentX - d / 120 * step))
            }
        }

        Row {
            id: strip
            objectName: "takeStrip"
            x: 3
            y: 3
            spacing: Theme.spacing

            Repeater {
                model: root.detailIsMine ? root.detail.takes : null
                delegate: Item {
                    id: takeItem
                    required property int index
                    required property int round
                    required property int take
                    required property string file
                    required property string flag
                    required property int rating
                    required property var thumb

                    readonly property bool inRound: round === root.round
                    readonly property bool isCurrent: inRound && !!root.current && root.current.take === take
                    // Read by indexAt (only the round's take items have it).
                    readonly property var takeNumber: inRound ? take : undefined

                    objectName: inRound ? "take" + take : ""
                    visible: inRound
                    width: inRound ? root.tilePx : 0
                    height: root.tilePx + 2 * Theme.fontSize + 6

                    // A click makes it current; it takes the press, so nothing under the stack gets it.
                    TapHandler {
                        gesturePolicy: TapHandler.WithinBounds
                        onTapped: eventPoint => root.takeTapped(root.takes.findIndex(t => t.take === takeItem.take),
                                                                eventPoint.scenePosition, point.modifiers)
                    }

                    Accessible.role: Accessible.StaticText
                    Accessible.name: "Take " + take + (flag === "pick" ? ", picked" : flag === "reject" ? ", rejected" : "")
                                     + (rating > 0 ? ", rated " + rating + " of 5" : "")

                    Rectangle {
                        id: pictureFrame
                        width: root.tilePx
                        height: root.tilePx
                        radius: Theme.radius
                        color: Theme.surfaceRaised
                        opacity: takeItem.flag === "reject" ? 0.5 : 1

                        ThumbImage {
                            anchors.fill: parent
                            path: takeItem.file
                            thumb: takeItem.thumb
                            tier: root.tilePx
                        }

                        LBadge {
                            objectName: "takeFlag"
                            x: 4
                            y: 4
                            visible: takeItem.flag === "pick" || takeItem.flag === "reject"
                            text: takeItem.flag
                            kind: takeItem.flag === "pick" ? "ok" : "danger"
                        }
                    }

                    Rectangle {
                        objectName: "currentTakeRing"
                        x: -3
                        y: -3
                        width: root.tilePx + 6
                        height: root.tilePx + 6
                        radius: Theme.radius + 2
                        color: "transparent"
                        visible: takeItem.isCurrent
                        border.width: Theme.focusWidth
                        border.color: Theme.focus
                    }

                    Text {
                        y: root.tilePx + 3
                        width: root.tilePx
                        text: "Take " + takeItem.take
                              + (takeItem.rating > 0 ? "  " + "★★★★★".slice(0, Math.min(5, takeItem.rating)) : "")
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: Theme.text
                        font.pixelSize: Theme.fontSize
                    }
                }
            }
        }
    }

    // Reading, failed, gone, or no round open: in words.
    Column {
        x: Theme.spacing
        y: Theme.spacing
        width: root.width - 2 * Theme.spacing
        spacing: Theme.spacing / 2
        visible: root.stateText !== ""

        Text {
            objectName: "stackState"
            width: parent.width
            text: root.stateText
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 3
            elide: Text.ElideRight
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
        }

        LButton {
            objectName: "stackTryAgain"
            visible: root.detailIsMine && !!root.detail.error && !root.detail.loaded
            text: "Try again"
            onClicked: root.detail.reload()
        }
    }
}
