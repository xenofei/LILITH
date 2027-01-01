// The Asset browser's picture in the picture window (Appendix J "Large pictures"): what PictureWindow shows
// of the BrowserPanel, and what its keys do there. It holds no picture of its own.
//
// It shows the grid's current tile, an asset's picture (the one on its row, as quick look starts with) or
// an Inbox item; with a stack open and read, the stack's current take. The arrow keys, Home and End move
// the grid's current tile, selected alone, or the stack's take; the grid follows, and every other key
// goes to the panel's culling keys, for the asset or item shown alone: nobody sees here what else is
// selected, and the selection stays as it is. G brings the grid to the front, and so does P in the Inbox,
// whose dialog opens there; E, C and N bring Review's views. It closes when what it shows goes
// (AssetGrid's `currentGone`): another tile or take is current then, which nobody chose. At another source
// or workspace the panel closes it.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../review/ReviewRules.js" as Rules

PictureSource {
    id: root

    // The BrowserPanel.
    required property var browser

    readonly property var _grid: browser.grid
    readonly property var _stack: browser.takeStack
    // The stack's current take, null without one; and whether the rows are already those of a re-read that
    // the stack hasn't followed yet, so that its row is another take's.
    readonly property var _at: _stack.ready ? _stack.current : null
    readonly property var _take: {
        const t = _at ? browser.detail.takes.get(_at.row) : null
        return t && t.run_id === _at.run_id && t.take === _at.take ? t : null
    }
    readonly property bool _rereading: !!_at && !_take
    // The asset or item shown, which the keys act on: the open stack's, else the current tile's. (A tile
    // made current while the list is read again leaves the stack open.)
    readonly property string _shown: _grid.expandedRef !== "" ? _grid.expandedRef : _grid.currentRef
    // Its row in the list, read again when the model says it changed while the window is open.
    property int _revision: 0
    readonly property var _row: {
        _revision
        const at = browser.assets.rowOf(_shown)
        return at >= 0 ? browser.assets.get(at) : null
    }

    panel: browser
    panelId: "browser"
    picture: {
        if (!_row || _rereading)
            return null
        const name = Core.shownText(_row.name !== "" ? _row.name : _row.asset_id, 200)
        if (_take)
            return {path: _take.display_path, name: Core.shownText(_take.file, 200), kind: _take.media_kind,
                    line: name + " · " + Rules.takeLine({round: _take.round, take: _take.take, count: _stack.takeCount,
                                                         flag: _take.flag, rating: _take.rating})}
        return {path: _row.display_path, name: name, kind: String(_row.media_kind || "other"),
                line: name + (_row.untrusted ? " (untrusted Inbox item)" : "")}
    }
    keepKey: _take ? _grid.expandedRef : ""
    message: browser.sources.message
    bindings: browser.bindings
    stateDir: browser.stateDir

    function open() {
        quality = browser._readLoupe() !== "speed"
        ++_revision
        show()
    }

    onLeaving: from => {
        if (from && from.visible && from.enabled)
            from.forceActiveFocus(Qt.OtherFocusReason)
        else if (browser.visible)
            _grid.forceActiveFocus(Qt.OtherFocusReason)
    }

    onMoveAsked: key => {
        _grid.userActed()
        if (_take) {
            const by = {[Qt.Key_Left]: -1, [Qt.Key_Right]: 1, [Qt.Key_Home]: -_stack.takeCount, [Qt.Key_End]: _stack.takeCount}
            _stack.move(by[key])
            return
        }
        _grid.selectRow(_grid.target(key, _grid.currentIndex), "only")
    }

    onActionAsked: name => {
        if (name === "view.grid" || (browser.source === "inbox" && name.startsWith("flag.pick")))
            toFront()
        browser._cullKey(name, _shown)
        if (name === "view.grid")
            _grid.forceActiveFocus(Qt.OtherFocusReason)
    }

    Connections {
        target: root._grid
        function onCurrentGone() { root.close() }
    }

    Connections {
        target: root.window ? root.browser.assets : null
        function onDataChanged() { ++root._revision }
        function onRowsRemoved() { ++root._revision }
        function onModelReset() { ++root._revision }
    }
}
