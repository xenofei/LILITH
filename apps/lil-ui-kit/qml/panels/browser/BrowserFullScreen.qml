// The Asset browser's full screen (Appendix J "Large pictures"): what FullScreenPicture shows of the
// BrowserPanel, and what its keys do there. It holds no picture of its own.
//
// It shows the grid's current tile, an asset's picture (the one on its row, as quick look starts with) or
// an Inbox item; with a stack open and read, the stack's current take. The arrow keys, Home and End move
// the grid's current tile, selected alone, or the stack's take; the grid follows, and every other key
// goes to the panel's culling keys, for the asset or item shown alone: nobody sees here what else is
// selected, and the selection stays as it is. It closes when the asset or item it shows leaves the list (the grid
// then has another tile current, which nobody chose); at another source or workspace the panel closes it.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../review/ReviewRules.js" as Rules

FullScreenPicture {
    id: root

    // The BrowserPanel.
    required property var browser

    readonly property var _grid: browser.grid
    readonly property var _stack: browser.takeStack
    readonly property var _take: _stack.ready && _stack.current ? browser.detail.takes.get(_stack.current.row) : null
    // The list's row of the tile shown, read again when the model says it changed while the window is open.
    property int _revision: 0
    readonly property var _row: {
        _revision
        const at = browser.visible ? browser.assets.rowOf(_grid.currentRef) : -1
        return at >= 0 ? browser.assets.get(at) : null
    }
    // The ref the user chose, by now maybe not the current tile's: gone from the list, it closes the window.
    property string _ref

    panel: browser
    picture: {
        if (!_row)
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

    function open() {
        if (window)
            return
        quality = browser._readLoupe() !== "speed"
        _ref = _grid.currentRef
        ++_revision
        show()
    }

    function _listChanged() {
        if (!window)
            return
        ++_revision
        if (browser.assets.rowOf(_ref) < 0)
            close()
    }

    onLeaving: from => {
        if (from && from.visible && from.enabled)
            from.forceActiveFocus(Qt.OtherFocusReason)
        else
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

    onActionAsked: name => browser._cullKey(name, _grid.currentRef)

    Connections {
        target: root._grid
        function onSelectionEdited() { root._ref = root._grid.currentRef }
    }

    Connections {
        target: root.browser.assets
        function onDataChanged() { root._listChanged() }
        function onRowsRemoved() { root._listChanged() }
        function onModelReset() { root._listChanged() }
    }
}
