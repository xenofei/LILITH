// What a panel gives the picture window (PictureWindow), and what the window asks of it: Review's is
// ReviewPicture, the Asset browser's BrowserPicture. It knows neither, and holds no picture but the last
// one there was.
//
// In:
//   panel        the panel it belongs to, and `panelId`, its name in the shell
//   picture      what to show, {path, name, kind (the media kind), line (what it is, in words)}, or
//                null for nothing. Null for longer than a turn of the event loop (a re-read may take a
//                picture away and give it back), it closes the window
//   quality      the Large view's setting, Quality or not
//   keepKey      pictures with the same key keep the place and the zoom (KeptView)
//   message      what the panel said last
//   bindings     the shortcut map
//   stateDir     where the window's place is kept
// Out:
//   window       the picture window while it shows this panel's picture, else null
//   last         the last picture there was: one taken away for a moment doesn't empty the window
//   moveAsked(key)      Qt.Key_Left, Key_Right, Key_Home or Key_End, or a press of Previous (Left) or
//                       Next (Right)
//   actionAsked(name)   a key of the scope "browser_review" but W, and but Space, which does nothing
//                       there
//   leaving(from)       the window had the keyboard and closes: the owner puts it where it was in the
//                       panel's window, which then becomes the active one. `from` had it last there
//                       (null when that item has gone)
// Functions: show() opens the window on the picture, or shows it in the open one (nothing without a
// picture, or while a confirmation is open); close() closes it as the user does; toFront() brings the
// panel in front of its tabs, and its window to the front with the keyboard.
//
// The window stays while another tab covers the panel. It closes by itself when the picture has gone,
// when the panel's dock is closed and when the panel goes; the shell closes it with LILITH's own window.
// A user who is in another window meanwhile keeps the keyboard there.
import QtQuick
import Lilith.UiKit

Item {
    id: root

    property Item panel: null
    property string panelId
    property var picture: null
    property bool quality: true
    property string keepKey
    property string message
    property var bindings: []
    property string stateDir

    readonly property var window: OpenPicture.source === root ? OpenPicture.window : null
    property var last: null

    signal moveAsked(int key)
    signal actionAsked(string name)
    signal leaving(Item from)

    readonly property var _home: panel ? panel.Window.window : null
    // A covered tab is still in its window; a closed dock is in none.
    readonly property bool _panelThere: !!_home && _home.visible
    // What had the keyboard last in the panel's window.
    property Item _from: null

    function show() {
        if (!picture || !panel || OpenPrompts.count > 0)
            return
        last = picture
        _from = panel.Window.activeFocusItem || _from
        OpenPicture.show(root)
    }

    function close() {
        if (!window)
            return
        const had = window.active
        OpenPicture.close()
        if (had && _panelThere) {
            leaving(_from)
            // Not shown again when the user minimised it.
            if (_home.visibility !== Window.Minimized)
                _home.requestActivate()
        }
        _from = null
    }

    function toFront() {
        const shell = panel.shell
        if (!panel.visible && shell && typeof shell.openPanelOn === "function")
            shell.openPanelOn(panelId, "", "", true)
        if (_home)
            OpenPicture.bringForward(_home)
    }

    visible: false
    onPictureChanged: {
        if (picture)
            last = picture
        else
            gone.restart()
    }
    on_PanelThereChanged: if (!_panelThere) gone.restart()
    Component.onDestruction: if (window) OpenPicture.close()

    Timer {
        id: gone
        interval: 0
        onTriggered: if (!root.picture || !root._panelThere) root.close()
    }

    Connections {
        target: root.window ? root._home : null
        function onActiveFocusItemChanged() {
            if (root._home.activeFocusItem)
                root._from = root._home.activeFocusItem
        }
    }
}
