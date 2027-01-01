// What the tests of large pictures share (tst_review_large.qml, tst_picture_window.qml through
// ReviewCase.qml, tst_browser_large.qml and tst_picture_window_shell.qml): a panel's window on FakeCore
// with a Selection and a recorded shell, the real Thumbs answered with PNGs made here, and the
// picture window the panel opens (`panel.pictureWindow`). The tests pass around `t`, {core, host,
// panel}. No test stands here.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property alias walk: walk
    // The made PNGs: name -> absolute path.
    property var png: ({})

    Component {
        id: fakeComponent
        FakeCore {
            project: "p"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
    }

    Component {
        id: selectionComponent
        Selection {}
    }

    // The shell as the panel reaches it, recorded.
    Component {
        id: shellComponent
        QtObject {
            property var opened: []
            function openPanelOn(id, method, arg, focus) {
                opened = opened.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    // The PNG maker's window and canvas.
    Window {
        visible: true
        width: 100
        height: 100
        Rectangle {
            id: canvas
            width: 64
            height: 64
            gradient: Gradient {
                GradientStop { position: 0; color: "#9ece6a" }
                GradientStop { position: 1; color: "#7aa2f7" }
            }
        }
    }

    A11yWalk { id: walk }

    function makePng(name, w, h) {
        const file = TestFiles.newDir("large") + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        png[name] = file
    }

    function initTestCase() {
        makePng("large", 1024, 683)
        makePng("small", 96, 64)
    }

    function init() {
        compare(Qt.platform.pluginName, "offscreen", "these windows take the keyboard")
    }

    function cleanup() {
        // There is one for the app, and so for all tests.
        OpenPicture.close()
        Thumbs.core = null
    }

    // ---- the panel and the core ---------------------------------------------------------------

    // {core, host, panel}: `component` (a window with the panel as `panel`), made with `over`.
    function makeHost(component, over) {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(component, tc, Object.assign({core: core}, over))
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = shellComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window is active")
        return {core: core, host: host, panel: host.panel}
    }

    function ref(id) {
        return ws + "p/" + id
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function argsOf(core, name) {
        return core.calls.filter(c => c.name === name).map(c => c.args)
    }

    // Answers every thumbnail asked for so far.
    function answerThumbs(core) {
        for (const c of open(core, "app/thumbs.request")) {
            const px = c.args.large_px || c.args.tier
            core.respond(c.id, {status: "ok", thumbs: (c.args.items || []).map(i => ({
                path: i.path, sha256: "c".repeat(64), media_kind: "image", renderer: "image@2", state: "ready",
                px: px, file: px > 512 ? png.large : png.small, original: {w: 1024, h: 683}}))})
        }
    }

    // The deferred work done and the thumbnails asked meanwhile answered.
    function settle(t) {
        for (let i = 0; i < 3; ++i) {
            wait(20)
            answerThumbs(t.core)
        }
    }

    // ---- the items ----------------------------------------------------------------------------

    function find(item, name) {
        if (!item)
            return null
        if (item.objectName === name)
            return item
        for (let i = 0; i < item.children.length; ++i) {
            const f = find(item.children[i], name)
            if (f)
                return f
        }
        return null
    }

    // ---- the picture window ---------------------------------------------------------------------

    function win(t) {
        return t.panel.pictureWindow.window
    }

    // It is open and has the keyboard.
    function isOpen(t) {
        tryVerify(() => !!win(t) && win(t).active && !!win(t).activeFocusItem, 3000, "the picture window is open and has the keyboard")
    }

    // LILITH's window is in front with the keyboard at `item`, and the picture window stays open.
    function homeOnto(t, item, what) {
        tryVerify(() => t.host.active && item().activeFocus, 3000, what || "the keyboard is in LILITH's window")
        verify(!!win(t), "the picture window stays open")
    }

    // The keyboard goes into the open picture window again, as by a click in it.
    function enter(t) {
        win(t).requestActivate()
        isOpen(t)
    }

    // W pressed.
    function openWindow(t) {
        keyClick(Qt.Key_W)
        isOpen(t)
        settle(t)
        return win(t)
    }

    function part(t, name) {
        return find(win(t).contentItem, name)
    }

    // The picture shown is there, its thumbnail answered (a quick move asks for it after a rest).
    function ready(t) {
        tryVerify(() => {
            answerThumbs(t.core)
            return part(t, "pictureView").pictureState === "ready"
        }, 3000, "the picture is there")
    }

    // The keyboard goes to LILITH's window, as by a click there; the picture window stays open.
    function leave(t) {
        t.host.requestActivate()
        tryVerify(() => t.host.active && !(win(t) && win(t).active), 3000, "the user is in LILITH's window")
    }

    // What was sent that changes something, and the notes begun.
    function changes(t) {
        const names = ["asset.mark", "collection.save", "collections.list", "inbox.dismiss", "note.add"]
        return t.core.calls.filter(c => names.includes(c.name)).map(c => c.name + " " + JSON.stringify(c.args))
    }

    // Every key that marks or notes, pressed: nothing is sent, and no note or dialog begins.
    function keysDoNothing(t) {
        const before = changes(t)
        for (const key of [Qt.Key_P, Qt.Key_X, Qt.Key_U, Qt.Key_0, Qt.Key_5, Qt.Key_6, Qt.Key_9, Qt.Key_B, Qt.Key_A])
            keyClick(key)
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(changes(t).slice(before.length), [], "nothing is sent")
        verify(!t.panel.noteEditor && !(t.panel.keepDialog && t.panel.keepDialog.opened), "nothing begins")
    }

    // The window stays and says `words` in place of a picture, and under them `hint` while the user is in it.
    readonly property string gone: "This picture is no longer here."
    readonly property string nextHint: "Press the right arrow for the next one, or Esc to close."
    readonly property string escHint: "Esc closes this window."

    function says(t, words, hint) {
        verify(!!win(t), "the picture window stays open")
        tryVerify(() => part(t, "pictureWords").visible && part(t, "pictureWords").text === words, 3000, words)
        tryVerify(() => (part(t, "pictureHint").visible ? part(t, "pictureHint").text : "") === (hint || ""), 3000, hint)
        compare([part(t, "pictureView").path, part(t, "pictureLine").text, win(t).title], ["", "", "LILITH"])
    }

    // From now on, whether the window's words showed.
    function watchWords(t) {
        const seen = []
        const words = part(t, "pictureWords")
        words.visibleChanged.connect(() => { if (words.visible) seen.push(words.text) })
        return seen
    }

    // It is closed and `item` has the keyboard again.
    function closedOnto(t, item, what) {
        tryVerify(() => !win(t), 2000, "the picture window is closed")
        tryVerify(() => t.host.active && item().activeFocus, 3000, what || "the keyboard is back")
    }
}
