// Point and note's universal check (QA-097; plan 4e, Task 12): every panel of Panels.js and the
// confirmation window can be pointed at. For each panel the shell's own dock is shown and floated
// into its own window; in it three parts are chosen (below), and:
//   - describeItem gives each a label path with no empty step;
//   - the picker works in the floating window: the outline is there, not in the shell, and a
//     Shift+click at each part's centre picks a part of that window, at that point;
//   - each part's and each pick's source, and every entry of their chains, maps through Point and
//     note's own capture (NotesBridge, lil-notes' repo_path) to a file under apps/ that exists, or
//     is unmapped for one of the reasons in `outsideTheRepo`; and each chain names the panel's own
//     QML file, so the part is the panel's.
// The confirmation window is checked the same way, in its own window, with a pending confirmation.
//
// The three parts: the panel's (or window's) content is walked in tree order, depth first, children
// in their order. A part is an item below it that is visible with a size and an opacity above 0 (as
// the picker sees them, ancestors included), whose centre is inside the window, the panel and every
// clipping ancestor. The first three leaves (parts with no part inside them) are taken, so each is a
// part on its own; a panel with fewer (Backups' empty state has two) adds its other parts, in tree
// order. The Inspector is shown with three assets selected (its several-assets view, which reads
// nothing): with nothing selected it holds one part.
//
// Every read is answered as the real core answers it (ShellScene.js); the notes are written to a
// temporary folder.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "ConfirmShapes.js" as ConfirmShapes
import "CoreShapes.js" as Shapes
import "ShellScene.js" as ShellScene
import "../qml/shell/Panels.js" as Panels

TestCase {
    id: tc
    name: "NoteUniversal"
    when: windowShown
    width: 200
    height: 100

    readonly property var picker: LilShim.picker

    // The sources that may be unmapped, and why: QML that isn't in this repo. A new one fails the
    // check until its reason is added here.
    readonly property var outsideTheRepo: [
        {prefix: "qrc:/kddockwidgets/", reason: "KDDockWidgets' own QML (its frames and title bars)"}
    ]

    // The checkout's folder, from this file's URL (apps/lil-ui-kit/tests/), to look for a mapped file.
    readonly property string repoRoot: {
        const url = String(Qt.resolvedUrl("../../.."))
        return decodeURIComponent(url.replace(/^file:\/\/\/?/, "")).replace(/\/$/, "")
    }

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            workspace: ({id: "ws1", path: "D:/art/harbor"})
        }
    }

    // The setup bridge's fake (tst_layout_full's): nothing real is written.
    Component {
        id: fakeSetupComponent
        QtObject {
            property bool busy: false
            property bool appMissing: false
            property string appPath
            property int runs: 0
            signal finished(string reportJson)
            function run() { return false }
        }
    }

    Component {
        id: shellComponent
        ShellWindow {
            shim: QtObject {
                function activate(window, takeFocus) {}
            }
        }
    }

    Component {
        id: logComponent
        EventLogModel {}
    }

    Component {
        id: bridgeComponent
        NotesBridge {}
    }

    // tst_confirm_window's stand-ins for the pointer gate and the shim's activate.
    QtObject {
        id: hand
        function watch(item) {}
        function unwatch(item) {}
        function notePress(item) {}
        function takeClick(item) { return "" }
    }

    Component {
        id: confirmComponent
        ConfirmWindow {
            shim: QtObject {
                function activate(window, takeFocus) {}
            }
            pointerSource: hand
        }
    }

    // One shell for every panel's row, made at the first and destroyed after the last test, before
    // its FakeCore.
    property var shell: null
    property var shellCore: null
    property var scene: null
    property var answered: ({})
    // The unmapped sources seen, file -> reason, logged at the end.
    property var unmappedSeen: ({})

    function cleanup() {
        // A test that failed while pointing mustn't leave the picker taking every input.
        picker.stop()
        picker.clear()
    }

    function cleanupTestCase() {
        if (shell)
            shell.destroy()
        shell = null
        wait(0)
        if (shellCore)
            shellCore.destroy()
        shellCore = null
        for (const file of Object.keys(unmappedSeen).sort())
            console.log("NoteUniversal: unmapped " + file + ": " + unmappedSeen[file])
    }

    function theShell() {
        if (shell)
            return shell
        tryVerify(() => {
            const kddw = JSON.parse(DockLayout.serialize())
            return DockLayout.mainWindows().length === 0
                   && !(Array.isArray(kddw.allDockWidgets) && kddw.allDockWidgets.length > 0)
        }, 5000, "no earlier shell's docks are left")
        shellCore = fakeComponent.createObject(tc)
        scene = ShellScene.scene()
        answered = {}
        shell = shellComponent.createObject(tc, {core: shellCore, stateDir: "",
                                                 setup: fakeSetupComponent.createObject(tc)})
        verify(shell, "ShellWindow created")
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        return shell
    }

    function notesFor(core) {
        const log = createTemporaryObject(logComponent, tc, {core: core})
        return createTemporaryObject(bridgeComponent, tc, {core: core, eventLog: log, shim: LilShim,
                                                           dir: TestFiles.newDir("notes"),
                                                           logDir: TestFiles.newDir("logs")})
    }

    // The repo path of a Panels.js entry's QML file (its `source` is relative to qml/shell/).
    function panelFile(panel) {
        const parts = "apps/lil-ui-kit/qml/shell".split("/")
        for (const step of panel.source.split("/")) {
            if (step === "..")
                parts.pop()
            else if (step !== "." && step !== "")
                parts.push(step)
        }
        return parts.join("/")
    }

    // The picker's overlay in `window`, or null (tst_note_picker's).
    function overlayIn(window) {
        const kids = window.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].objectName === "lilNotePickerOverlay")
                return kids[i]
        }
        return null
    }

    function isPart(item) {
        return item.visible && item.opacity > 0 && item.width > 0 && item.height > 0
    }

    // Whether `item`'s centre is inside the window, `root` and every clipping item between them.
    function centreShows(item, root, win) {
        const inside = (a, p) => p.x >= 0 && p.y >= 0 && p.x < a.width && p.y < a.height
        const cx = item.width / 2
        const cy = item.height / 2
        const p = item.mapToItem(null, cx, cy)
        if (p.x < 0 || p.y < 0 || p.x >= win.width || p.y >= win.height)
            return false
        for (let a = item.parent; a; a = a.parent) {
            if ((a.clip || a === root) && !inside(a, item.mapToItem(a, cx, cy)))
                return false
            if (a === root)
                return true
        }
        return false
    }

    // Three parts below `root`, the header says how: the leaves first, then the others.
    function threeParts(root, win) {
        const leaves = []
        const others = []
        const visit = item => {
            if (!item.visible || item.opacity <= 0)
                return
            const kids = item.children
            let partKids = 0
            for (let i = 0; i < kids.length; ++i) {
                if (isPart(kids[i]))
                    ++partKids
            }
            if (item !== root && isPart(item) && centreShows(item, root, win))
                (partKids === 0 ? leaves : others).push(item)
            for (let i = 0; i < kids.length; ++i)
                visit(kids[i])
        }
        visit(root)
        return leaves.concat(others).slice(0, 3)
    }

    function reasonFor(file) {
        const entry = outsideTheRepo.find(e => file.startsWith(e.prefix))
        return entry ? entry.reason : ""
    }

    // A note.json SourceLoc: a file under apps/ that exists, or unmapped with a reason.
    function checkLoc(loc, what) {
        verify(loc !== null && loc !== undefined, what + " has a source")
        if (loc.unmapped) {
            const reason = reasonFor(loc.file)
            verify(reason !== "", what + ": " + loc.file + " is unmapped, for no known reason")
            unmappedSeen[loc.file] = reason
            return
        }
        verify(loc.file.startsWith("apps/"), what + ": " + loc.file + " is under apps/")
        verify(TestFiles.size(repoRoot + "/" + loc.file) > 0, what + ": " + loc.file + " exists")
    }

    // The shared check: three parts of `root` in `win` (a window of its own), described, picked and
    // mapped; `file` is the panel's or window's own QML file, which every chain must name.
    function checkParts(root, win, file, notes, context, what, others) {
        waitForRendering(win.contentItem)
        const parts = threeParts(root, win)
        compare(parts.length, 3, what + ": three parts")
        const windowId = LilShim.describeItem(win.contentItem).windowId
        const described = parts.map(p => LilShim.describeItem(p))
        for (let i = 0; i < 3; ++i) {
            const path = described[i].labelPath
            verify(path.length > 0 && path.every(step => step !== ""),
                   what + ": part " + (i + 1) + " has a label path: " + JSON.stringify(path))
            compare(described[i].windowId, windowId, what + ": part " + (i + 1) + " is in the window")
        }

        // The picker, in this window: the outline follows into it, and a Shift+click picks there.
        const dpr = win.contentItem.Screen.devicePixelRatio
        picker.start()
        verify(picker.active)
        for (let i = 0; i < 3; ++i) {
            const p = parts[i]
            mouseMove(p, p.width / 2, p.height / 2)
            verify(overlayIn(win) !== null, what + ": the outline is in the window, at part " + (i + 1))
            for (const other of others)
                compare(overlayIn(other), null, what + ": no outline in another window")
            mouseClick(p, p.width / 2, p.height / 2, Qt.LeftButton, Qt.ShiftModifier)
        }
        verify(picker.active, what + ": Shift keeps picking")
        const picks = picker.picks
        compare(picks.length, 3, what + ": three picks")
        for (let i = 0; i < 3; ++i) {
            const pick = picks[i]
            const at = parts[i].mapToItem(null, parts[i].width / 2, parts[i].height / 2)
            const x = at.x * dpr
            const y = at.y * dpr
            compare(pick.windowId, windowId, what + ": pick " + (i + 1) + " is in the window")
            verify(pick.labelPath.length > 0 && pick.labelPath.every(step => step !== ""),
                   what + ": pick " + (i + 1) + " has a label path")
            const r = pick.rect
            verify(x >= r.x && y >= r.y && x <= r.x + r.width && y <= r.y + r.height,
                   what + ": pick " + (i + 1) + " " + JSON.stringify(r) + " holds the click at " + x + ", " + y)
        }
        picker.stop()

        // The sources, mapped as a note maps them.
        const id = notes.capture(JSON.stringify(described.concat(picks)), JSON.stringify(context), "change")
        verify(id.startsWith("dn_"), what + ": captured: " + notes.error)
        const note = JSON.parse(notes.noteJson(id)).note
        compare(note.picks.length, 6)
        for (let i = 0; i < 6; ++i) {
            const which = what + ": " + (i < 3 ? "part " + (i + 1) : "pick " + (i - 2))
            const pick = note.picks[i]
            checkLoc(pick.source, which)
            verify(pick.chain.length > 0, which + " has a chain")
            for (const loc of pick.chain)
                checkLoc(loc, which + "'s chain")
            verify(pick.chain.some(loc => loc.file === file),
                   which + "'s chain names " + file + ": " + JSON.stringify(pick.chain.map(loc => loc.file)))
        }
    }

    function test_every_panel_is_pickable_with_a_mapped_source_data() {
        return Panels.all.map(p => ({tag: p.id, panel: p}))
    }

    function test_every_panel_is_pickable_with_a_mapped_source(data) { // spec: QA-097
        const panel = data.panel
        const shell = theShell()
        const core = shellCore
        const dock = shell.docks[panel.id]
        verify(dock, panel.id + " has a dock")
        if (panel.id === "inspector")
            selectThree(shell.selection)
        shell.showPanel(panel.id)
        tryVerify(() => {
            ShellScene.answerOpen(core, answered, scene)
            return dock.isOpen && dock.content && dock.content.visible && dock.content.width > 0
        }, 5000, panel.id + " is shown")

        dock.isFloating = true
        tryVerify(() => {
            ShellScene.answerOpen(core, answered, scene)
            const w = dock.content ? dock.content.Window.window : null
            return dock.isFloating && w && w !== shell && w.visible && dock.content.visible
                   && dock.content.width > 0 && dock.content.height > 0
        }, 5000, panel.id + " floats in its own window")
        const win = dock.content.Window.window
        if (panel.id === "inspector")
            tryVerify(() => dock.content.mode === "several" && dock.content.severalView !== null, 5000,
                      "the Inspector shows the three assets")
        // Its reads answered, and laid out.
        ShellScene.answerOpen(core, answered, scene)
        wait(50)
        ShellScene.answerOpen(core, answered, scene)

        checkParts(dock.content, win, panelFile(panel), notesFor(core), shell.noteContext(), panel.id, [shell])

        if (panel.id === "inspector")
            selectThree(shell.selection, true)
        // A panel the Default layout leaves closed opened floating, so it has no place to dock back
        // to: it is closed again.
        if (panel.area === "") {
            dock.forceClose()
            tryVerify(() => !dock.isOpen, 5000, panel.id + " closes again")
        } else {
            dock.isFloating = false
            tryVerify(() => dock.content.Window.window === shell, 5000, panel.id + " docks back")
        }
    }

    // Writes three assets of the shell's workspace into its Selection as the browser does, or none.
    function selectThree(selection, none) {
        const ofShown = row => Object.assign(row, {ref: row.ref.replace(/^lil:\/\/[^\/]+\//,
                                                                       "lil://" + shellCore.workspace.id + "/")})
        const rows = none ? [] : ["img_a", "img_b", "img_c"].map(id =>
            ofShown(Shapes.listRow(Shapes.assetSummary("sketchbook", id, {status: "approved", rating: 3}))))
        selection.refs = rows.map(r => r.ref)
        selection.rows = rows
        selection.active = rows.length > 0 ? rows[0].ref : ""
        selection.source = rows.length > 0 ? "project:sketchbook" : ""
        selection.scope = "grid"
        selection.selectionChanged()
    }

    function test_the_confirmation_window_is_pickable() { // spec: QA-097
        const core = createTemporaryObject(fakeComponent, tc)
        const card = ConfirmShapes.view({id: "cf_0000000000000201", tool: "first.tool",
                                         arguments: {path: "C:\\one"}})
        const w = createTemporaryObject(confirmComponent, tc, {core: core})
        verify(w)
        w.visible = true
        ConfirmShapes.answerLists(core, [card], [])
        tryVerify(() => w.list.loaded, 2000, "the lists are read")
        w.handleLaunchJson(JSON.stringify({intent: "open", focus: false, activate: false, kind: "confirm",
                                           id: card.id}))
        tryVerify(() => w.dialogOf(card.id), 2000, "the confirmation shows")
        const others = shell ? [shell] : []
        checkParts(w.contentItem, w, "apps/lil-ui-kit/qml/shell/ConfirmWindow.qml", notesFor(core),
                   {visiblePanels: [], window: {w: w.width, h: w.height, scale: 1}}, "the confirmation window",
                   others)
    }
}
