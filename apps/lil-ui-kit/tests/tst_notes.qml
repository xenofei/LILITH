// Region notes (APP-165, APP-156, P4c-R8, P4c-R9; Appendix J "Notes in Review and the Inspector"):
// adding one from Review's Loupe and Compare with A (a point, a rectangle, the whole picture), the
// editor (its counter, its keys, its errors), the note pins (where they sit, zoom and pan, their
// press, Shift+A, their hover text), the Inspector's Notes tab (the filter, the rows, every action
// from the keyboard), "Copy open notes as instructions", the hand-offs between the two panels
// (`showNote`), the workspace guard, hostile text and the accessibility walk. Review runs in a
// window of its own at the shell's 1280 x 800 and the Inspector in one at 420 x 900, each on its
// own FakeCore with the core's own shapes (CoreShapes.js); the note tools' errors that CoreShapes
// doesn't list are built here, with the core's categories.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as Scene

TestCase {
    id: tc
    name: "Notes"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string r1: "r_20261101_0900"
    readonly property string r2: "r_20261120_0900"
    readonly property string sha: "c".repeat(64)
    readonly property string placingLine: "Click for a point, or drag for a rectangle. Return: the whole picture. Esc cancels."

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

    Component {
        id: reviewHostComponent
        Window {
            id: host
            required property var core
            readonly property alias panel: panel
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            ReviewPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Review"
                shown: true
            }
        }
    }

    Component {
        id: inspectorHostComponent
        Window {
            id: host
            required property var core
            readonly property alias panel: panel
            width: 420
            height: 900
            visible: true
            color: Theme.bg

            InspectorPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Inspector"
            }
        }
    }

    // The PNG maker's window and canvas.
    Window {
        id: maker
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
        const file = TestFiles.newDir("notes") + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        png[name] = file
    }

    function initTestCase() {
        makePng("r1024", 1024, 683)
        makePng("t96", 96, 64)
    }

    function cleanup() {
        Thumbs.core = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function ref(id) {
        return ws + "p/" + id
    }

    function makeCore() {
        return createTemporaryObject(fakeComponent, tc)
    }

    function shellRecorder() {
        return Scene.shellStub()
    }

    function makeReview(core) {
        Thumbs.core = core
        const h = createTemporaryObject(reviewHostComponent, tc, {core: core})
        verify(h, "Review's window")
        h.panel.selection = selectionComponent.createObject(h)
        h.panel.shell = shellRecorder()
        h.requestActivate()
        tryVerify(() => h.active, 5000, "Review's window is active")
        return h.panel
    }

    function makeInspector(core) {
        Thumbs.core = core
        const h = createTemporaryObject(inspectorHostComponent, tc, {core: core})
        verify(h, "the Inspector's window")
        h.panel.selection = selectionComponent.createObject(h)
        h.panel.shell = shellRecorder()
        h.requestActivate()
        tryVerify(() => h.active, 5000, "the Inspector's window is active")
        tryVerify(() => h.panel.height > 0, 5000)
        h.panel.shown = true
        return h.panel
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function callsOf(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    function answer(core, c, outcome) {
        return core.respond(c.id, outcome)
    }

    // Types `text` key by key (a line break as Shift+Return).
    function keyClicks(text) {
        for (const ch of text) {
            if (ch === "\n")
                keyClick(Qt.Key_Return, Qt.ShiftModifier)
            else
                keyClick(ch)
        }
    }

    function nextCall(core, name) {
        let c = null
        tryVerify(() => (c = open(core, name)[0] || null) !== null, 3000, name + " is asked")
        return c
    }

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

    function findAll(item, name, out) {
        const list = out || []
        if (!item)
            return list
        if (item.objectName === name && item.visible)
            list.push(item)
        for (let i = 0; i < item.children.length; ++i)
            findAll(item.children[i], name, list)
        return list
    }

    function hex8(n) {
        return ("0000000" + n.toString(16)).slice(-8)
    }

    // A stored note as asset.get lists it.
    function note(n, target, extra) {
        return Object.assign({id: "n_" + hex8(n), target: target, text: "note " + n, state: "open", by: {kind: "owner"},
                              utc: "2026-12-01T00:00:00Z"}, extra || {})
    }

    // An error the note tools give, with the core's category and retry (lil_protocol::codes).
    function noteError(code, message, data) {
        const kinds = {"note.unknown": ["user_fixable", "after_resolve"], "note.limit": ["user_fixable", "after_resolve"],
                       "caller.not_allowed": ["declined", "never"], "params.invalid": ["user_fixable", "after_resolve"]}
        const e = {code: code, category: kinds[code][0], message: message, trace_id: "t_0123456789abcdef", retry: kinds[code][1]}
        if (data)
            e.data = data
        return {status: "error", error: e}
    }

    function takesRun(runId, created, n) {
        const files = []
        for (let t = 1; t <= n; ++t)
            files.push(Shapes.runFile(runId, "t" + t + ".png", {take: t, primary: true}))
        return Shapes.candidateRun(runId, "open", created, files)
    }

    function closedRun() {
        return Shapes.candidateRun(r1, "selected", "2026-11-01T09:00:00Z", [Shapes.runFile(r1, "a.png")],
                                   {selected: ["a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}})
    }

    // An open round r2 of three takes; 1.0.0 approved.
    function withTakes(id, notes) {
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id),
                                         {candidate_runs: [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 3)],
                                          version: "1.0.0", approved_version: "1.0.0", notes: notes || []}))
    }

    // No open round: 1.0.0 approved, its display file.
    function sealedWith(id, notes) {
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id),
                                         {candidate_runs: [closedRun()], runs_waiting: 0, version: "1.0.0",
                                          approved_version: "1.0.0", notes: notes || [],
                                          display: {path: "projects/p/assets/" + id + "/v1.0.0/a.png",
                                                    sha256: "a".repeat(64), media_kind: "image"}}))
    }

    // CoreShapes' asset (1.0.0 and 1.1.0 sealed, 1.1.0 approved, a round open) with `notes`.
    function twoVersions(id, notes) {
        return Shapes.tool(Shapes.assetGetResult("p", id, {notes: notes || []}))
    }

    function showAsset(core, panel, id, answerWith, view) {
        panel.showView({ref: ref(id), view: view || "grid"}, true)
        const get = nextCall(core, "asset.get")
        answer(core, get, answerWith)
        tryVerify(() => panel.detail.loaded, 3000, "the asset is in")
        wait(0)
    }

    // Answers every open thumbnail request ready with a made PNG, as the core does: an answer
    // above 512 px names the original, the r1024 PNG's size.
    function answerThumbs(core) {
        for (const c of open(core, "app/thumbs.request")) {
            const box = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
            const thumbs = (c.args.items || []).map(i => Object.assign(
                {path: i.path, sha256: sha, media_kind: "image", renderer: "image@2", state: "ready", px: box,
                 file: box <= 512 ? png.t96 : png.r1024}, box > 512 ? {original: {w: 1024, h: 683}} : {}))
            answer(core, c, {status: "ok", thumbs: thumbs})
        }
    }

    function loupeOn(core, panel, id, answerWith) {
        showAsset(core, panel, id, answerWith, "grid")
        panel.showView({ref: ref(id), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe, 2000, "the Loupe is made")
        return waitPicture(core, panel.loupe.zoomView)
    }

    function waitPicture(core, zoom) {
        tryVerify(() => {
            answerThumbs(core)
            return zoom.pictureState === "ready"
        }, 5000, "the picture shows")
        return zoom
    }

    // The asset read again after `notes_changed` on its topic, answered with `answerWith`.
    function notesChanged(core, panel, id, answerWith) {
        core.emit("asset:" + ref(id), "event", {kind: "notes_changed"})
        const get = nextCall(core, "asset.get")
        answer(core, get, answerWith)
        tryVerify(() => open(core, "asset.get").length === 0 && panel.detail.loaded, 3000)
        wait(0)
    }

    function overlayOf(zoom) {
        return find(zoom, "zoomOverlay")
    }

    function pins(zoom) {
        return findAll(overlayOf(zoom), "notePin")
    }

    function pinOf(zoom, id) {
        return pins(zoom).find(p => p.modelData.id === id) || null
    }

    // A placed point at the fraction (fx, fy) of the picture.
    function clickAt(editor, fx, fy) {
        mouseClick(editor, fx * editor.width, fy * editor.height)
    }

    function dragOn(editor, fx0, fy0, fx1, fy1) {
        const w = editor.width, h = editor.height
        mousePress(editor, fx0 * w, fy0 * h)
        for (let i = 1; i <= 5; ++i)
            mouseMove(editor, (fx0 + (fx1 - fx0) * i / 5) * w, (fy0 + (fy1 - fy0) * i / 5) * h, 10, Qt.LeftButton)
        mouseRelease(editor, fx1 * w, fy1 * h)
    }

    function near(a, b, what) {
        verify(Math.abs(a - b) < 0.01, what + ": " + a + " vs " + b)
    }

    // A with the keyboard on the picture: the editor placing.
    function startNote(panel) {
        keyClick(Qt.Key_A)
        tryVerify(() => !!panel.noteEditor, 2000, "A starts a note")
        // The panel's line shows and the picture is laid out again before a place is given.
        const e = panel.noteEditor
        waitForItemPolished(e)
        wait(50)
        return e
    }

    // Row `i` of the Notes list, once it is made.
    function rowAt(tab, i) {
        tryVerify(() => !!tab.list.itemAtIndex(i), 2000, "row " + i + " is made")
        return tab.list.itemAtIndex(i)
    }

    function notesTab(panel) {
        panel.showTab("notes")
        tryVerify(() => panel.tabPage("notes") !== null, 2000, "the Notes tab is made")
        return panel.tabPage("notes")
    }

    function inspectorRow(id) {
        return Shapes.listRow(Shapes.assetSummary("p", id))
    }

    function select(panel, id) {
        const s = panel.selection
        const r = inspectorRow(id)
        s.refs = [r.ref]
        s.rows = [r]
        s.active = r.ref
        s.source = "project:p"
        s.scope = "grid"
        s.selectionChanged()
    }

    function inspect(core, panel, id, answerWith) {
        select(panel, id)
        answer(core, nextCall(core, "asset.get"), answerWith)
        tryVerify(() => panel.detail.loaded && panel.canWrite, 3000, "the read is shown")
        wait(0)
    }

    function clipboardText() {
        const a = new Uint8Array(Clipboard.clipboardBytes("text/plain"))
        let s = ""
        for (let i = 0; i < a.length; ++i)
            s += String.fromCharCode(a[i])
        return decodeURIComponent(escape(s))
    }

    // ---- adding a note ------------------------------------------------------------------------

    function test_a_then_click_adds_a_point() { // spec: APP-165, P4c-R8
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        verify(!zoom.interactive, "the view stops panning while a note is placed")
        compare(editor.parent, overlayOf(zoom), "the layer is in the picture's overlay")
        compare(find(editor, "notePlacer").cursorShape, Qt.CrossCursor)
        compare(panel.message.text, placingLine)
        compare(editor.phase, "placing")
        clickAt(editor, 0.25, 0.5)
        compare(editor.phase, "editing")
        compare(editor.region.kind, "point")
        near(editor.region.x, 0.25, "x")
        near(editor.region.y, 0.5, "y")
        verify(find(editor, "noteProvisionalPin").visible, "the place is drawn")
        tryVerify(() => editor.field.activeFocus, 2000, "the field has the keyboard")
        keyClicks("Darken the sky")
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "note.add")
        compare(add.args, {project: "p", asset_id: "img_dock", target: {run_id: r2, file: "t1.png"},
                           region: editor.region, text: "Darken the sky"})
        verify(editor.busy, "busy while the call is out")
        keyClick(Qt.Key_Return)
        wait(20)
        compare(callsOf(core, "note.add").length, 1, "one call")
        answer(core, add, Shapes.tool({id: "n_00000001", open_notes: 1}))
        tryVerify(() => !panel.noteEditor, 2000, "the editor closes")
        verify(zoom.interactive, "the view pans again")
        tryVerify(() => zoom.activeFocus, 2000, "the keyboard is back on the picture")
        compare(pins(zoom).length, 0, "no pin before the re-read")
        notesChanged(core, panel, "img_dock",
                     withTakes("img_dock", [note(1, {run_id: r2, file: "t1.png"}, {text: "Darken the sky",
                                                                                   region: add.args.region})]))
        tryVerify(() => pins(zoom).length === 1, 2000, "the pin comes with the re-read")
        const pin = pins(zoom)[0]
        compare(pin.parent, overlayOf(zoom), "a pin is a direct child of the overlay")
        compare(find(pin, "notePinNumber").text, "1")
    }

    function test_a_then_drag_adds_a_rectangle() { // spec: APP-165, P4c-R8
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        // Dragged up and to the left: x and y are the top-left corner.
        dragOn(editor, 0.6, 0.45, 0.4, 0.3)
        compare(editor.phase, "editing")
        compare(editor.region.kind, "rect")
        near(editor.region.x, 0.4, "x")
        near(editor.region.y, 0.3, "y")
        near(editor.region.w, 0.2, "w")
        near(editor.region.h, 0.15, "h")
        verify(find(editor, "noteProvisionalOutline").visible)
        keyClicks("The rope")
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "note.add")
        compare(add.args.region, editor.region)
        compare(add.args.target, {run_id: r2, file: "t1.png"})
        answer(core, add, Shapes.tool({id: "n_00000002", open_notes: 1}))
        tryVerify(() => !panel.noteEditor)
        // Clamped into the picture, whichever way and however far it goes.
        const e2 = startNote(panel)
        const w = e2.width, h = e2.height
        for (const r of [e2.rectOf(-50, -40, w + 60, h + 70), e2.rectOf(w + 60, h + 70, w * 0.9, h * 0.8),
                         e2.rectOf(w / 3, h / 7, w * 1.0000003, h * 0.9999997)]) {
            verify(r.x >= 0 && r.y >= 0 && r.w >= 0 && r.h >= 0, JSON.stringify(r))
            verify(r.x + r.w <= 1 && r.y + r.h <= 1, "inside the picture: " + JSON.stringify(r))
        }
        const p = e2.pointAt(-5, h + 5)
        compare([p.x, p.y], [0, 1])
        // A click that moves less than the drag threshold is a point.
        mousePress(e2, w / 2, h / 2)
        mouseMove(e2, w / 2 + 1, h / 2 + 1, 10, Qt.LeftButton)
        mouseRelease(e2, w / 2 + 1, h / 2 + 1)
        compare(e2.region.kind, "point")
    }

    function test_return_with_nothing_placed_sends_no_region() { // spec: APP-165, APP-156
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        keyClick(Qt.Key_Return)
        compare(editor.phase, "editing")
        compare(editor.region, null)
        verify(!find(editor, "noteProvisionalPin").visible && !find(editor, "noteProvisionalOutline").visible)
        keyClicks("Warmer overall")
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "note.add")
        verify(!("region" in add.args), "no region: " + JSON.stringify(add.args))
        compare(add.args.text, "Warmer overall")
        // Shift+Return starts a new line; the text is trimmed.
        answer(core, add, Shapes.tool({id: "n_00000001", open_notes: 1}))
        tryVerify(() => !panel.noteEditor)
        startNote(panel)
        keyClick(Qt.Key_Enter)
        keyClicks("  one")
        keyClick(Qt.Key_Return, Qt.ShiftModifier)
        keyClicks("two  ")
        keyClick(Qt.Key_Enter)
        compare(nextCall(core, "note.add").args.text, "one\ntwo")
    }

    function test_escape_cancels() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        startNote(panel)
        keyClick(Qt.Key_Escape)
        verify(!panel.noteEditor, "placing cancelled")
        verify(zoom.interactive)
        tryVerify(() => zoom.activeFocus, 2000)
        // With text typed: Esc asks nothing.
        const editor = startNote(panel)
        clickAt(editor, 0.5, 0.5)
        keyClicks("not this")
        keyClick(Qt.Key_Escape)
        verify(!panel.noteEditor, "typing cancelled")
        verify(zoom.interactive)
        tryVerify(() => zoom.activeFocus, 2000, "the keyboard is back on the picture")
        compare(callsOf(core, "note.add").length, 0, "nothing sent")
        compare(findAll(overlayOf(zoom), "noteEditor").length, 0, "no layer left")
    }

    function test_the_counter_counts_code_points() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        keyClick(Qt.Key_Return)
        const counter = find(editor, "noteCounter")
        compare(counter.text, "0 of 2,000")
        verify(!editor.canSave, "empty")
        keyClick(Qt.Key_Return)
        keyClicks("   ")
        keyClick(Qt.Key_Return)
        compare(callsOf(core, "note.add").length, 0, "an empty or blank text isn't sent")
        editor.field.text = "\u{1F600}".repeat(2001)
        compare(editor.count, 2001)
        compare(counter.text, "2,001 of 2,000")
        compare(counter.color, Theme.danger)
        keyClick(Qt.Key_Return)
        wait(20)
        compare(callsOf(core, "note.add").length, 0, "over 2,000 isn't sent")
        editor.field.text = "\u{1F600}".repeat(2000)
        compare(editor.count, 2000, "2,000 astral characters are 4,000 UTF-16 units")
        compare(counter.color, Theme.textMuted)
        editor.field.cursorPosition = editor.field.length
        keyClick(Qt.Key_Return)
        compare(nextCall(core, "note.add").args.text, "\u{1F600}".repeat(2000))
    }

    function test_errors_limit_not_allowed_unknown() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        keyClick(Qt.Key_Return)
        keyClicks("Keep this")
        const cases = [
            [noteError("note.limit", "This asset has 500 notes, the most it can have.", {limit: 500}),
             "This asset already has 500 notes. Delete one to add another."],
            [noteError("params.invalid", "The target names no file of an open run."), "This picture can't take a note any more."],
            [noteError("caller.not_allowed", "Not allowed."), "LILITH didn't allow this."],
            [Shapes.refusal("asset.unknown", "There is no asset `img_dock`."), "There is no asset `img_dock`."]
        ]
        for (const [outcome, words] of cases) {
            keyClick(Qt.Key_Return)
            answer(core, nextCall(core, "note.add"), outcome)
            tryCompare(find(editor, "noteError"), "text", words)
            verify(panel.noteEditor === editor, "the editor stays open")
            verify(!editor.busy)
            compare(editor.text, "Keep this", "with its text")
            verify(editor.field.activeFocus, "and the keyboard")
            verify(!zoom.interactive)
        }
        compare(find(editor, "noteError").maximumLineCount, 1)

        // The Inspector's list: a note that is gone.
        const core2 = makeCore()
        const insp = makeInspector(core2)
        inspect(core2, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"})]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 1)
        tab.stateButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        answer(core2, nextCall(core2, "note.update"), noteError("note.unknown", "There is no note n_0000000a.", {id: "n_0000000a"}))
        tryCompare(insp.actions, "lineText", "That note is gone.")
        tab.stateButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        answer(core2, nextCall(core2, "note.update"), noteError("caller.not_allowed", "Not allowed."))
        tryCompare(insp.actions, "lineText", "LILITH didn't allow this.")
    }

    function test_the_picture_changing_ends_the_note() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        startNote(panel)
        keyClick(Qt.Key_Return)
        keyClicks("half a thought")
        panel.grid.move(1)
        tryVerify(() => !panel.noteEditor, 2000, "another take ends it")
        compare(panel.message.text, "The note wasn't saved: the picture changed.")
        verify(zoom.interactive)
        compare(callsOf(core, "note.add").length, 0)
        tryVerify(() => {
            answerThumbs(core)
            return zoom.pictureState === "ready" && zoom.activeFocus
        }, 3000, "the keyboard the editor held is back on the picture")
        // Nothing typed: nothing said.
        panel._say("")
        startNote(panel)
        panel.showView({ref: ref("img_dock"), view: "grid"}, false)
        tryVerify(() => !panel.noteEditor, 2000, "another view ends it")
        compare(panel.message.text, "")
        // The workspace guard: a workspace change ends it and nothing is sent.
        panel.showView({ref: ref("img_dock"), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe)
        const z2 = waitPicture(core, panel.loupe.zoomView)
        tryVerify(() => z2.activeFocus, 2000)
        startNote(panel)
        keyClick(Qt.Key_Return)
        keyClicks("elsewhere")
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        tryVerify(() => !panel.noteEditor, 2000, "the workspace change ends it")
        compare(callsOf(core, "note.add").length, 0, "nothing sent in another workspace")
    }

    function test_esc_while_a_save_is_out_does_nothing() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        keyClick(Qt.Key_Return)
        keyClicks("Keep this")
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "note.add")
        verify(editor.busy)
        keyClick(Qt.Key_Escape)
        verify(panel.noteEditor === editor, "the editor stays while the save is out")
        verify(editor.busy)
        verify(!zoom.interactive)
        answer(core, add, Shapes.tool({id: "n_00000001", open_notes: 1}))
        tryVerify(() => !panel.noteEditor, 2000, "the answer closes it")
        verify(zoom.interactive)
    }

    function test_a_saved_note_leaves_the_keyboard_where_it_went() { // spec: APP-165, APP-156
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        startNote(panel)
        keyClick(Qt.Key_Return)
        keyClicks("Sky")
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "note.add")
        // The owner moves the keyboard to the Loupe's Fit button before the answer.
        const fit = find(panel.loupe, "loupeFit")
        fit.forceActiveFocus(Qt.TabFocusReason)
        verify(fit.activeFocus)
        answer(core, add, Shapes.tool({id: "n_00000001", open_notes: 1}))
        tryVerify(() => !panel.noteEditor, 2000, "the answer closes the editor")
        wait(20)
        verify(fit.activeFocus, "the keyboard stays on Fit")
        verify(!zoom.activeFocus)
    }

    function test_a_save_that_fails_after_the_picture_changed_says_so() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        startNote(panel)
        keyClick(Qt.Key_Return)
        keyClicks("Sky")
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "note.add")
        panel.grid.move(1)
        tryVerify(() => !panel.noteEditor, 2000, "another take ends it")
        compare(panel.message.text, "", "nothing said while the save may still succeed")
        answer(core, add, noteError("note.limit", "This asset has 500 notes, the most it can have.", {limit: 500}))
        tryCompare(panel.message, "text", "The note wasn't saved: This asset has 500 notes, the most it can have.")
    }

    function test_a_drag_back_to_its_press_is_a_point() { // spec: APP-165, P4c-R8
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        // The press and release are given in the editor's size, so the picture and the editor
        // must have their final place and size first: the same over two polls in a row.
        let last = ""
        tryVerify(() => {
            const p = editor.mapToItem(null, 0, 0)
            const now = [zoom.pictureState, p.x, p.y, editor.width, editor.height].join()
            const same = now === last && zoom.pictureState === "ready" && editor.width > 0
            last = now
            return same
        }, 3000, "the picture and the editor are laid out")
        const w = editor.width, h = editor.height
        // One device pixel, in fractions of the picture.
        const px = 1 / (Math.min(w, h) * editor.Window.window.devicePixelRatio) + 1e-6
        const far = Qt.styleHints.startDragDistance * 4
        mousePress(editor, w / 2, h / 2)
        for (let i = 1; i <= 4; ++i)
            mouseMove(editor, w / 2 + far * i / 4, h / 2 + far * i / 4, 10, Qt.LeftButton)
        for (let i = 3; i >= 0; --i)
            mouseMove(editor, w / 2 + far * i / 4, h / 2 + far * i / 4, 10, Qt.LeftButton)
        mouseRelease(editor, w / 2, h / 2)
        compare(editor.region.kind, "point", "not a rectangle of no size: " + JSON.stringify(editor.region))
        verify(Math.abs(editor.region.x - 0.5) <= px, "x within a device pixel: " + editor.region.x)
        verify(Math.abs(editor.region.y - 0.5) <= px, "y within a device pixel: " + editor.region.y)
    }

    function test_a_on_compare_side_b() { // spec: APP-165, P4c-R8
        // Takes: side B's take.
        const core = makeCore()
        const panel = makeReview(core)
        showAsset(core, panel, "img_dock", withTakes("img_dock"))
        panel.showView({ref: ref("img_dock"), view: "compare"}, true)
        tryVerify(() => !!panel.compare)
        const cmp = panel.compare
        tryVerify(() => {
            answerThumbs(core)
            return cmp.zoomA.pictureState === "ready" && cmp.zoomB.pictureState === "ready"
        }, 5000)
        cmp.zoomB.forceActiveFocus(Qt.TabFocusReason)
        tryCompare(cmp, "activeSide", "b")
        tryVerify(() => {
            answerThumbs(core)
            return cmp.zoomB.pictureState === "ready" && cmp.zoomB.activeFocus
        }, 3000)
        const e = startNote(panel)
        compare(e.parent, overlayOf(cmp.zoomB), "on side B's picture")
        clickAt(e, 0.5, 0.5)
        keyClicks("On B")
        keyClick(Qt.Key_Return)
        compare(nextCall(core, "note.add").args.target, {run_id: r2, file: "t2.png"}, "side B's take")

        // Versions: side B's version.
        const core2 = makeCore()
        const panel2 = makeReview(core2)
        showAsset(core2, panel2, "img_dock", twoVersions("img_dock"))
        panel2.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel2.compare)
        const cmp2 = panel2.compare
        tryVerify(() => {
            answerThumbs(core2)
            return cmp2.zoomA.pictureState === "ready" && cmp2.zoomB.pictureState === "ready"
        }, 5000)
        cmp2.zoomB.forceActiveFocus(Qt.TabFocusReason)
        tryCompare(cmp2, "activeSide", "b")
        const e2 = startNote(panel2)
        compare(e2.parent, overlayOf(cmp2.zoomB))
        keyClick(Qt.Key_Return)
        keyClicks("Older")
        keyClick(Qt.Key_Return)
        compare(nextCall(core2, "note.add").args.target, {version: "1.0.0"}, "side B's version")
    }

    // ---- the pins -----------------------------------------------------------------------------

    function test_pins_follow_zoom_and_pan() { // spec: APP-165, P4c-R9
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", [
            note(10, take, {region: {kind: "point", x: 0.25, y: 0.5}}),
            note(11, take, {region: {kind: "rect", x: 0.4, y: 0.3, w: 0.2, h: 0.15}, by: {kind: "claude_code"}}),
            note(12, take, {state: "resolved", region: {kind: "point", x: 0.8, y: 0.2}}),
            note(13, take),
            note(14, {run_id: r2, file: "t2.png"}, {region: {kind: "point", x: 0.5, y: 0.5}})]))
        tryVerify(() => pins(zoom).length === 3, 2000, "a pin per note with a region on this take")
        const check = what => {
            const r = zoom.pictureRect
            for (const [id, fx, fy] of [["n_0000000a", 0.25, 0.5], ["n_0000000b", 0.4, 0.3], ["n_0000000c", 0.8, 0.2]]) {
                const c = find(pinOf(zoom, id), "notePinCircle")
                const at = c.mapToItem(zoom, c.width / 2, c.height / 2)
                verify(Math.abs(at.x - (r.x + fx * r.width)) < 1 && Math.abs(at.y - (r.y + fy * r.height)) < 1,
                       what + ": " + id + " at " + at + " in " + r)
                compare(c.width, find(pins(zoom)[0], "notePinCircle").width, what + ": a fixed size")
            }
            const outline = find(pinOf(zoom, "n_0000000b"), "notePinOutline")
            verify(Math.abs(outline.width - 0.2 * r.width) < 1 && Math.abs(outline.height - 0.15 * r.height) < 1, what + ": the outline")
        }
        check("fit")
        const size = find(pins(zoom)[0], "notePinCircle").width
        zoom.zoomAbout(zoom.width / 2, zoom.height / 2, 3)
        tryVerify(() => zoom.zoom > 2)
        check("zoomed")
        zoom.panBy(-80, 40)
        check("panned")
        compare(find(pins(zoom)[0], "notePinCircle").width, size, "pins don't scale")
        // Looks: filled while open, hollow once resolved; yours in the accent, an agent's in the warning colour.
        const c10 = find(pinOf(zoom, "n_0000000a"), "notePinCircle")
        const c11 = find(pinOf(zoom, "n_0000000b"), "notePinCircle")
        const c12 = find(pinOf(zoom, "n_0000000c"), "notePinCircle")
        compare([c10.color, c10.border.color], [Theme.accent, Theme.accent])
        compare([c11.color, c11.border.color], [Theme.warning, Theme.warning])
        compare([c12.color, c12.border.color], [Theme.bg, Theme.accent])
        compare(find(c12, "notePinNumber").color, Theme.accent)
        compare(find(c10, "notePinNumber").text, "10")
        verify(c10.width >= 20 && c10.width <= 24, "about 22 px: " + c10.width)
        verify(c10.Accessible.ignored, "hidden from the accessibility tree")
        verify(!pinOf(zoom, "n_0000000a").activeFocusOnTab, "no tab stop")
        // Shown on the take's picture only: another take, its own.
        panel.grid.move(1)
        tryVerify(() => {
            answerThumbs(core)
            return pins(zoom).length === 1 && pins(zoom)[0].modelData.id === "n_0000000e"
        }, 3000)
    }

    function test_a_pin_takes_its_press_and_the_outline_none() { // spec: APP-165, P4c-R9
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", [
            note(10, take, {region: {kind: "point", x: 0.5, y: 0.5}, text: "Darken the <b>sky</b>"}),
            note(11, take, {region: {kind: "rect", x: 0.1, y: 0.1, w: 0.3, h: 0.3}})]))
        tryVerify(() => pins(zoom).length === 2, 2000)
        zoom.zoomAbout(zoom.width / 2, zoom.height / 2, 2)
        tryVerify(() => zoom.zoom > 1.5)
        const before = [zoom.centreX, zoom.centreY]
        const circle = find(pinOf(zoom, "n_0000000a"), "notePinCircle")
        // A drag from a pin moves nothing.
        mousePress(circle, circle.width / 2, circle.height / 2)
        for (let i = 1; i <= 6; ++i)
            mouseMove(circle, circle.width / 2 + 15 * i, circle.height / 2 + 10 * i, 10, Qt.LeftButton)
        mouseRelease(circle, circle.width / 2 + 90, circle.height / 2 + 60)
        compare([zoom.centreX, zoom.centreY], before, "a press on a pin doesn't pan")
        compare(pinOf(zoom, "n_0000000a").modelData.region, {kind: "point", x: 0.5, y: 0.5}, "nor moves the note")
        // A click on a pin selects the note here and in the Inspector (which shows this asset),
        // the keyboard staying.
        panel.shell.docks = {inspector: {content: {assetRef: ref("img_dock")}}}
        const c2 = find(pinOf(zoom, "n_0000000a"), "notePinCircle")
        mouseClick(c2, c2.width / 2, c2.height / 2)
        tryCompare(panel, "selectedNoteId", "n_0000000a")
        compare(panel.shell.calls[panel.shell.calls.length - 1],
                {id: "inspector", method: "showNote", arg: {ref: ref("img_dock"), id: "n_0000000a"}, focus: false})
        verify(find(c2, "notePinSelected").visible, "the selected ring")
        compare(find(c2, "notePinSelected").border.color, Theme.focus)
        verify(!find(find(pinOf(zoom, "n_0000000b"), "notePinCircle"), "notePinSelected").visible)
        // Inside a rectangle, away from its circle, the picture still pans.
        const rect = pinOf(zoom, "n_0000000b")
        const calls = panel.shell.calls.length
        const from = rect.mapToItem(zoom, rect.width * 0.6, rect.height * 0.6)
        mousePress(zoom, from.x, from.y)
        for (let i = 1; i <= 6; ++i)
            mouseMove(zoom, from.x + 12 * i, from.y + 8 * i, 10, Qt.LeftButton)
        mouseRelease(zoom, from.x + 72, from.y + 48)
        verify(zoom.centreX !== before[0] || zoom.centreY !== before[1], "the outline takes no press: the view pans")
        compare(panel.shell.calls.length, calls, "and no note is picked")
        // Hover: the text and, on its own line, who wrote it, as plain text.
        const c3 = find(pinOf(zoom, "n_0000000a"), "notePinCircle")
        mouseMove(c3, c3.width / 2, c3.height / 2)
        const tipObj = findTip(c3)
        tryVerify(() => tipObj.visible, 3000, "the tooltip shows")
        compare(tipObj.text, "Darken the <b>sky</b>\nyou")
        compare(tipObj.contentItem.textFormat, Text.PlainText, "plain text")
    }

    // Second audit F-5: a pin clicked in Review on an asset the Inspector isn't showing (Review
    // shows one the browser's selection doesn't name) sends the Inspector nothing, so no ask waits
    // to fire later, and Review's line says so.
    function test_a_pin_on_an_asset_the_inspector_isnt_showing_says_so() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", [
            note(10, take, {region: {kind: "point", x: 0.5, y: 0.5}}),
            note(11, take, {region: {kind: "point", x: 0.2, y: 0.2}})]))
        tryVerify(() => pins(zoom).length === 2, 2000)
        const insp = makeInspector(core)
        panel.shell.docks = {inspector: {content: insp}}
        const toInspector = () => panel.shell.calls.filter(c => c.id === "inspector")
        const click = id => {
            const c = find(pinOf(zoom, id), "notePinCircle")
            mouseClick(c, c.width / 2, c.height / 2)
        }
        // The Inspector shows another asset.
        select(insp, "img_two")
        compare(insp.assetRef, ref("img_two"))
        click("n_0000000a")
        tryCompare(panel, "selectedNoteId", "n_0000000a")
        compare(panel.message.text, "The Inspector shows another asset.")
        compare(toInspector().length, 0, "nothing sent to the Inspector")
        verify(!insp._noteAsk, "no ask waits there")
        // Nor fires later, when that asset is selected.
        select(insp, "img_dock")
        verify(!insp._noteAsk)
        // It shows Review's asset: the note is sent, as before.
        click("n_0000000b")
        tryCompare(panel, "selectedNoteId", "n_0000000b")
        compare(toInspector(), [{id: "inspector", method: "showNote", arg: {ref: ref("img_dock"), id: "n_0000000b"},
                                 focus: false}])
        // It shows nothing (several selected): the line again, nothing sent.
        insp.selection.refs = [ref("img_dock"), ref("img_two")]
        insp.selection.active = ""
        insp.selection.selectionChanged()
        compare(insp.assetRef, "")
        panel.message.say("")
        click("n_0000000a")
        tryCompare(panel, "selectedNoteId", "n_0000000a")
        compare(panel.message.text, "The Inspector shows another asset.")
        compare(toInspector().length, 1)
    }

    // The PlainToolTip of a pin's circle (a QtObject in its data, not one of its children).
    function findTip(circle) {
        const data = circle.data
        for (let i = 0; i < data.length; ++i) {
            if (data[i].objectName === "notePinTip")
                return data[i]
        }
        return null
    }

    function test_shift_a_hides_and_shows() { // spec: APP-165, P4c-R9
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", [note(10, take, {region: {kind: "point", x: 0.5, y: 0.5}})]))
        tryVerify(() => zoom.activeFocus, 2000)
        tryVerify(() => pins(zoom).length === 1)
        verify(panel.notePinsShown, "shown at start")
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        verify(!panel.notePinsShown)
        compare(pins(zoom).length, 0)
        compare(panel.message.text, "Note pins hidden.")
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        compare(pins(zoom).length, 1)
        compare(panel.message.text, "Note pins shown.")
        // Adding a note turns them on.
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        startNote(panel)
        verify(panel.notePinsShown, "adding a note shows the pins")
        keyClick(Qt.Key_Escape)
        // In the Grid: Shift+A toggles the same flag; A sends nothing.
        keyClick(Qt.Key_G)
        tryVerify(() => panel.grid.activeFocus, 2000)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        verify(!panel.notePinsShown)
        compare(panel.message.text, "Note pins hidden.")
        keyClick(Qt.Key_A)
        verify(!panel.noteEditor)
        compare(panel.message.text, "Open the Loupe or Compare to add a note.")
        // In Survey alike.
        panel.showView({ref: ref("img_dock"), view: "survey"}, true)
        tryVerify(() => !!panel.survey)
        tryVerify(() => panel.survey.activeFocus || panel.activeFocus, 2000)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        verify(panel.notePinsShown)
        compare(panel.message.text, "Note pins shown.")
        keyClick(Qt.Key_A)
        verify(!panel.noteEditor)
        compare(panel.message.text, "Open the Loupe or Compare to add a note.")
        compare(findAll(panel.survey, "notePin").length, 0, "Survey shows no pins")
        // Compare: both sides, one flag.
        panel.showView({ref: ref("img_dock"), view: "compare"}, true)
        tryVerify(() => !!panel.compare)
        const cmp = panel.compare
        tryVerify(() => {
            answerThumbs(core)
            return cmp.zoomA.pictureState === "ready" && cmp.zoomB.pictureState === "ready"
        }, 5000)
        tryVerify(() => pins(cmp.zoomA).length === 1, 2000, "side A shows take 1's pin")
        compare(pins(cmp.zoomB).length, 0, "side B, take 2, has none")
        tryVerify(() => cmp.zoomA.activeFocus, 2000)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        compare(pins(cmp.zoomA).length, 0)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        compare(pins(cmp.zoomA).length, 1)
        compare(callsOf(core, "note.add").length, 0)
        compare(callsOf(core, "asset.mark").length, 0)
    }

    function test_a_works_on_a_sealed_version() { // spec: APP-165, P4c-R8
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_two", sealedWith("img_two", [
            note(10, {version: "1.0.0"}, {region: {kind: "point", x: 0.3, y: 0.3}})]))
        tryVerify(() => zoom.activeFocus, 2000)
        tryVerify(() => pins(zoom).length === 1, 2000, "the sealed version's pins")
        const editor = startNote(panel)
        clickAt(editor, 0.7, 0.2)
        keyClicks("Sky")
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "note.add")
        compare(add.args.target, {version: "1.0.0"})
        compare(add.args.asset_id, "img_two")
        answer(core, add, Shapes.tool({id: "n_0000000b", open_notes: 2}))
        tryVerify(() => !panel.noteEditor)

        // Compare of two versions: A on the active side, a version.
        const core2 = makeCore()
        const panel2 = makeReview(core2)
        showAsset(core2, panel2, "img_dock", twoVersions("img_dock", [note(10, {version: "1.0.0"}, {region: {kind: "point", x: 0.5, y: 0.5}})]))
        panel2.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel2.compare)
        const cmp = panel2.compare
        tryVerify(() => {
            answerThumbs(core2)
            return cmp.zoomA.pictureState === "ready" && cmp.zoomB.pictureState === "ready"
        }, 5000)
        // 1.0.0's open note is carried forward to 1.1.0: both sides show it.
        tryVerify(() => pins(cmp.zoomA).length === 1 && pins(cmp.zoomB).length === 1, 2000)
        tryVerify(() => cmp.zoomA.activeFocus, 2000)
        const e2 = startNote(panel2)
        compare(e2.parent, overlayOf(cmp.zoomA))
        keyClick(Qt.Key_Return)
        keyClicks("Brighter")
        keyClick(Qt.Key_Return)
        compare(nextCall(core2, "note.add").args.target, {version: "1.1.0"})
    }

    function test_typing_a_note_fires_no_key() { // spec: APP-165, APP-143
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => zoom.activeFocus, 2000)
        const editor = startNote(panel)
        const before = [panel.grid.currentRunId, panel.grid.currentTake]
        const keys = [Qt.Key_A, Qt.Key_P, Qt.Key_X, Qt.Key_U, Qt.Key_5, Qt.Key_Space, Qt.Key_N, Qt.Key_G]
        // While placing, before the place is given: the editor keeps every key.
        for (const k of keys)
            keyClick(k)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        wait(50)
        compare(callsOf(core, "asset.mark").length, 0, "no culling key while placing")
        compare(panel.shownView, "loupe", "no view key while placing")
        compare([panel.grid.currentRunId, panel.grid.currentTake], before)
        verify(panel.notePinsShown, "no note key while placing")
        verify(panel.noteEditor === editor, "the same editor, placing")
        compare(editor.phase, "placing")
        keyClick(Qt.Key_Return)
        for (const k of keys)
            keyClick(k)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        wait(50)
        compare(callsOf(core, "asset.mark").length, 0, "no culling key")
        compare(panel.shownView, "loupe", "no view key")
        compare(editor.text, "apxu5 nga", "every key typed, Space a space")
        compare([panel.grid.currentRunId, panel.grid.currentTake], before)
        verify(panel.notePinsShown, "no note key")
        verify(panel.noteEditor === editor, "the same editor")
        compare(callsOf(core, "note.add").length, 0)
    }

    function test_hostile_note_text() { // spec: APP-165, P4a-R8
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const long = "x".repeat(2000)
        const hostile = "<b>bold</b> <img src=\"x\"> \u202Eabc"
        const notes = [note(10, take, {region: {kind: "point", x: 0.5, y: 0.5}, text: hostile}),
                       note(11, take, {region: {kind: "point", x: 0.2, y: 0.2}, text: long}),
                       note(12, take, {region: {kind: "point", x: 0.7, y: 0.7}, by: {kind: "<i>bot</i>"}}),
                       note(13, take, {region: {kind: "point", x: 0.4, y: 0.6}, text: "line one\nline\u0007 two"})]
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", notes))
        tryVerify(() => pins(zoom).length === 4)
        const tip = findTip(find(pinOf(zoom, "n_0000000a"), "notePinCircle"))
        compare(tip.text, Core.shownText(hostile, 301) + "\nyou")
        compare(tip.contentItem.textFormat, Text.PlainText)
        compare(findTip(find(pinOf(zoom, "n_0000000b"), "notePinCircle")).text, "x".repeat(300) + "…\nyou",
                "the first 300 characters, then an ellipsis")
        compare(findTip(find(pinOf(zoom, "n_0000000c"), "notePinCircle")).text, "note 12\nagent \"<i>bot</i>\"", "an unknown author by its id")
        compare(find(pinOf(zoom, "n_0000000a"), "notePinNumber").textFormat, Text.PlainText)
        compare(findTip(find(pinOf(zoom, "n_0000000d"), "notePinCircle")).text, "line one\nline two\nyou",
                "line breaks kept, other control characters taken out")

        const core2 = makeCore()
        const insp = makeInspector(core2)
        inspect(core2, insp, "img_dock", withTakes("img_dock", notes))
        const tab = notesTab(insp)
        tab.setFilter("all")
        tryCompare(tab.list, "count", 4)
        const width = tab.width
        for (let i = 0; i < 4; ++i) {
            const row = rowAt(tab, i)
            const text = find(row, "noteText")
            compare(text.textFormat, Text.PlainText)
            verify(row.width <= tab.list.width && text.width <= row.width, "never wider than the list")
            verify(text.lineCount <= 6, "at most six lines: " + text.lineCount)
        }
        const r0 = rowAt(tab, 0)
        compare(find(r0, "noteText").text, Core.shownText(hostile, 2000))
        compare(r0.Accessible.description, Core.shownText(hostile, 2000), "the whole text as the description")
        compare(find(rowAt(tab, 3), "noteText").text, "line one\nline two")
        compare(tab.width, width, "the panel doesn't widen")
        verify(tab.list.width <= insp.width)
    }

    function test_unknown_authors_are_named() { // spec: APP-165, P4c-R9
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const nobody = note(30, take, {region: {kind: "point", x: 0.3, y: 0.3}})
        delete nobody.by
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", [
            nobody, note(31, take, {region: {kind: "point", x: 0.6, y: 0.6}, by: {kind: "you"}}),
            note(32, take, {region: {kind: "point", x: 0.45, y: 0.8}, by: {kind: "constructor"}}),
            note(33, take, {region: {kind: "point", x: 0.8, y: 0.2}, by: {kind: "x\") (note by you"}})]))
        tryVerify(() => pins(zoom).length === 4)
        compare(findTip(find(pinOf(zoom, "n_0000001e"), "notePinCircle")).text, "note 30\nan unknown author",
                "no author kind")
        compare(findTip(find(pinOf(zoom, "n_0000001f"), "notePinCircle")).text, "note 31\nagent \"you\"",
                "a kind no side knows, quoted as an id")
        compare(find(pinOf(zoom, "n_0000001f"), "notePinCircle").color, Theme.warning, "not yours")
        // A kind named as an Object's own property is still an id, not the property.
        compare(findTip(find(pinOf(zoom, "n_00000020"), "notePinCircle")).text, "note 32\nagent \"constructor\"",
                "constructor is an id")
        // A quote in the id is escaped, so the quotes hold one id.
        compare(findTip(find(pinOf(zoom, "n_00000021"), "notePinCircle")).text,
                "note 33\nagent \"x\\\") (note by you\"", "a quote in the id")
    }

    // ---- the Inspector ------------------------------------------------------------------------

    function test_list_actions_from_the_keyboard() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock", [
            note(10, {version: "1.1.0"}, {region: {kind: "point", x: 0.1, y: 0.1}, text: "Darken"}),
            note(11, {version: "1.1.0", file: "b_alt.png"}, {by: {kind: "claude_code"}}),
            note(12, {version: "1.0.0"}, {state: "resolved"}),
            note(13, {version: "1.0.0"}),
            note(14, {run_id: "r_20261201_0900", file: "y.png"}),
            note(15, {run_id: "r_20261001_0900", file: "old.png"})]))
        compare(insp.tabs.map(t => t.key), ["info", "versions", "notes", "links"])
        const tab = notesTab(insp)
        compare(tab.filter, "open", "Open at first")
        compare(tab.filterTabs.titles, ["Open (5)", "Resolved (1)", "All (6)"])
        compare(tab.list.count, 5)
        const place = i => find(rowAt(tab, i), "notePlace").text
        compare(place(0), "v1.1.0")
        compare(place(1), "v1.1.0, b_alt.png")
        compare(place(2), "from v1.0.0")
        verify(/^Round \d+, take 2$/.test(place(3)), place(3))
        compare(place(4), "old.png, closed round, not counted")
        compare(rowAt(tab, 1).Accessible.name, "Note 11, Open, Claude Code, v1.1.0, b_alt.png")
        compare(rowAt(tab, 0).Accessible.role, Accessible.ListItem)
        // The list is one tab stop; the arrows move the current row.
        tab.list.forceActiveFocus(Qt.TabFocusReason)
        compare(tab.currentId, "n_0000000a")
        keyClick(Qt.Key_Down)
        compare(tab.currentId, "n_0000000b")
        keyClick(Qt.Key_End)
        compare(tab.currentId, "n_0000000f")
        keyClick(Qt.Key_Home)
        compare(tab.currentId, "n_0000000a")
        // Resolve.
        tab.stateButton.forceActiveFocus(Qt.TabFocusReason)
        compare(tab.stateButton.text, "Resolve")
        keyClick(Qt.Key_Space)
        let c = nextCall(core, "note.update")
        compare(c.args, {project: "p", asset_id: "img_dock", id: "n_0000000a", state: "resolved"})
        answer(core, c, Shapes.tool({note: {}, open_notes: 4}))
        tryCompare(insp.actions, "lineText", "Note 10 resolved.")
        // Edit: Esc leaves, Enter saves.
        tab.editButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteEditField"), 2000)
        const field = find(rowAt(tab, 0), "noteEditField")
        tryVerify(() => field.activeFocus, 2000, "the field has the keyboard")
        compare(field.text, "Darken")
        keyClick(Qt.Key_Escape)
        compare(tab.editingId, "")
        tryVerify(() => tab.list.activeFocus, 2000, "back to the list")
        compare(callsOf(core, "note.update").length, 1)
        tab.editButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteEditField") && find(rowAt(tab, 0), "noteEditField").activeFocus, 2000)
        keyClicks(" more")
        keyClick(Qt.Key_Return, Qt.ShiftModifier)
        keyClicks("x  ")
        keyClick(Qt.Key_Return)
        c = nextCall(core, "note.update")
        compare(c.args, {project: "p", asset_id: "img_dock", id: "n_0000000a", text: "Darken more\nx"})
        answer(core, c, Shapes.tool({note: {}, open_notes: 4}))
        tryCompare(tab, "editingId", "")
        tryCompare(insp.actions, "lineText", "Note 10 changed.")
        // Delete asks first, in the row; Keep has the keyboard.
        tab.deleteButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(tab.confirmingId, "n_0000000a")
        wait(20)
        compare(callsOf(core, "note.remove").length, 0, "nothing sent before the answer")
        const keep = find(rowAt(tab, 0), "noteKeep")
        tryVerify(() => keep.activeFocus, 2000, "Keep has the keyboard")
        keyClick(Qt.Key_Space)
        compare(tab.confirmingId, "")
        tryVerify(() => tab.deleteButton.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteKeep") && find(rowAt(tab, 0), "noteKeep").activeFocus, 2000)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(find(rowAt(tab, 0), "noteConfirmDelete").activeFocus, "Shift+Tab reaches Delete")
        keyClick(Qt.Key_Space)
        c = nextCall(core, "note.remove")
        compare(c.args, {project: "p", asset_id: "img_dock", id: "n_0000000a"})
        answer(core, c, Shapes.tool({open_notes: 4}))
        tryCompare(insp.actions, "lineText", "Note 10 deleted.")
        // Show on the picture.
        tab.showButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(insp.shell.calls[insp.shell.calls.length - 1],
                {id: "review", method: "showNote", arg: {ref: ref("img_dock"), id: "n_0000000a"}, focus: true})
        // The filter, from the keyboard.
        tab.filterTabs.itemAt(0).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        compare(tab.filter, "resolved")
        compare(tab.list.count, 1)
        compare(tab.stateButton.text, "Reopen")
        tab.stateButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(nextCall(core, "note.update").args.state, "open")
    }

    function test_an_edit_survives_a_re_read() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        const darken = note(10, {version: "1.1.0"}, {text: "Darken"})
        inspect(core, insp, "img_dock", twoVersions("img_dock", [darken]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 1)
        tab.editButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteEditField") && find(rowAt(tab, 0), "noteEditField").activeFocus, 2000)
        keyClicks(" the sky")
        const before = find(rowAt(tab, 0), "noteEditField")
        // An agent's note comes meanwhile: the row being edited is kept.
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [darken, note(11, {version: "1.1.0"}, {by: {kind: "claude_code"}})]))
        tryCompare(tab.list, "count", 2)
        compare(tab.editingId, "n_0000000a")
        const field = find(rowAt(tab, 0), "noteEditField")
        verify(field === before, "the field is kept")
        compare(field.text, "Darken the sky", "the typed text stays")
        tryVerify(() => field.activeFocus, 2000, "the field keeps the keyboard")
        keyClicks("!")
        compare(field.text, "Darken the sky!", "typing goes on at the end")
        keyClick(Qt.Key_Return)
        compare(nextCall(core, "note.update").args.text, "Darken the sky!")
    }

    function test_an_edited_row_resolved_meanwhile_stays_in_the_list() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        const other = note(11, {version: "1.1.0"}, {text: "Other"})
        inspect(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {text: "Darken"}), other]))
        const tab = notesTab(insp)
        compare(tab.filter, "open")
        tryCompare(tab.list, "count", 2)
        tab.editButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteEditField") && find(rowAt(tab, 0), "noteEditField").activeFocus, 2000)
        keyClicks(" the sky")
        // An agent resolves note 10: the Open filter would hide the row being edited.
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [
            note(10, {version: "1.1.0"}, {text: "Darken", state: "resolved"}), other]))
        compare(tab.filter, "all", "the filter moves to All")
        compare(tab.editingId, "n_0000000a")
        compare(tab.currentId, "n_0000000a")
        const field = find(tab.list.currentItem, "noteEditField")
        verify(!!field, "the row is still being edited")
        compare(field.text, "Darken the sky", "with the text typed")
        tryVerify(() => field.activeFocus, 2000, "and the keyboard")
        keyClicks("!")
        keyClick(Qt.Key_Return)
        compare(nextCall(core, "note.update").args, {project: "p", asset_id: "img_dock", id: "n_0000000a", text: "Darken the sky!"})
    }

    function test_the_delete_question_survives_a_re_read() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        const darken = note(10, {version: "1.1.0"}, {text: "Darken"})
        inspect(core, insp, "img_dock", twoVersions("img_dock", [darken]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 1)
        tab.deleteButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteKeep") && find(rowAt(tab, 0), "noteKeep").activeFocus, 2000)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(find(rowAt(tab, 0), "noteConfirmDelete").activeFocus, "Delete has the keyboard")
        // A re-read that keeps the row.
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [darken, note(11, {version: "1.1.0"})]))
        tryCompare(tab.list, "count", 2)
        compare(tab.confirmingId, "n_0000000a")
        tryVerify(() => find(rowAt(tab, 0), "noteConfirmDelete").activeFocus, 2000, "Delete still has the keyboard")
        // Keep alike.
        keyClick(Qt.Key_Tab)
        verify(find(rowAt(tab, 0), "noteKeep").activeFocus)
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [darken]))
        tryCompare(tab.list, "count", 1)
        tryVerify(() => find(rowAt(tab, 0), "noteKeep").activeFocus, 2000, "Keep still has the keyboard")
        compare(callsOf(core, "note.remove").length, 0)
    }

    function test_esc_on_the_delete_question_keeps_the_note() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"})]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 1)
        tab.deleteButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteKeep") && find(rowAt(tab, 0), "noteKeep").activeFocus, 2000)
        keyClick(Qt.Key_Escape)
        compare(tab.confirmingId, "", "the question goes")
        tryVerify(() => tab.deleteButton.activeFocus, 2000, "the keyboard where Keep puts it")
        // From Delete of the question too.
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteKeep") && find(rowAt(tab, 0), "noteKeep").activeFocus, 2000)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(find(rowAt(tab, 0), "noteConfirmDelete").activeFocus)
        keyClick(Qt.Key_Escape)
        compare(tab.confirmingId, "")
        tryVerify(() => tab.deleteButton.activeFocus, 2000)
        wait(20)
        compare(callsOf(core, "note.remove").length, 0, "nothing deleted")
        compare(tab.list.count, 1)
    }

    // Edit on the current row, from the keyboard: the field, once it has the keyboard.
    function editCurrent(tab) {
        tab.editButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const field = () => tab.list.currentItem ? find(tab.list.currentItem, "noteEditField") : null
        tryVerify(() => !!field() && field().activeFocus, 2000, "the edit field has the keyboard")
        return field()
    }

    function test_a_closed_rounds_take_reads_as_closed() { // spec: APP-165
        const core = makeCore()
        const insp = makeInspector(core)
        // r1 is a closed round of the takes list; r2 is open.
        inspect(core, insp, "img_dock", withTakes("img_dock", [note(16, {run_id: r1, file: "a.png"}),
                                                               note(17, {run_id: r2, file: "t2.png"})]))
        const tab = notesTab(insp)
        tab.setFilter("all")
        tryCompare(tab.list, "count", 2)
        compare(find(rowAt(tab, 0), "notePlace").text, "a.png, closed round, not counted")
        verify(/^Round \d+, take 2$/.test(find(rowAt(tab, 1), "notePlace").text), find(rowAt(tab, 1), "notePlace").text)
    }

    function test_an_edit_ended_by_another_panel_says_so() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {text: "Darken"}),
                                                                 note(11, {version: "1.1.0"})]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 2)
        // Esc, and an edit with nothing typed, end silently.
        editCurrent(tab)
        keyClicks(" more")
        keyClick(Qt.Key_Escape)
        compare(tab.editingId, "")
        compare(insp.actions.lineText, "", "Esc says nothing")
        editCurrent(tab)
        insp.showNote({ref: ref("img_dock"), id: "n_0000000b"}, false)
        compare(tab.editingId, "")
        compare(insp.actions.lineText, "", "nothing typed: nothing said")
        // A pin's click in Review moves the current row while text is typed.
        tab.setCurrent(0)
        editCurrent(tab)
        keyClicks(" the sky")
        insp.showNote({ref: ref("img_dock"), id: "n_0000000b"}, false)
        compare(tab.currentId, "n_0000000b")
        compare(tab.editingId, "")
        compare(insp.actions.lineText, "Note 10's edit wasn't saved.")
        compare(callsOf(core, "note.update").length, 0)
    }

    function test_an_edit_whose_note_an_agent_deletes_says_so() { // spec: APP-165
        const core = makeCore()
        const insp = makeInspector(core)
        const eleven = note(11, {version: "1.1.0"})
        inspect(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {text: "Darken"}), eleven]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 2)
        editCurrent(tab)
        keyClicks(" the sky")
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [eleven]))
        compare(tab.editingId, "")
        compare(insp.actions.lineText, "Note 10's edit wasn't saved.")
    }

    function test_keys_wait_while_an_edit_is_saved() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {text: "Darken"}),
                                                                 note(11, {version: "1.1.0"})]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 2)
        const field = editCurrent(tab)
        keyClicks(" the sky")
        keyClick(Qt.Key_Return)
        const c = nextCall(core, "note.update")
        keyClick(Qt.Key_Escape)
        compare(tab.editingId, "n_0000000a", "Esc waits for the answer")
        keyClick(Qt.Key_Down)
        compare(tab.currentId, "n_0000000a", "Down waits for the answer")
        compare(tab.editingId, "n_0000000a")
        answer(core, c, noteError("note.limit", "This asset has 500 notes, the most it can have.", {limit: 500}))
        tryCompare(insp.actions, "lineText", "This asset already has 500 notes. Delete one to add another.")
        compare(tab.editingId, "n_0000000a", "the edit is still there")
        compare(tab.editDraft, "Darken the sky")
        compare(field.text, "Darken the sky")
    }

    function test_a_click_or_show_note_waits_while_an_edit_is_saved() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {text: "Darken"}),
                                                                 note(11, {version: "1.1.0"})]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 2)
        const field = editCurrent(tab)
        keyClicks(" the sky")
        keyClick(Qt.Key_Return)
        const c = nextCall(core, "note.update")
        const other = rowAt(tab, 1)
        // Each click waits for the tab's layout: while a polish is pending (the list not yet placed
        // under the filter bar), a click reaches no row at all.
        verify(waitForPolish(other.Window.window), "the layout is done")
        mouseClick(other, other.width * 3 / 4, other.height / 2)
        compare(tab.currentId, "n_0000000a", "a click on another row waits for the answer")
        compare(tab.editingId, "n_0000000a")
        insp.showNote({ref: ref("img_dock"), id: "n_0000000b"}, true)
        compare(tab.currentId, "n_0000000a", "so does Review's show note")
        compare(tab.editingId, "n_0000000a")
        verify(insp.actions.lineText.indexOf("wasn't saved") < 0, "nothing said yet: " + insp.actions.lineText)
        answer(core, c, noteError("note.limit", "This asset has 500 notes, the most it can have.", {limit: 500}))
        tryCompare(insp.actions, "lineText", "This asset already has 500 notes. Delete one to add another.")
        compare(tab.editingId, "n_0000000a", "the edit is still there")
        compare(tab.editDraft, "Darken the sky")
        compare(field.text, "Darken the sky")
        // After the answer a click moves as before.
        const again = rowAt(tab, 1)
        verify(waitForPolish(again.Window.window), "the layout is done")
        mouseClick(again, again.width * 3 / 4, again.height / 2)
        compare(tab.currentId, "n_0000000b", "the click works again")
    }

    function test_a_saved_edit_leaves_the_keyboard_where_it_went() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {text: "Darken"})]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 1)
        // The field still has the keyboard at the answer: the list takes it.
        editCurrent(tab)
        keyClicks("!")
        keyClick(Qt.Key_Return)
        answer(core, nextCall(core, "note.update"), Shapes.tool({note: {}, open_notes: 1}))
        tryCompare(tab, "editingId", "")
        tryVerify(() => tab.list.activeFocus, 2000, "the list")
        // The keyboard moved on before the answer: it stays there.
        editCurrent(tab)
        keyClicks("?")
        keyClick(Qt.Key_Return)
        const c = nextCall(core, "note.update")
        insp.focusTabs()
        const away = insp.Window.window.activeFocusItem
        verify(!!away && away !== tab.list, "moved away: " + away)
        answer(core, c, Shapes.tool({note: {}, open_notes: 1}))
        tryCompare(tab, "editingId", "", 2000, "the edit ends")
        wait(20)
        verify(away.activeFocus, "the keyboard stays where it went: " + insp.Window.window.activeFocusItem)
        compare(insp.actions.lineText, "Note 10 changed.")
    }

    function test_the_filter_keeps_the_keyboard_when_counts_change() { // spec: APP-165, APP-156
        const core = makeCore()
        const insp = makeInspector(core)
        const darken = note(10, {version: "1.1.0"})
        inspect(core, insp, "img_dock", twoVersions("img_dock", [darken]))
        const tab = notesTab(insp)
        tab.filterTabs.itemAt(0).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        compare(tab.filter, "resolved")
        verify(tab.filterTabs.itemAt(1).activeFocus)
        // New counts make the filter's tabs again.
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [darken, note(11, {version: "1.1.0"})]))
        tryCompare(tab.filterTabs, "titles", ["Open (2)", "Resolved (0)", "All (2)"])
        tryVerify(() => !!tab.filterTabs.itemAt(1) && tab.filterTabs.itemAt(1).activeFocus, 2000,
                  "the filter's current tab has the keyboard")
        compare(tab.filter, "resolved")
        keyClick(Qt.Key_Right)
        compare(tab.filter, "all", "Right moves to the next filter")
        verify(tab.filterTabs.itemAt(2).activeFocus)
        verify(tab.visible, "the Notes tab stays shown")
    }

    function test_empty_lists_say_so() { // spec: APP-165
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock"))
        const tab = notesTab(insp)
        compare(find(tab, "notesEmpty").text, "No notes on this asset.")
        verify(!tab.copyButton.enabled)
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [note(1, {version: "1.1.0"}, {state: "resolved"})]))
        compare(find(tab, "notesEmpty").text, "No open notes.")
        tab.setFilter("resolved")
        verify(!find(tab, "notesEmpty").visible)
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [note(1, {version: "1.1.0"})]))
        compare(find(tab, "notesEmpty").text, "No resolved notes.")
    }

    function test_notes_changed_updates_pins_list_and_badge() { // spec: APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock"))
        compare(pins(zoom).length, 0)
        notesChanged(core, panel, "img_dock", withTakes("img_dock", [note(10, take, {region: {kind: "point", x: 0.5, y: 0.5}})]))
        tryVerify(() => pins(zoom).length === 1, 2000, "a pin")
        notesChanged(core, panel, "img_dock", withTakes("img_dock", [note(10, take, {state: "resolved", region: {kind: "point", x: 0.5, y: 0.5}})]))
        tryCompare(find(pins(zoom)[0], "notePinCircle"), "color", Theme.bg)
        notesChanged(core, panel, "img_dock", withTakes("img_dock"))
        tryVerify(() => pins(zoom).length === 0, 2000, "gone")

        const core2 = makeCore()
        const insp = makeInspector(core2)
        inspect(core2, insp, "img_dock", withTakes("img_dock"))
        const tab = notesTab(insp)
        compare(tab.list.count, 0)
        notesChanged(core2, insp, "img_dock", withTakes("img_dock", [note(10, take), note(11, take, {by: {kind: "tether"}})]))
        tryCompare(tab.list, "count", 2)
        compare(tab.filterTabs.titles[0], "Open (2)")
        const badge = find(rowAt(tab, 1), "noteBadge")
        verify(!!badge, "the row's badge")
        compare(find(rowAt(tab, 0), "noteBadge").color, Theme.accent, "your badge")
        compare(badge.color, Theme.warning, "an agent's badge")
    }

    // F-2: a re-read with one note changed redraws that note only: the other rows and pins are the
    // same objects, and the changed one shows its change.
    function test_a_re_read_keeps_the_unchanged_rows_and_pins() { // spec: APP-165
        const take = {run_id: r2, file: "t1.png"}
        const notes = text => [note(10, take, {region: {kind: "point", x: 0.2, y: 0.5}}),
                               note(11, take, {region: {kind: "point", x: 0.5, y: 0.5}, text: text}),
                               note(12, take, {region: {kind: "point", x: 0.8, y: 0.5}})]
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", notes("Darken")))
        tryVerify(() => pins(zoom).length === 3, 2000, "three pins")
        const pinsBefore = ["n_0000000a", "n_0000000b", "n_0000000c"].map(id => pinOf(zoom, id))
        notesChanged(core, panel, "img_dock", withTakes("img_dock", notes("Darken the sky")))
        tryVerify(() => findTip(find(pinOf(zoom, "n_0000000b"), "notePinCircle")).text === "Darken the sky\nyou", 2000,
                  "the changed pin shows its change")
        verify(pinOf(zoom, "n_0000000a") === pinsBefore[0], "an unchanged pin is the same object")
        verify(pinOf(zoom, "n_0000000c") === pinsBefore[2], "an unchanged pin is the same object")

        const core2 = makeCore()
        const insp = makeInspector(core2)
        inspect(core2, insp, "img_dock", withTakes("img_dock", notes("Darken")))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 3)
        const rowsBefore = [rowAt(tab, 0), rowAt(tab, 1), rowAt(tab, 2)]
        notesChanged(core2, insp, "img_dock", withTakes("img_dock", notes("Darken the sky")))
        tryCompare(find(rowAt(tab, 1), "noteText"), "text", "Darken the sky")
        verify(rowAt(tab, 0) === rowsBefore[0], "an unchanged row is the same object")
        verify(rowAt(tab, 2) === rowsBefore[2], "an unchanged row is the same object")
        compare(tab.list.count, 3)
    }

    // F-2: after each answer, the rows and the pins are its notes, in its order (review L-2); the
    // notes that only moved keep their rows and pins (review L-5).
    function test_a_re_read_shows_the_answers_notes_in_order_data() {
        return [{tag: "an id twice, then once", first: [10, 11, 10], then: [10, 11]},
                {tag: "a new order", first: [10, 11, 12], then: [12, 10, 11], moved: true}]
    }

    function test_a_re_read_shows_the_answers_notes_in_order(data) { // spec: APP-165
        const take = {run_id: r2, file: "t1.png"}
        const notes = ns => ns.map(n => note(n, take, {region: {kind: "point", x: 0.2 * (n - 9), y: 0.5}}))
        const ids = ns => ns.map(n => "n_" + hex8(n)).join(" ")
        const core = makeCore()
        const panel = makeReview(core)
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", notes(data.first)))
        const pinIds = () => pins(zoom).map(p => p.modelData.id).join(" ")
        tryVerify(() => pinIds() === ids(data.first), 2000, "the first answer's pins")
        const pinsBefore = {}
        for (const p of pins(zoom))
            pinsBefore[p.modelData.id] = p
        notesChanged(core, panel, "img_dock", withTakes("img_dock", notes(data.then)))
        tryVerify(() => pinIds() === ids(data.then), 2000, "the pins follow the answer")
        compare(pinIds(), ids(data.then))
        for (const p of data.moved ? pins(zoom) : [])
            verify(p === pinsBefore[p.modelData.id], "a moved pin is the same object: " + p.modelData.id)

        const core2 = makeCore()
        const insp = makeInspector(core2)
        inspect(core2, insp, "img_dock", withTakes("img_dock", notes(data.first)))
        const tab = notesTab(insp)
        const rowIds = () => {
            const out = []
            for (let i = 0; i < tab.list.count; i++)
                out.push(rowAt(tab, i).note.id)
            return out.join(" ")
        }
        tryVerify(() => rowIds() === ids(data.first), 2000, "the first answer's rows")
        const rowsBefore = {}
        for (let i = 0; i < tab.list.count; i++)
            rowsBefore[rowAt(tab, i).note.id] = rowAt(tab, i)
        notesChanged(core2, insp, "img_dock", withTakes("img_dock", notes(data.then)))
        tryVerify(() => rowIds() === ids(data.then), 2000, "the rows follow the answer")
        compare(rowIds(), ids(data.then))
        for (let i = 0; data.moved && i < tab.list.count; i++)
            verify(rowAt(tab, i) === rowsBefore[rowAt(tab, i).note.id], "a moved row is the same object: " + i)
    }

    function test_copy_open_notes_as_instructions() { // spec: APP-165
        const core = makeCore()
        const insp = makeInspector(core)
        inspect(core, insp, "img_dock", twoVersions("img_dock", [
            note(10, {version: "1.1.0"}, {region: {kind: "point", x: 0.12, y: 0.08}, text: "Darken the sky"}),
            note(11, {version: "1.1.0"}, {region: {kind: "rect", x: 0.4, y: 0.3, w: 0.2, h: 0.15},
                                          text: "The rope \u00e9\u{1F600} is cut.\nMend it.", by: {kind: "claude_code"}}),
            note(12, {version: "1.1.0"}, {state: "resolved", text: "Fixed already"})]))
        const tab = notesTab(insp)
        verify(tab.copyButton.enabled)
        tab.copyButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const want = "On version 1.1.0:\n"
                     + "10. top left (12% across, 8% down): Darken the sky\n"
                     + "11. centre (40% to 60% across, 30% to 45% down): The rope \u00e9\u{1F600} is cut.\n"
                     + "   Mend it. (note by Claude Code)"
        compare(clipboardText(), want)
        compare(String(insp.detail.openNotesText()), want)
        compare(insp.actions.lineText, "Copied 2 notes.")
        compare(callsOf(core, "note.update").length + callsOf(core, "note.add").length, 0, "nothing written")
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {text: "Only"})]))
        keyClick(Qt.Key_Space)
        compare(clipboardText(), "On version 1.1.0:\n10. whole picture: Only")
        compare(insp.actions.lineText, "Copied 1 note.")
        // Off with no open note that counts.
        notesChanged(core, insp, "img_dock", twoVersions("img_dock", [note(10, {version: "1.1.0"}, {state: "resolved"}),
                                                                       note(11, {run_id: "r_20261001_0900", file: "old.png"})]))
        verify(!tab.copyButton.enabled, "off with no open counted note")
    }

    // ---- the hand-offs ------------------------------------------------------------------------

    function test_review_show_note() { // spec: APP-165, P4c-R8
        const core = makeCore()
        const panel = makeReview(core)
        const take2 = {run_id: r2, file: "t2.png"}
        const notes = [note(10, take2, {region: {kind: "point", x: 0.5, y: 0.5}}), note(11, take2),
                       note(12, {version: "1.0.0"}, {region: {kind: "point", x: 0.5, y: 0.5}}),
                       note(13, {run_id: r1, file: "a.png"})]
        // Asked before the asset is read: it waits for the read.
        panel.notePinsShown = false
        panel.showNote({ref: ref("img_dock"), id: "n_0000000a"}, true)
        answer(core, nextCall(core, "asset.get"), withTakes("img_dock", notes))
        tryCompare(panel, "shownView", "loupe")
        tryVerify(() => !!panel.loupe)
        compare([panel.grid.currentRunId, panel.grid.currentTake], [r2, 2], "the Loupe on the note's take")
        verify(panel.notePinsShown, "the pins on")
        compare(panel.selectedNoteId, "n_0000000a")
        const zoom = waitPicture(core, panel.loupe.zoomView)
        tryVerify(() => pins(zoom).length === 1 && find(find(pins(zoom)[0], "notePinCircle"), "notePinSelected").visible, 2000)
        tryVerify(() => zoom.activeFocus, 2000, "with focus, the picture takes the keyboard")
        // The whole picture.
        panel.showNote({ref: ref("img_dock"), id: "n_0000000b"}, false)
        tryCompare(panel.message, "text", "This note is on the whole picture.")
        compare(panel.selectedNoteId, "n_0000000b")
        // A version while a round is open, a take of a closed round: changes nothing.
        panel.grid.move(-1)
        for (const id of ["n_0000000c", "n_0000000d"]) {
            panel._say("")
            panel.showNote({ref: ref("img_dock"), id: id}, false)
            tryCompare(panel.message, "text", "Review can't show that note's picture here.")
            compare(panel.grid.currentTake, 1, "nothing changed")
        }
        panel.showNote({ref: ref("img_dock"), id: "n_00000099"}, false)
        tryCompare(panel.message, "text", "That note is gone.")
        // Malformed, and of another workspace: one warning, nothing else.
        ignoreWarning("Review: showNote needs an asset of this workspace and a note's id, so it is ignored.")
        panel.showNote({ref: ref("img_dock")}, false)
        ignoreWarning("Review: showNote needs an asset of this workspace and a note's id, so it is ignored.")
        panel.showNote({ref: "lil://fedcba9876543210/p/img_dock", id: "n_0000000a"}, false)
        compare(panel.grid.currentTake, 1)

        // A version with no open round: the Loupe on the approved version.
        const core2 = makeCore()
        const panel2 = makeReview(core2)
        showAsset(core2, panel2, "img_two", sealedWith("img_two", [note(12, {version: "1.0.0"}, {region: {kind: "point", x: 0.5, y: 0.5}}),
                                                                    note(14, {version: "1.0.0", file: "other.png"})]))
        panel2.showNote({ref: ref("img_two"), id: "n_0000000c"}, false)
        tryCompare(panel2, "shownView", "loupe")
        compare(panel2.selectedNoteId, "n_0000000c")
        tryVerify(() => !!panel2.loupe && !!panel2.loupe.sealed)
        // A note on another file of the version: no picture here.
        panel2.showNote({ref: ref("img_two"), id: "n_0000000e"}, false)
        tryCompare(panel2.message, "text", "Review can't show that note's picture here.")

        // Waiting, then dropped by a workspace change.
        const core3 = makeCore()
        const panel3 = makeReview(core3)
        panel3.showNote({ref: ref("img_dock"), id: "n_0000000a"}, false)
        nextCall(core3, "asset.get")
        core3.applyState({connection: "connecting"})
        core3.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        verify(!panel3._noteAsk, "dropped by the workspace change")
    }

    function test_inspector_show_note() { // spec: APP-165
        const core = makeCore()
        const insp = makeInspector(core)
        const notes = [note(10, {version: "1.1.0"}), note(11, {version: "1.1.0"}, {state: "resolved"})]
        // Not shown yet: it waits for the asset.
        insp.showNote({ref: ref("img_dock"), id: "n_0000000b"}, false)
        inspect(core, insp, "img_dock", twoVersions("img_dock", notes))
        tryVerify(() => insp.tabPage("notes") !== null && insp.tabPage("notes").visible, 2000, "the Notes tab opens")
        const tab = insp.tabPage("notes")
        compare(tab.filter, "all", "the filter moves to All for a resolved note")
        compare(tab.currentId, "n_0000000b")
        verify(!tab.list.activeFocus, "the keyboard stays where it was")
        // With focus.
        insp.showNote({ref: ref("img_dock"), id: "n_0000000a"}, true)
        compare(tab.currentId, "n_0000000a")
        compare(tab.filter, "all", "the filter stays where the note is listed")
        tryVerify(() => tab.list.activeFocus, 2000)
        // Unknown.
        insp.showNote({ref: ref("img_dock"), id: "n_00000099"}, false)
        compare(insp.actions.lineText, "That note is gone.")
        // Another workspace, malformed: one warning.
        ignoreWarning("Inspector: showNote needs an asset of this workspace and a note's id, so it is ignored.")
        insp.showNote({ref: "lil://fedcba9876543210/p/img_dock", id: "n_0000000a"}, false)
        ignoreWarning("Inspector: showNote needs an asset of this workspace and a note's id, so it is ignored.")
        insp.showNote({ref: ref("img_dock"), id: 7}, false)
        // Waiting for another asset, dropped when a third is shown instead.
        insp.showNote({ref: ref("img_two"), id: "n_0000000a"}, false)
        verify(!!insp._noteAsk)
        select(insp, "img_three")
        verify(!insp._noteAsk, "dropped when another asset is shown")
        // Waiting, dropped by a workspace change.
        insp.showNote({ref: ref("img_two"), id: "n_0000000a"}, false)
        verify(!!insp._noteAsk)
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        verify(!insp._noteAsk, "dropped by the workspace change")
    }

    // ---- accessibility ------------------------------------------------------------------------

    function test_a11y() { // spec: APP-156, APP-165
        const core = makeCore()
        const panel = makeReview(core)
        const take = {run_id: r2, file: "t1.png"}
        const zoom = loupeOn(core, panel, "img_dock", withTakes("img_dock", [
            note(10, take, {region: {kind: "point", x: 0.5, y: 0.5}}),
            note(11, take, {region: {kind: "rect", x: 0.1, y: 0.1, w: 0.2, h: 0.2}})]))
        tryVerify(() => pins(zoom).length === 2)
        tryVerify(() => zoom.activeFocus, 2000)
        compare(walk.report(panel), [], "the Loupe with pins")
        const editor = startNote(panel)
        compare(walk.report(panel), [], "while placing")
        compare(editor.Accessible.name, "New note")
        verify(walk.tabChain(panel).indexOf(editor) >= 0)
        keyClick(Qt.Key_Return)
        tryVerify(() => editor.field.activeFocus)
        compare(walk.report(panel), [], "while typing")
        compare(editor.field.Accessible.name, "Note text")

        const core2 = makeCore()
        const insp = makeInspector(core2)
        inspect(core2, insp, "img_dock", withTakes("img_dock", [note(10, take), note(11, take, {state: "resolved"})]))
        const tab = notesTab(insp)
        tryCompare(tab.list, "count", 1)
        compare(walk.report(insp), [], "the Notes tab")
        tab.editButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteEditField"))
        compare(walk.report(insp), [], "editing a note")
        keyClick(Qt.Key_Escape)
        tab.deleteButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !!find(rowAt(tab, 0), "noteKeep"))
        compare(walk.report(insp), [], "asking before a delete")
    }
}
