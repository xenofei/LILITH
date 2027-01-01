// Review's Compare view (APP-141, APP-113, APP-156; OD-16; P4c-R14; Appendix J "Review"): two
// pictures, slot A (left, or top when stacked) and slot B, each a ZoomView that is one tab stop,
// always at the large sizes (`quality: true`, whatever the Speed / Quality setting).
//
// Of takes (`versions` null): A and B draw from every take of every open round, in the Grid's order
// (rejected takes too, shown as such). A opens with the Grid's current take, B with the next one
// (wrapping); with one take in all, B shows "There is no other take to compare." and Next take and
// Swap are off. The active side is the slot whose picture last had the keyboard (A at open): when a
// side becomes active its take becomes the Grid's current take, so the panel's take keys (P, X, U,
// Shift+P, Shift+X, 0 to 5) act on it with `review_view: "compare"`; Compare sends no mark itself.
// When the Grid's current take changes to the other slot's take, that side becomes active (and takes
// the keyboard when the other picture had it); to a take in neither slot, Compare writes the active
// side's take back, once. A slot whose take is gone at a re-read takes the next take in the order
// (wrapping) that isn't the other slot's, or none.
//
// Of two sealed versions (`versions` [a, b], the panel's versions mode): A shows version a, B version
// b, each its row's `display_path` in the detail's versions model, of the asset's display media kind
// (the detail summary's; the rows carry none); "Version 1.2.0" above each.
// "Read-only" shows in the row, Next version replaces Next take, and the Grid's current take is never
// touched. A version not in the model: "Version X isn't in this asset."; one with no display file:
// "No picture is recorded for version X." (a cloud-only file is the ZoomView's icon).
//
// The row: "Side by side" / "Stacked" (the panel's `compareStacked`), "Link zoom" (the panel's
// `compareLinked`: B follows A, the ZoomView's own `follows`), Swap, Next take (Next version), Fit and
// 100% (on the active side; linked, the other follows). Next take puts the next take of the order
// into B, skipping A's and wrapping; plain Right does the same, plain Left goes back; while it is off
// it says why ("No other take to show.") as its description and tooltip. Swap exchanges the two
// slots' contents; each picture keeps its own view (kept before the swap and set again with setView
// once the picture is ready, unless that slot's take changes first; linked, A keeps the one view and
// B follows it); the active side stays the same side, so its new take becomes the Grid's current
// take.
//
// For the notes (Task 24): `zoomA`, `zoomB` (objectNames `comparePictureA`, `comparePictureB`),
// `activeSide` ("a" or "b"), `shownA`, `shownB` ({run_id, take}, {version} or null), `activeTake`.
// Note pins (APP-165): each side shows NotePins of the notes on what it shows (`notesA`, `notesB`:
// `panel.detail.notesFor` of a take's {run_id, file}, the file through `panel.readTake`, or of a
// version's {version, file: ""}; none while a side shows a sentence), read again at each settle
// (after every `updated()`) and when what it shows changes. The panel's `notePinsShown` and
// `selectedNoteId` hold for both; a click on a pin is `panel.notePicked(id)`.
import QtQuick
import QtQuick.Layouts
import Lilith.Core
import Lilith.UiKit
import "ReviewRules.js" as Rules
import "TakeRoles.js" as TakeRoles

FocusScope {
    id: root

    // The ReviewPanel: its detail, grid, readTake() and the session's layout and link.
    property var panel: null
    // Two version strings (versions mode), or null for takes.
    property var versions: null
    readonly property bool versionsMode: !!versions

    // What each slot shows, and the active side (above).
    property var shownA: null
    property var shownB: null
    property string activeSide: "a"
    readonly property alias zoomA: zoomA
    readonly property alias zoomB: zoomB
    readonly property string lineA: infoA.line
    readonly property string lineB: infoB.line

    // The versions model's roles, as the bridge numbers them (VERSION_ROLES, from Qt.UserRole).
    readonly property var versionRoleNames: ["version", "ref", "date", "signed_off_by", "restored_from", "legacy",
                                             "cloud_only", "display_path"]
    function versionRole(name) {
        return Qt.UserRole + versionRoleNames.indexOf(name)
    }

    // Bumped at each settle, so what the slots show is read again from the detail.
    property int _rev: 0
    // Each slot's last place in the takes' order, to find the next take when its own is gone.
    property int _placeA: -1
    property int _placeB: -1
    // The view each picture keeps across a swap, {cx, cy, z}, until its new picture is ready; dropped
    // when that slot's take or version changes for any other reason (Next take, a re-read, _reset).
    property var _keepA: null
    property var _keepB: null

    readonly property var infoA: { _rev; return _info(shownA) }
    readonly property var infoB: { _rev; return _info(shownB) }
    // The notes on each side's picture (above).
    readonly property var notesA: { _rev; return _notesOf(shownA, infoA) }
    readonly property var notesB: { _rev; return _notesOf(shownB, infoB) }
    readonly property ZoomView activeZoom: activeSide === "b" ? zoomB : zoomA
    // The active side's take ({run_id, take}), or null: in versions mode, or while the active side
    // shows no take (B made active while it says "There is no other take to compare."). The panel's
    // take keys act only on this take.
    readonly property var activeTake: versionsMode ? null : activeSide === "b" ? shownB : shownA
    readonly property bool _canStep: { _rev; return versionsMode ? _versionStep(1) !== null : _takeStep(1) !== null }
    // Why Next take (Next version) is off, or "" while it is on.
    readonly property string _nextOff: _canStep ? "" : versionsMode ? "No other version to show." : "No other take to show."
    // Its tooltip, for the tests.
    readonly property alias nextTip: nextTip

    objectName: "compareView"

    // The active side's picture takes the keyboard (ReviewPanel._takeKeyboard).
    function takeKeyboard() {
        activeZoom.forceActiveFocus(Qt.OtherFocusReason)
    }

    // ---- what a slot shows --------------------------------------------------------------------

    // {line, words, path, name, kind} for a slot's content.
    function _info(s) {
        const none = {line: "", words: "", path: "", name: "", kind: "other"}
        if (!panel)
            return none
        if (versionsMode) {
            if (!s)
                return none
            const v = Core.shownText(String(s.version), 40)
            const line = "Version " + v
            const row = _versionRow(s.version)
            if (row < 0)
                return Object.assign(none, {line: line, words: "Version " + v + " isn't in this asset."})
            const m = panel.detail.versions
            const path = String(m.data(m.index(row, 0), versionRole("display_path")) || "")
            if (path === "")
                return Object.assign(none, {line: line, words: "No picture is recorded for version " + v + "."})
            // The versions rows carry no kind: the asset's display file's, for the placeholder and icon.
            const d = (panel.detail.summary || {}).display
            return {line: line, words: "", path: path, name: Core.shownText(path.substring(path.lastIndexOf("/") + 1), 200),
                    kind: d && d.media_kind ? String(d.media_kind) : "other"}
        }
        if (!s)
            return Object.assign(none, {words: "There is no other take to compare."})
        const t = panel.readTake(s.run_id, s.take)
        if (!t)
            return none
        return {line: Rules.takeLine(t), words: "", path: t.path, name: Core.shownText(t.file, 200), kind: t.media_kind}
    }

    // The notes on a side's picture: none while it shows a sentence.
    function _notesOf(s, info) {
        if (!panel || !s || !info || info.path === "")
            return []
        let target = null
        if (versionsMode) {
            target = {version: String(s.version), file: ""}
        } else {
            const t = panel.readTake(s.run_id, s.take)
            target = t ? {run_id: String(t.run_id), file: String(t.file)} : null
        }
        return target ? Array.from(panel.detail.notesFor(JSON.stringify(target))) : []
    }

    // ---- takes --------------------------------------------------------------------------------

    // Every take of the open rounds, [{run_id, take}], in the Grid's order.
    function _order() {
        const grid = panel ? panel.grid : null
        const list = []
        if (!grid)
            return list
        for (const r of grid.rounds) {
            for (let p = 0; p < r.count; ++p)
                list.push({run_id: r.run_id, take: grid.takeAt(r.first + p)})
        }
        return list
    }

    function _same(a, b) {
        return !!a && !!b && a.run_id === b.run_id && a.take === b.take
    }

    function _indexIn(list, s) {
        return s ? list.findIndex(t => _same(t, s)) : -1
    }

    // The take B would show one step on (`by` 1 or -1), skipping A's and wrapping, or null when no
    // take other than A's and B's is there.
    function _takeStep(by) {
        const list = _order()
        const a = _indexIn(list, shownA)
        const b = _indexIn(list, shownB)
        let i = b >= 0 ? b : a
        for (let n = 0; n < list.length; ++n) {
            i = (i + by + list.length) % list.length
            if (i !== a)
                break
        }
        return list.length > 0 && i !== a && i !== b ? list[i] : null
    }

    // The take after place `from` (from it on, wrapping) that isn't `other`, or null.
    function _nextFrom(list, from, other) {
        for (let n = 0; n < list.length; ++n) {
            const t = list[(Math.max(0, from) + n) % list.length]
            if (!_same(t, other))
                return t
        }
        return null
    }

    // The active side's take is the Grid's current take.
    function _syncGrid() {
        if (versionsMode || !panel)
            return
        const s = activeSide === "b" ? shownB : shownA
        const grid = panel.grid
        if (s && !(grid.currentRunId === s.run_id && grid.currentTake === s.take))
            grid.choose(s.run_id, s.take, false)
    }

    function _keepPlaces() {
        const list = _order()
        _placeA = _indexIn(list, shownA)
        _placeB = _indexIn(list, shownB)
    }

    // ---- versions -----------------------------------------------------------------------------

    function _versionRow(version) {
        const m = panel && panel.detail ? panel.detail.versions : null
        if (!m)
            return -1
        for (let row = 0; row < m.rowCount(); ++row) {
            if (String(m.data(m.index(row, 0), versionRole("version"))) === String(version))
                return row
        }
        return -1
    }

    // The version B would show one step on, in the model's order, skipping A's and every cloud-only
    // row, wrapping; null when no version other than A's and B's is there.
    function _versionStep(by) {
        const m = panel && panel.detail ? panel.detail.versions : null
        const n = m ? m.rowCount() : 0
        if (n === 0 || !shownA)
            return null
        const a = String(shownA.version)
        const b = shownB ? String(shownB.version) : ""
        const start = shownB ? _versionRow(b) : _versionRow(a)
        let i = start < 0 ? (by > 0 ? -1 : n) : start
        for (let k = 0; k < n; ++k) {
            i = (i + by + n) % n
            const ix = m.index(i, 0)
            const v = String(m.data(ix, versionRole("version")))
            if (v !== a && v !== b && !m.data(ix, versionRole("cloud_only")))
                return {version: v}
        }
        return null
    }

    // ---- the actions --------------------------------------------------------------------------

    // Next take (or version): `by` 1, or -1 for the previous one.
    function next(by) {
        const s = versionsMode ? _versionStep(by) : _takeStep(by)
        if (!s)
            return
        shownB = s
        _keepB = null
        _keepPlaces()
        _syncGrid()
    }

    function swap() {
        if (!shownA || !shownB)
            return
        const linked = panel.compareLinked
        const vA = zoomA.pictureState === "ready" ? {cx: zoomA.centreX, cy: zoomA.centreY, z: zoomA.zoom} : null
        const vB = zoomB.pictureState === "ready" ? {cx: zoomB.centreX, cy: zoomB.centreY, z: zoomB.zoom} : null
        // Linked, A keeps the one view and B follows it; unlinked, each picture keeps its own.
        _keepA = linked ? vA : vB
        _keepB = linked ? null : vA
        const t = shownA
        shownA = shownB
        shownB = t
        _keepPlaces()
        _syncGrid()
    }

    // `side` is the active side: its picture took the keyboard, or the picture window moved to it.
    function activate(side) {
        activeSide = side
        _syncGrid()
    }

    // Opening, and a change between takes and versions: A and B anew, A active.
    function _reset() {
        _keepA = null
        _keepB = null
        activeSide = "a"
        // `versions` itself: inside its change signal `versionsMode` may not have followed yet.
        if (versions) {
            shownA = {version: String(versions[0])}
            shownB = {version: String(versions[1])}
        } else if (panel) {
            const list = _order()
            const grid = panel.grid
            const a = list.find(t => t.run_id === grid.currentRunId && t.take === grid.currentTake) || list[0] || null
            shownA = a
            shownB = a ? _nextFrom(list, _indexIn(list, a) + 1, a) : null
            if (_same(shownB, shownA))
                shownB = null
            _keepPlaces()
            _syncGrid()
        }
        _rev++
        if (zoomB.activeFocus)
            zoomA.forceActiveFocus(Qt.OtherFocusReason)
    }

    onVersionsChanged: _reset()
    Component.onCompleted: _reset()

    // After a re-read or a change of the Grid's current take (above). Deferred: a take chosen in the
    // grid changes its run and its take one after the other.
    function _settle() {
        _rev++
        if (versionsMode || !panel)
            return
        const grid = panel.grid
        const list = _order()
        const wasA = shownA
        const wasB = shownB
        let replacedActive = false
        if (shownA && _indexIn(list, shownA) < 0) {
            shownA = _nextFrom(list, _placeA, shownB)
            replacedActive = replacedActive || activeSide === "a"
        }
        if (shownB && _indexIn(list, shownB) < 0) {
            shownB = _nextFrom(list, _placeB, shownA)
            replacedActive = replacedActive || activeSide === "b"
        }
        if (!shownA && shownB) {
            shownA = shownB
            shownB = null
        }
        if (!shownA)
            shownA = list[0] || null
        if (!shownB && shownA) {
            const b = _nextFrom(list, _indexIn(list, shownA) + 1, shownA)
            shownB = _same(b, shownA) ? null : b
        }
        if (activeSide === "b" && !shownB)
            activeSide = "a"
        // A slot whose take changed here drops the view kept for the one before.
        if (!_same(wasA, shownA))
            _keepA = null
        if (!_same(wasB, shownB))
            _keepB = null
        _keepPlaces()
        const current = {run_id: grid.currentRunId, take: grid.currentTake}
        const active = activeSide === "b" ? shownB : shownA
        const other = activeSide === "b" ? shownA : shownB
        if (replacedActive || _same(current, active) || !_same(current, other)) {
            _syncGrid()
            return
        }
        // The Grid's current take is the other slot's: that side becomes active.
        const had = activeZoom.activeFocus
        activeSide = activeSide === "b" ? "a" : "b"
        if (had)
            activeZoom.forceActiveFocus(Qt.OtherFocusReason)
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

    // Each picture's kept view goes back once its new picture is ready.
    Connections {
        target: zoomA
        function onPictureStateChanged() {
            if (zoomA.pictureState === "ready" && root._keepA)
                zoomA.setView(root._keepA.cx, root._keepA.cy, root._keepA.z)
            if (zoomA.pictureState !== "pending")
                root._keepA = null
        }
    }

    Connections {
        target: zoomB
        function onPictureStateChanged() {
            if (zoomB.pictureState === "ready" && root._keepB && !root.panel.compareLinked)
                zoomB.setView(root._keepB.cx, root._keepB.cy, root._keepB.z)
            if (zoomB.pictureState !== "pending")
                root._keepB = null
        }
    }

    // Plain Left and Right step B (the pictures pass them on; Shift with an arrow pans).
    Keys.onPressed: event => {
        if ((event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) !== 0)
            return
        if (event.key !== Qt.Key_Left && event.key !== Qt.Key_Right)
            return
        event.accepted = true
        next(event.key === Qt.Key_Right ? 1 : -1)
    }

    // ---- the view -----------------------------------------------------------------------------

    RowLayout {
        id: controls
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        spacing: Theme.spacing

        LButton {
            objectName: "compareLayout"
            text: root.panel && root.panel.compareStacked ? "Stacked" : "Side by side"
            Accessible.description: "The two pictures' layout; press to switch between side by side and stacked."
            onClicked: root.panel.compareStacked = !root.panel.compareStacked
        }

        LToggle {
            objectName: "compareLink"
            text: "Link zoom"
            checked: !!root.panel && root.panel.compareLinked
            onToggled: root.panel.compareLinked = checked
        }

        LButton {
            objectName: "compareSwap"
            text: "Swap"
            enabled: !!root.shownA && !!root.shownB
            onClicked: root.swap()
        }

        // Off, it says why, as its description and a tooltip (a hover handler outside the button: a
        // disabled button gets no hover).
        Item {
            implicitWidth: nextButton.implicitWidth
            implicitHeight: nextButton.implicitHeight

            HoverHandler {
                id: nextHover
            }

            LButton {
                id: nextButton
                objectName: "compareNext"
                anchors.fill: parent
                text: root.versionsMode ? "Next version" : "Next take"
                enabled: root._canStep
                Accessible.description: root._nextOff
                onClicked: root.next(1)
            }

            PlainToolTip {
                id: nextTip
                visible: nextHover.hovered && root._nextOff !== ""
                text: root._nextOff
            }
        }

        LButton {
            objectName: "compareFit"
            text: "Fit"
            enabled: root.activeZoom.pictureState === "ready"
            onClicked: root.activeZoom.showFit()
        }

        LButton {
            objectName: "compareFull"
            text: "100%"
            enabled: root.activeZoom.pictureState === "ready" && !(root.activeZoom.atFit && root.activeZoom.atFull)
            onClicked: root.activeZoom.showFull()
        }

        Item { Layout.fillWidth: true }

        Text {
            objectName: "compareReadOnly"
            visible: root.versionsMode
            text: "Read-only"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: "Read-only: two sealed versions, nothing here is marked or signed off"
        }
    }

    Item {
        id: area
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: controls.bottom
        anchors.topMargin: Theme.spacing / 2
        anchors.bottom: parent.bottom

        readonly property bool stacked: !!root.panel && root.panel.compareStacked
        readonly property real gap: Theme.spacing

        CompareSlot {
            id: slotA
            side: "a"
            x: 0
            y: 0
            width: area.stacked ? area.width : (area.width - area.gap) / 2
            height: area.stacked ? (area.height - area.gap) / 2 : area.height
            info: root.infoA
            active: root.activeSide === "a"

            ZoomView {
                id: zoomA
                objectName: "comparePictureA"
                anchors.fill: parent
                quality: true
                path: root.infoA.path
                name: root.infoA.name
                mediaKind: root.infoA.kind
                onActiveFocusChanged: if (activeFocus) root.activate("a")

                NotePins {
                    notes: root.notesA
                    selectedId: root.panel ? root.panel.selectedNoteId : ""
                    shown: !root.panel || root.panel.notePinsShown
                    interactive: zoomA.interactive
                    onPicked: id => root.panel.notePicked(id)
                }
            }
        }

        CompareSlot {
            id: slotB
            side: "b"
            x: area.stacked ? 0 : slotA.width + area.gap
            y: area.stacked ? slotA.height + area.gap : 0
            width: slotA.width
            height: slotA.height
            info: root.infoB
            active: root.activeSide === "b"

            ZoomView {
                id: zoomB
                objectName: "comparePictureB"
                anchors.fill: parent
                quality: true
                follows: root.panel && root.panel.compareLinked ? zoomA : null
                path: root.infoB.path
                name: root.infoB.name
                mediaKind: root.infoB.kind
                onActiveFocusChanged: if (activeFocus) root.activate("b")

                NotePins {
                    notes: root.notesB
                    selectedId: root.panel ? root.panel.selectedNoteId : ""
                    shown: !root.panel || root.panel.notePinsShown
                    interactive: zoomB.interactive
                    onPicked: id => root.panel.notePicked(id)
                }
            }
        }
    }

    // One slot: its line, its picture inside the active side's ring, and the words shown in place
    // of a picture. The ZoomView is its default child, placed in the picture's box.
    component CompareSlot: Item {
        id: slot

        required property string side
        property var info: ({})
        property bool active: false
        default property alias picture: box.data

        readonly property string _side: side.toUpperCase()

        objectName: "compareSlot" + _side
        Accessible.role: Accessible.Grouping
        Accessible.name: (info.line !== "" ? info.line : info.words) + (active ? ", active side" : "")

        Text {
            id: line
            objectName: "compareLine" + slot._side
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            height: Theme.fontSize + 8
            text: slot.info.line
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            verticalAlignment: Text.AlignVCenter
            color: slot.active ? Theme.text : Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        // The active side's ring, outside the picture's own focus ring.
        Rectangle {
            objectName: "compareActiveRing" + slot._side
            anchors.fill: box
            anchors.margins: -4
            visible: slot.active
            color: "transparent"
            border.color: Theme.accent
            border.width: Theme.focusWidth
            radius: Theme.radius
        }

        Item {
            id: box
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: line.bottom
            anchors.bottom: parent.bottom
            anchors.margins: 5
        }

        Text {
            objectName: "compareWords" + slot._side
            anchors.centerIn: box
            width: Math.min(box.width - 2 * Theme.spacing, 480)
            visible: text !== ""
            text: slot.info.words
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
