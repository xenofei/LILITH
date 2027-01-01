// What a panel gives the picture window (PictureWindow), and what the window asks of it: Review's is
// ReviewPicture, the Asset browser's BrowserPicture. It knows neither.
//
// In:
//   panel        the panel it belongs to, `panelId`, its name in the shell, and `place`, its name in a
//                sentence
//   picture      the panel's current picture: {id, path, name, kind (the media kind), line (what it is, in
//                words)}, or null. `id` names the asset and the take or version: another id, another picture
//   reading      there is none yet because its asset, or the list, is being read
//   quality      the Large view's setting, Quality or not
//   keepKey      pictures with the same key keep the place and the zoom (KeptView)
//   message      what the panel said last
//   bindings     the shortcut map
//   stateDir     where the window's place is kept
// Out:
//   window       the picture window while it shows this panel's picture, else null
//   shown        the picture in the window, or null: then `words` says why, and `hint` how to go on
//   waiting      `shown` isn't the current one any more, and the one after it is being read: it fades
//   readNow()           the panel brings `picture` up to date, what it does in its next turn included
//   moveAsked(key)      Qt.Key_Left, Key_Right, Key_Home or Key_End
//   actionAsked(name)   a key of the scope "browser_review" but W, and but Space, which does nothing
//                       there
//   leaving(from)       the window had the keyboard and closes: the owner puts it where it was in the
//                       panel's window, which then becomes the active one. `from` had it last there
//                       (null when that item has gone)
// Functions: show() opens the window on the picture, or shows it in the open one (nothing without a
// picture, or while a confirmation is open); close() closes it as the user does; toFront() brings the
// panel in front of its tabs, and its window to the front with the keyboard; move(key) and act(name) are
// the window's keys and buttons.
//
// What the window shows. While the user is elsewhere it is the panel's current picture, whatever that is.
// While the user is in the window (it is the active one), only move() and the keys that move on (Shift+P)
// change it: when the panel goes on to another picture for any other reason, or to none, there are words
// instead. So a key that marks acts only while the picture shown is the panel's current one (act), and
// never meets one that came in its place. The right arrow then shows what is current without moving on.
//
// The window stays while another tab covers the panel. It closes when the panel's dock is closed and when
// the panel goes; the shell closes it with LILITH's own window.
import QtQuick
import Lilith.UiKit

Item {
    id: root

    property Item panel: null
    property string panelId
    property string place
    property var picture: null
    property bool reading: false
    property bool quality: true
    property string keepKey
    property string message
    property var bindings: []
    property string stateDir

    readonly property var window: OpenPicture.source === root ? OpenPicture.window : null
    // How long a picture stays while the next one is read or made.
    readonly property int lingerMs: 500
    property var shown: null
    property bool waiting: false
    property string words
    readonly property string hint: picture ? "Press the right arrow for the next one, or Esc to close."
                                           : "Esc closes this window."

    signal readNow()
    signal moveAsked(int key)
    signal actionAsked(string name)
    signal leaving(Item from)

    // The id of the picture shown, or of the last one.
    property string _id
    readonly property var _home: panel ? panel.Window.window : null
    // A covered tab is still in its window; a closed dock is in none.
    readonly property bool _panelThere: !!_home && _home.visible
    // What had the keyboard last in the panel's window.
    property Item _from: null

    function show() {
        if (!picture || !panel || OpenPrompts.count > 0)
            return
        _adopt()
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

    function move(key) {
        readNow()
        if (_same() || !picture || key !== Qt.Key_Right) {
            moveAsked(key)
            readNow()
        }
        if (picture)
            _adopt()
    }

    function act(name) {
        readNow()
        const marks = !name.startsWith("view.") && name !== "notes.toggle_pins"
        if (marks && !(shown && _same()))
            return
        actionAsked(name)
        readNow()
        if (name.endsWith("_next") && picture)
            _adopt()
    }

    // Whether the panel's current picture is the one shown. (Asked, not bound: a binding may still hold the
    // answer from before while the change is being told.)
    function _same() {
        return !!picture && picture.id === _id
    }

    // The panel's current picture is the one shown from now on.
    function _adopt() {
        judge.stop()
        _id = picture.id
        shown = picture
        waiting = false
        words = ""
    }

    // The panel's picture changed, or the user came or went.
    function _follow() {
        if (!window)
            return
        if (_same() || (picture && !window.active)) {
            _adopt()
        } else {
            waiting = !!shown
            judge.restart()
        }
    }

    visible: false
    onPictureChanged: _follow()
    onReadingChanged: _follow()
    on_PanelThereChanged: if (!_panelThere) gone.restart()
    Component.onDestruction: if (window) OpenPicture.close()

    // The picture shown isn't the current one: a turn later, since a re-read may take it away and give it
    // back, and while its follower is being read not before `lingerMs`.
    Timer {
        id: judge
        interval: root.reading ? root.lingerMs : 0
        onTriggered: {
            root.readNow()
            stop()
            if (!root.window || root._same())
                return
            root.shown = null
            root.waiting = false
            if (root.reading)
                return
            if (!root.window.active)
                root.words = "No picture is chosen in " + root.place + "."
            else if (root.words === "")
                root.words = "This picture is no longer here."
        }
    }

    // A dock dragged elsewhere is in no window for a moment.
    Timer {
        id: gone
        interval: 0
        onTriggered: if (!root._panelThere) root.close()
    }

    Connections {
        target: root.window
        function onActiveChanged() { root._follow() }
    }

    Connections {
        target: root.window ? root._home : null
        function onActiveFocusItemChanged() {
            if (root._home.activeFocusItem)
                root._from = root._home.activeFocusItem
        }
    }
}
