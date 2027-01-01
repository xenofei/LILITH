// Review's Loupe view and Grid's quick look (APP-112, APP-143, APP-156, APP-163, APP-038; P4c-R8,
// P4c-R14, P4c-R16, P4c-R27; Appendix J "Review", "Shortcut map", "Thumbnails in the panels"): the
// current take large in a ZoomView, shared with the Grid view; the keys (the culling keys with
// `review_view: "loupe"`, Left and Right, Home and End); the filmstrip of the round (lazy cells,
// its names); the line and its buttons (also at Speed); the view kept across takes (also over quick
// moves), a held Right asking for the first and the last take, reset on another
// asset, kept behind another tab; the sizes the takes ask; the keyboard back after Sign off or
// Override; a sealed version's display file; the icon state; Space held in Grid; the Speed / Quality
// setting read at each open; plain text for hostile names; the accessibility walk (also with Space
// held). The panel runs in a window of its own at the shell's
// 1280 x 800, on FakeCore and the core's own shapes (CoreShapes.js), with the real Thumbs answered
// with PNGs made here.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "../qml/panels/review/TakeRoles.js" as TakeRoles

TestCase {
    id: tc
    name: "ReviewLoupe"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string r1: "r_20261101_0900"
    readonly property string r2: "r_20261120_0900"
    readonly property string r3: "r_20261201_0900"
    readonly property string sha: "c".repeat(64)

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

    Component {
        id: shellComponent
        QtObject {
            property var opened: []
            function openPanelOn(id, method, arg, focus) {
                opened = opened.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property string stateDir: ""
            readonly property alias panel: panel
            readonly property alias outside: outside
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            Item {
                id: outside
                width: 1
                height: 1
            }

            ReviewPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Review"
                shown: true
                stateDir: host.stateDir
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

    property var host: null

    function makePng(name, w, h) {
        const file = TestFiles.newDir("loupe") + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        png[name] = file
    }

    // The 512 tier's box at this screen's scale.
    readonly property int speedBox: Math.min(2048, Math.round(512 * Math.max(100, Math.min(400, Math.round(Screen.devicePixelRatio * 100))) / 100))

    function initTestCase() {
        makePng("r1024", 1024, 683)
        makePng("t96", 96, 64)
        // A 512-tier render of a 3:2 picture: its long side is the box.
        makePng("s512", speedBox, Math.round(speedBox * 2 / 3))
    }

    // The smallest of the fixed large sizes that covers `px` device pixels.
    function cover(px) {
        return px <= 1024 ? 1024 : px <= 2048 ? 2048 : 4096
    }

    function cleanup() {
        Thumbs.fallbackMs = 15000
        Thumbs.core = null
        host = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function ref(id) {
        return ws + "p/" + id
    }

    function makeCore() {
        return createTemporaryObject(fakeComponent, tc)
    }

    function makePanel(core, stateDir) {
        Thumbs.core = core
        const h = createTemporaryObject(hostComponent, tc, {core: core, stateDir: stateDir || ""})
        verify(h, "the panel's window")
        h.panel.selection = selectionComponent.createObject(h)
        h.panel.shell = shellComponent.createObject(h)
        h.requestActivate()
        tryVerify(() => h.active, 5000, "the panel's window is active")
        tc.host = h
        return h.panel
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function callsOf(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    function markArgs(core) {
        return callsOf(core, "asset.mark").map(c => c.args)
    }

    function thumbAsks(core) {
        return callsOf(core, "app/thumbs.request").map(c => c.args)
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

    function takesRun(runId, created, n, flags, ratings, extra, names) {
        const files = []
        for (let t = 1; t <= n; ++t) {
            const f = {take: t, primary: true}
            if (flags && flags[t])
                f.flag = flags[t]
            if (ratings && ratings[t])
                f.rating = ratings[t]
            files.push(Shapes.runFile(runId, names && names[t] ? names[t] : "t" + t + ".png", f))
        }
        return Shapes.candidateRun(runId, "open", created, files, extra)
    }

    function closedRun() {
        return Shapes.candidateRun(r1, "selected", "2026-11-01T09:00:00Z", [Shapes.runFile(r1, "a.png")],
                                   {selected: ["a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}})
    }

    function detailOf(id, runs, over) {
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id),
                                         {candidate_runs: runs, version: "1.0.0", approved_version: "1.0.0"}, over || {}))
    }

    // Round 2: four takes (take 3 picked and rated 4); round 3: two takes.
    function twoRounds(id) {
        return detailOf(id, [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {3: "pick"}, {3: 4}),
                             takesRun(r3, "2026-12-01T09:00:00Z", 2)])
    }

    // No open round: 1.0.0 approved, its display file.
    function sealedOnly(id) {
        return detailOf(id, [closedRun()], {display: {path: "projects/p/assets/" + id + "/v1.0.0/a.png", sha256: "a".repeat(64),
                                                       media_kind: "image"}})
    }

    function takePath(id, runId, name) {
        return "projects/p/assets/" + id + "/candidates/" + runId + "/" + name
    }

    function showAsset(core, panel, id, answer, view) {
        panel.showView({ref: ref(id), view: view || "grid"}, true)
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "the asset is read")
        core.respond(open(core, "asset.get")[0].id, answer)
        tryVerify(() => panel.detail.loaded, 3000, "the asset is in")
        wait(0)
    }

    // Answers every open thumbnail request ready with a made PNG (or `state` for `path`), as the
    // core does: a ready answer above 512 px names the original, the r1024 PNG's size.
    function answerThumbs(core, only, state) {
        for (const c of open(core, "app/thumbs.request")) {
            const box = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
            const thumbs = (c.args.items || []).map(i => {
                const st = only && i.path === only ? state : "ready"
                const v = {path: i.path, sha256: sha, media_kind: "image", renderer: st === "icon" ? "icon@1" : "image@2",
                           state: st, px: box}
                if (st === "ready")
                    v.file = c.args.tier === 512 ? png.s512 : box <= 512 ? png.t96 : png.r1024
                if (st === "ready" && box > 512)
                    v.original = {w: 1024, h: 683}
                return v
            })
            core.respond(c.id, {status: "ok", thumbs: thumbs})
        }
    }

    // Loupe shown on `id` (its read answered) with its picture ready.
    function loupeOn(core, panel, id, answer) {
        showAsset(core, panel, id, answer || twoRounds(id), "grid")
        panel.showView({ref: ref(id), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe, 2000, "the Loupe is made")
        return waitPicture(core, panel)
    }

    function waitPicture(core, panel) {
        const zoom = panel.loupe.zoomView
        tryVerify(() => {
            answerThumbs(core)
            return zoom.pictureState === "ready"
        }, 5000, "the picture shows")
        return zoom
    }

    function current(panel) {
        return [panel.grid.currentRunId, panel.grid.currentTake]
    }

    function answerMarks(core) {
        for (let n = 0; n < 100 && open(core, "asset.mark").length > 0; ++n) {
            for (const c of open(core, "asset.mark"))
                core.respond(c.id, Shapes.markResult(0, null))
        }
    }

    // ---- the views ----------------------------------------------------------------------------

    function test_loupe_and_grid_share_the_current_take() { // spec: APP-112, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        compare(panel.views, ["grid", "loupe", "compare", "survey"])
        verify(!panel.loupe, "a closed Loupe costs nothing")
        compare(findAll(panel, "loupeView").length, 0)
        panel.grid.forceActiveFocus()
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        compare(current(panel), [r2, 3])
        keyClick(Qt.Key_E)
        compare(panel.shownView, "loupe")
        tryVerify(() => !!panel.loupe, 2000)
        verify(!panel.grid.visible, "the grid is hidden")
        tryVerify(() => panel.loupe.zoomView.activeFocus, 2000, "the picture takes the keyboard")
        compare(panel.loupe.zoomView.path, takePath("img_dock", r2, "t3.png"))
        // Moved in Loupe, the grid's current take moves.
        keyClick(Qt.Key_Right)
        compare(current(panel), [r2, 4])
        tryCompare(panel.loupe.zoomView, "path", takePath("img_dock", r2, "t4.png"))
        keyClick(Qt.Key_G)
        tryVerify(() => panel.grid.visible && panel.grid.activeFocus, 2000, "back in Grid, the grid has the keyboard")
        compare(current(panel), [r2, 4])
        verify(!panel.loupe, "the Loupe is gone")
        // Moved in Grid, Loupe opens on it.
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_E)
        tryVerify(() => !!panel.loupe)
        tryCompare(panel.loupe.zoomView, "path", takePath("img_dock", r2, "t3.png"))
        compare(panel.selection.scope, "active", "Loupe writes the active scope")
    }

    function test_loupe_keys_send_review_view_loupe() { // spec: APP-143, P4c-R8
        const core = makeCore()
        const panel = makePanel(core)
        loupeOn(core, panel, "img_dock")
        tryVerify(() => panel.loupe.zoomView.activeFocus, 2000)
        const keys = [[Qt.Key_P, 0, {flag: "pick"}], [Qt.Key_X, 0, {flag: "reject"}], [Qt.Key_U, 0, {flag: null}],
                      [Qt.Key_3, 0, {rating: 3}], [Qt.Key_0, 0, {rating: 0}]]
        for (const [key, mods, want] of keys) {
            keyClick(key, mods)
            answerMarks(core)
            compare(markArgs(core).pop(), Object.assign({project: "p", asset_id: "img_dock", run_id: r2, take: 1}, want,
                                                       {review_view: "loupe"}))
        }
        // Shift+P and Shift+X flag and move the Loupe on.
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        answerMarks(core)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick", review_view: "loupe"})
        compare(current(panel), [r2, 2])
        tryCompare(panel.loupe.zoomView, "path", takePath("img_dock", r2, "t2.png"))
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        answerMarks(core)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 2, flag: "reject", review_view: "loupe"})
        compare(current(panel), [r2, 3])
        // The label keys and B work as in Grid.
        keyClick(Qt.Key_6)
        answerMarks(core)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", label: "red"})
        keyClick(Qt.Key_B)
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "B reads the quick collection")
        // In Grid, "grid".
        keyClick(Qt.Key_G)
        tryVerify(() => panel.grid.activeFocus)
        keyClick(Qt.Key_P)
        answerMarks(core)
        compare(markArgs(core).pop().review_view, "grid")
    }

    function test_signoff_and_override_from_the_loupe_send_review_view_loupe() { // spec: APP-143, CORE-052
        const core = makeCore()
        const panel = makePanel(core)
        const answer = detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 2, {1: "pick"})])
        loupeOn(core, panel, "img_dock", answer)
        verify(panel.bar.visible, "the sign-off bar stays")
        const button = find(panel.bar, "signoffButton")
        tryVerify(() => button.enabled, 2000)
        waitForItemPolished(panel.bar)
        mouseClick(button)
        tryVerify(() => open(core, "asset.signoff").length === 1, 2000)
        compare(open(core, "asset.signoff")[0].args.review_view, "loupe")

        // Override from the banner while Loupe shows: an automatic pick sealed 1.1.0 from round 2's
        // take 2; round 3 is open.
        const core2 = makeCore()
        const panel2 = makePanel(core2)
        const r2files = ["t1.png", "t2.png", "t3.png"].map((n, i) => Shapes.runFile(r2, n, {take: i + 1, primary: true}))
        const sealedRun = Shapes.candidateRun(r2, "selected", "2026-11-20T09:00:00Z", r2files, {
            selected: ["t2.png"], signed_off: {by: "auto", date: "2026-11-20", version: "1.1.0", takes: [2],
                                               auto_pick: Shapes.autoPick("t2.png", "lowest_seed", [
                                                   {file: "t1.png", gates: {size: "pass"}},
                                                   {file: "t2.png", gates: {size: "pass"}},
                                                   {file: "t3.png", gates: {size: "pass"}}])}})
        loupeOn(core2, panel2, "img_dock", detailOf("img_dock", [closedRun(), sealedRun, takesRun(r3, "2026-12-01T09:00:00Z", 2)],
                                                    {version: "1.1.0", approved_version: "1.1.0"}))
        verify(panel2.banner.visible, "the banner stays above the Loupe")
        waitForItemPolished(panel2.banner)
        const override = find(findAll(panel2.banner, "autoPickRow")[2], "overrideButton")
        tryVerify(() => override.enabled, 2000)
        mouseClick(override)
        tryVerify(() => open(core2, "asset.signoff").length === 1, 2000, "Override sent")
        compare(open(core2, "asset.signoff")[0].args.review_view, "loupe")
    }

    // Sign off or Override pressed from the keyboard turns off while the call is out: the keyboard
    // comes back to the Loupe (the grid's own case is tst_review's).
    function test_the_keyboard_comes_back_to_the_loupe_after_signoff_or_override_data() {
        return [{tag: "sign off", kind: "signoff"}, {tag: "override", kind: "override"}]
    }

    function test_the_keyboard_comes_back_to_the_loupe_after_signoff_or_override(data) { // spec: APP-156, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        let button
        if (data.kind === "signoff") {
            loupeOn(core, panel, "img_dock", detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 2, {1: "pick"})]))
            button = find(panel.bar, "signoffButton")
        } else {
            const r2files = ["t1.png", "t2.png", "t3.png"].map((n, i) => Shapes.runFile(r2, n, {take: i + 1, primary: true}))
            const sealedRun = Shapes.candidateRun(r2, "selected", "2026-11-20T09:00:00Z", r2files, {
                selected: ["t2.png"], signed_off: {by: "auto", date: "2026-11-20", version: "1.1.0", takes: [2],
                                                   auto_pick: Shapes.autoPick("t2.png", "lowest_seed", [
                                                       {file: "t1.png", gates: {size: "pass"}},
                                                       {file: "t2.png", gates: {size: "pass"}},
                                                       {file: "t3.png", gates: {size: "pass"}}])}})
            loupeOn(core, panel, "img_dock", detailOf("img_dock", [closedRun(), sealedRun, takesRun(r3, "2026-12-01T09:00:00Z", 2)],
                                                      {version: "1.1.0", approved_version: "1.1.0"}))
            button = find(findAll(panel.banner, "autoPickRow")[2], "overrideButton")
        }
        tryVerify(() => button.enabled, 2000)
        button.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => button.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        tryVerify(() => open(core, "asset.signoff").length === 1, 2000, "sent")
        verify(!button.enabled)
        const zoom = panel.loupe.zoomView
        tryVerify(() => zoom.activeFocus, 2000, "the Loupe's picture has the keyboard")
        // Right moves the take, + zooms.
        const was = current(panel)
        keyClick(Qt.Key_Right)
        verify(JSON.stringify(current(panel)) !== JSON.stringify(was), "Right moved the take: " + current(panel))
        waitPicture(core, panel)
        keyClick(Qt.Key_Plus)
        verify(zoom.zoom > 1, "+ zoomed")
    }

    function test_left_right_move_through_the_filmstrip() { // spec: APP-112, APP-163
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        // The grid's own batch, out before Loupe opens.
        tryVerify(() => thumbAsks(core).length > 0, 2000, "the grid asked")
        const grids = thumbAsks(core).length
        panel.showView({ref: ref("img_dock"), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe, 2000, "the Loupe is made")
        waitPicture(core, panel)
        const strip = panel.loupe.filmstrip
        tryVerify(() => panel.loupe.zoomView.activeFocus)
        compare(strip.Accessible.role, Accessible.List)
        compare(strip.Accessible.name, "Takes of round 2")
        tryVerify(() => findAll(strip, "filmCell").length === 4, 2000, "round 2's four takes")
        const names = findAll(strip, "filmCell").map(c => c.Accessible.name)
        compare(names, ["Take 1", "Take 2", "Take 3, pick, rated 4 of 5", "Take 4"])
        compare(findAll(strip, "filmCell")[0].Accessible.role, Accessible.ListItem)
        // The filmstrip asks the 96 tier of each take's picture, never the grid's tier.
        tryVerify(() => thumbAsks(core).some(a => a.tier === 96), 2000)
        verify(thumbAsks(core).slice(grids).every(a => a.tier === undefined || a.tier === 96),
               "no grid tier while Loupe shows: " + JSON.stringify(thumbAsks(core).slice(grids)))
        const ringed = () => findAll(strip, "filmCurrentRing").map(r => r.parent.take)
        tryVerify(() => JSON.stringify(ringed()) === "[1]", 2000, "take 1 ringed: " + ringed())
        // On the picture: Right, Right, Left; across the round's end; the last stays.
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Left)
        compare(current(panel), [r2, 2])
        tryVerify(() => JSON.stringify(ringed()) === "[2]", 2000, "take 2 ringed: " + ringed())
        keyClick(Qt.Key_End)
        compare(current(panel), [r2, 4], "End: the round's last")
        keyClick(Qt.Key_Right)
        compare(current(panel), [r3, 1], "into the next round")
        tryCompare(strip.Accessible, "name", "Takes of round 3")
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        compare(current(panel), [r3, 2], "the last stays")
        keyClick(Qt.Key_Home)
        compare(current(panel), [r3, 1], "Home: the round's first")
        keyClick(Qt.Key_Left)
        compare(current(panel), [r2, 4])
        // On the filmstrip, the same keys.
        strip.forceActiveFocus(Qt.TabFocusReason)
        verify(strip.activeFocus)
        keyClick(Qt.Key_Home)
        compare(current(panel), [r2, 1])
        keyClick(Qt.Key_Right)
        compare(current(panel), [r2, 2])
        keyClick(Qt.Key_End)
        compare(current(panel), [r2, 4])
        // A click on a cell makes it current.
        const cell = findAll(strip, "filmCell").find(c => c.take === 3)
        mouseClick(cell)
        compare(current(panel), [r2, 3])
        tryCompare(panel.loupe.zoomView, "path", takePath("img_dock", r2, "t3.png"))
        // Shift with an arrow is the picture's (a pan), not a move.
        panel.loupe.zoomView.forceActiveFocus()
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        compare(current(panel), [r2, 3])
    }

    function test_line_and_buttons() { // spec: APP-112, APP-038
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        panel.grid.choose(r2, 3, false)
        panel.showView({ref: ref("img_dock"), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe)
        const zoom = waitPicture(core, panel)
        const line = find(panel.loupe, "loupeLine")
        compare(line.text, "Round 2, take 3 of 4 · picked · rated 4 of 5")
        compare(line.textFormat, Text.PlainText)
        compare(find(panel.loupe, "loupePercent").text, "Fit")
        mouseClick(find(panel.loupe, "loupeFull"))
        verify(zoom.atFull)
        compare(find(panel.loupe, "loupePercent").text, "100%")
        mouseClick(find(panel.loupe, "loupeFit"))
        verify(zoom.atFit)
        panel.grid.move(1)
        tryCompare(line, "text", "Round 2, take 4 of 4 · not flagged · not rated")
        // The QA line shows while the Loupe has the keyboard.
        const qa = detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {3: "pick"}, {3: 4},
                                                               {qa: {"t4.png": {size: "pass"}}}),
                                         takesRun(r3, "2026-12-01T09:00:00Z", 2)])
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(qa.structured)))
        zoom.forceActiveFocus()
        tryCompare(find(panel, "currentQaLine"), "text", "Round 2, take 4 · QA size: pass")
        tc.host.outside.forceActiveFocus()
        tryCompare(find(panel, "currentQaLine"), "text", "")
    }

    function test_line_and_buttons_at_speed() { // spec: APP-038, APP-112, P4c-R27
        const core = makeCore()
        const dir = TestFiles.newDir("loupe-speed")
        TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, loupe: "speed"}))
        const panel = makePanel(core, dir)
        const zoom = loupeOn(core, panel, "img_dock")
        verify(!zoom.quality, "Speed")
        // The 512-tier render is scaled up to fit the view (a render of the box asked isn't the
        // original).
        const r = zoom.pictureRect
        const fitWidth = r.width
        verify(Math.abs(r.height - zoom.height) < 1e-6 || Math.abs(r.width - zoom.width) < 1e-6,
               "fills the view: " + r.width + " x " + r.height + " in " + zoom.width + " x " + zoom.height)
        verify(fitWidth > speedBox / Screen.devicePixelRatio, "larger than the render's own pixels")
        // Full is one pixel of that render, never below fit: here fit itself, so "100%" is off.
        verify(zoom.atFit && zoom.atFull)
        const percent = find(panel.loupe, "loupePercent")
        const full = find(panel.loupe, "loupeFull")
        compare(percent.text, "Fit")
        verify(!full.enabled, "100% is off where fit is full")
        // Zoomed, the line reads screen pixels per render pixel, and "100%" is on.
        zoom.forceActiveFocus()
        keyClick(Qt.Key_Plus)
        const want = Math.round(fitWidth / speedBox * 1.25 * Screen.devicePixelRatio * 100)
        compare(zoom.percent, want)
        compare(percent.text, want + "%")
        console.log("Loupe at Speed: fit is " + Math.round(fitWidth / speedBox * Screen.devicePixelRatio * 100)
                    + "% of the 512-tier render; one + reads " + percent.text)
        verify(full.enabled, "100% is on past fit")
        // "100%" by key: back to fit, the button turns off, and the picture takes the keyboard.
        full.forceActiveFocus()
        keyClick(Qt.Key_Space)
        verify(zoom.atFit && zoom.atFull, "100% at Speed: fit")
        compare(percent.text, "Fit")
        verify(!full.enabled)
        tryVerify(() => zoom.activeFocus, 2000, "the picture has the keyboard")
        keyClick(Qt.Key_Plus)
        verify(!zoom.atFit)
        mouseClick(find(panel.loupe, "loupeFit"))
        verify(zoom.atFit)
        compare(percent.text, "Fit")
    }

    function test_the_first_take_asks_the_views_cover_the_next_by_the_shape_shown() { // spec: APP-038, P4c-R14
        const core = makeCore()
        const panel = makePanel(core)
        const zoom = loupeOn(core, panel, "img_dock")
        tryVerify(() => zoom.activeFocus, 2000)
        const dpr = Screen.devicePixelRatio
        const large = name => thumbAsks(core).filter(a => a.large_px && a.items[0].path === takePath("img_dock", r2, name))
                                              .map(a => a.large_px)
        // Nothing shown before: the cover of the view's long side.
        const first = cover(Math.max(zoom.width, zoom.height) * dpr)
        compare(large("t1.png"), [first], "the first take")
        // Then the cover of the long side the shape shown has at fit.
        const next = cover(Math.max(zoom.pictureRect.width, zoom.pictureRect.height) * dpr)
        keyClick(Qt.Key_Right)
        tryCompare(zoom, "path", takePath("img_dock", r2, "t2.png"))
        waitPicture(core, panel)
        // Full is the original the answer names (1024 x 683), not a size guessed from the render:
        // at box 1024 the render's long side is the box, so only the named original says so.
        verify(Math.abs(zoom.pictureRect.width / zoom.zoom * zoom.zoomAtFull - 1024 / dpr) < 1e-6,
               "full is the named original's: " + zoom.pictureRect.width / zoom.zoom * zoom.zoomAtFull)
        keyClick(Qt.Key_Right)
        tryCompare(zoom, "path", takePath("img_dock", r2, "t3.png"))
        waitPicture(core, panel)
        wait(300)
        compare(large("t2.png"), [next], "the next take")
        compare(large("t3.png"), [next], "and the one after")
        if (dpr === 1)
            compare([first, next], [2048, 1024], "1280 x 800: 2048 first, then 1024")
    }

    function test_the_loupe_hidden_and_shown_again_keeps_its_view() { // spec: APP-112, APP-038
        const core = makeCore()
        const panel = makePanel(core)
        const zoom = loupeOn(core, panel, "img_dock")
        const made = panel.loupe
        zoom.zoomAbout(300, 200, 3)
        zoom.panBy(-50, 40)
        const kept = [zoom.centreX, zoom.centreY, zoom.zoom]
        const asks = thumbAsks(core).length
        // Behind another dock tab.
        panel.visible = false
        compare(zoom.pictureState, "none", "hidden: no picture held")
        wait(300)
        compare(thumbAsks(core).length, asks, "nothing asked while hidden")
        panel.visible = true
        tryVerify(() => {
            answerThumbs(core)
            return zoom.pictureState === "ready"
        }, 5000, "shown again")
        verify(panel.loupe === made, "the same Loupe")
        compare([zoom.centreX, zoom.centreY, zoom.zoom], kept, "the view as it was")
    }

    function test_the_view_is_kept_across_takes_and_reset_on_another_asset() { // spec: APP-112
        const core = makeCore()
        const panel = makePanel(core)
        let zoom = loupeOn(core, panel, "img_dock")
        zoom.zoomAbout(300, 200, 3)
        zoom.panBy(-50, 40)
        const kept = [zoom.centreX, zoom.centreY, zoom.zoom]
        verify(kept[2] > 1)
        keyClick(Qt.Key_Right)
        tryCompare(zoom, "path", takePath("img_dock", r2, "t2.png"))
        waitPicture(core, panel)
        compare([zoom.centreX, zoom.centreY, zoom.zoom], kept, "the same spot on the next take")
        // A re-read keeps the view, the take and the keyboard.
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(twoRounds("img_dock").structured)))
        wait(100)
        compare([zoom.centreX, zoom.centreY, zoom.zoom], kept)
        compare(current(panel), [r2, 2])
        verify(zoom.activeFocus)
        // Another asset starts at fit.
        panel.showView({ref: ref("img_two"), view: "loupe"}, true)
        tryVerify(() => open(core, "asset.get").length === 1, 3000)
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_two"))
        tryVerify(() => !!panel.loupe && panel.loupe.zoomView.path === takePath("img_two", r2, "t1.png"), 3000)
        zoom = waitPicture(core, panel)
        verify(zoom.atFit, "another asset: fit")
        // Opening Loupe again starts at fit.
        zoom.zoomAbout(300, 200, 3)
        keyClick(Qt.Key_G)
        keyClick(Qt.Key_E)
        tryVerify(() => !!panel.loupe)
        zoom = waitPicture(core, panel)
        verify(zoom.atFit, "opened again: fit")
    }

    function test_the_kept_view_survives_quick_moves() { // spec: APP-112
        const core = makeCore()
        const panel = makePanel(core)
        const zoom = loupeOn(core, panel, "img_dock")
        zoom.zoomAbout(300, 200, 2.5)
        zoom.panBy(-40, 30)
        const kept = [zoom.centreX, zoom.centreY, zoom.zoom]
        // Right, and Right again before the second take's picture is in.
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        tryCompare(zoom, "path", takePath("img_dock", r2, "t3.png"))
        waitPicture(core, panel)
        compare([zoom.centreX, zoom.centreY, zoom.zoom], kept, "two quick moves keep the view")
        // Three quick moves.
        zoom.zoomAbout(500, 300, 1.4)
        const kept2 = [zoom.centreX, zoom.centreY, zoom.zoom]
        verify(kept2[2] !== kept[2])
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Right)
        tryCompare(zoom, "path", takePath("img_dock", r2, "t2.png"))
        waitPicture(core, panel)
        compare([zoom.centreX, zoom.centreY, zoom.zoom], kept2, "three quick moves keep the view")
    }

    function test_a_held_right_asks_for_the_first_and_the_last_take() { // spec: APP-038, APP-112, P4c-R14
        const core = makeCore()
        const panel = makePanel(core)
        const zoom = loupeOn(core, panel, "img_ten", detailOf("img_ten", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 10)]))
        wait(300)
        // Each large size asked, by path (a request may carry several items).
        const large = () => thumbAsks(core).filter(a => a.large_px).reduce((l, a) => l.concat(a.items.map(i => i.path)), [])
        const n = large().length
        // Right held over the round: nine moves, back to back.
        for (let i = 0; i < 9; ++i)
            keyClick(Qt.Key_Right)
        tryCompare(zoom, "path", takePath("img_ten", r2, "t10.png"))
        tryVerify(() => large().slice(n).indexOf(takePath("img_ten", r2, "t10.png")) >= 0, 2000, "the last take asked")
        wait(300)
        const asked = large().slice(n)
        console.log("Loupe: a held Right over ten takes asked " + asked.length + " large sizes: "
                    + asked.map(p => p.substring(p.lastIndexOf("/") + 1)).join(", "))
        verify(asked.length <= 2, "at most two large sizes: " + asked.length)
        compare(asked[0], takePath("img_ten", r2, "t2.png"), "the first move's take")
        waitPicture(core, panel)
    }

    Component {
        id: loupeComponent
        LoupeView {
            width: 900
            height: 600
        }
    }

    function test_another_asset_starts_at_fit_in_a_living_loupe() { // spec: APP-112
        const core = makeCore()
        const panel = makePanel(core)
        loupeOn(core, panel, "img_dock")
        const made = panel.loupe
        // In the panel, an asset switch (as the browser's selection makes it) takes the Loupe down:
        // the panel isn't readable until the new asset's read is in.
        panel.selection.active = ref("img_two")
        panel.selection.selectionChanged()
        tryVerify(() => panel.loupe !== made, 3000, "the switch takes the Loupe down")
        // So the asset check is tested where it lives, in a LoupeView alive across the switch, with
        // the asset and the path changing in either order.
        const pa = "projects/p/assets/img_a/v1.0.0/a.png"
        const pa2 = "projects/p/assets/img_a/v1.1.0/a.png"
        const pb = "projects/p/assets/img_b/v1.0.0/b.png"
        const sealedAt = p => ({path: p, media_kind: "image", version: "1.0.0"})
        const shows = (zoom, p) => tryVerify(() => {
            answerThumbs(core)
            return zoom.path === p && zoom.pictureState === "ready"
        }, 5000, p + " shows")
        for (const assetFirst of [false, true]) {
            // The filmstrip's model needs a detail (the panel's), and the Loupe goes before the panel
            // (a SortFilterProxyModel whose model turns null crashes in Qt).
            const lv = loupeComponent.createObject(maker.contentItem, {detail: panel.detail, assetKey: "p/img_a",
                                                                         sealed: sealedAt(pa)})
            try {
                const zoom = lv.zoomView
                shows(zoom, pa)
                zoom.zoomAbout(300, 200, 3)
                const kept = [zoom.centreX, zoom.centreY, zoom.zoom]
                // The same asset, another picture: the view stays.
                lv.sealed = sealedAt(pa2)
                shows(zoom, pa2)
                compare([zoom.centreX, zoom.centreY, zoom.zoom], kept, "the same asset keeps the view")
                // Another asset: fit.
                if (assetFirst) {
                    lv.assetKey = "p/img_b"
                    lv.sealed = sealedAt(pb)
                } else {
                    lv.sealed = sealedAt(pb)
                    lv.assetKey = "p/img_b"
                }
                shows(zoom, pb)
                verify(zoom.atFit, "another asset starts at fit (" + (assetFirst ? "the asset first" : "the path first") + ")")
            } finally {
                lv.destroy()
                wait(0)
            }
        }
    }

    function test_filmstrip_cells_are_made_lazily() { // spec: APP-163, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        loupeOn(core, panel, "img_big", detailOf("img_big", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 500)]))
        const strip = panel.loupe.filmstrip
        tryVerify(() => strip.count === 500, 2000, "500 takes")
        const made = () => strip.contentItem.children.filter(c => c.objectName === "filmCell").length
        verify(made() > 0 && made() < 60, "cells made: " + made())
        console.log("Filmstrip: cells made for a round of 500: " + made())
        // The last take: scrolled into view, still few cells.
        keyClick(Qt.Key_End)
        compare(current(panel), [r2, 500])
        tryVerify(() => findAll(strip, "filmCell").some(c => c.take === 500 && c.x + c.width <= strip.contentX + strip.width + 1
                                                                && c.x >= strip.contentX - 1), 2000, "the current one in view")
        verify(made() < 60, "cells made after End: " + made())
        // Only the cells made ask, at tier 96.
        const asked = thumbAsks(core).filter(a => a.tier === 96).reduce((n, a) => n + a.items.length, 0)
        verify(asked < 120, "thumbnails asked: " + asked)
    }

    // ---- a sealed version ---------------------------------------------------------------------

    function test_sealed_version_shows_its_primary_file() { // spec: APP-143, P4c-R8
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", sealedOnly("img_dock"))
        verify(find(panel, "nothingToReview").visible, "Grid: Task 21's sentence")
        keyClick(Qt.Key_E)
        tryVerify(() => !!panel.loupe, 2000, "Loupe shows the sealed version")
        verify(!find(panel, "nothingToReview").visible)
        const zoom = panel.loupe.zoomView
        compare(zoom.path, "projects/p/assets/img_dock/v1.0.0/a.png")
        compare(find(panel.loupe, "loupeLine").text, "Version 1.0.0")
        verify(!panel.loupe.filmstrip.visible, "no filmstrip")
        verify(!panel.bar.visible)
        waitPicture(core, panel)
        // The take keys send nothing.
        for (const k of [Qt.Key_P, Qt.Key_X, Qt.Key_U, Qt.Key_3, Qt.Key_Left, Qt.Key_Right])
            keyClick(k)
        compare(markArgs(core).length, 0)
        // With neither an open round nor a display file: Task 21's sentence.
        const none = sealedOnly("img_dock")
        none.structured.display = null
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(none.structured)))
        tryVerify(() => !panel.loupe, 2000)
        verify(find(panel, "nothingToReview").visible)
    }

    // ---- nothing to show ----------------------------------------------------------------------

    function test_icon_state_text() { // spec: APP-038, Review Focus 5
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        panel.showView({ref: ref("img_dock"), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe)
        const zoom = panel.loupe.zoomView
        const p1 = takePath("img_dock", r2, "t1.png")
        tryVerify(() => open(core, "app/thumbs.request").some(c => c.args.large_px && c.args.items[0].path === p1))
        answerThumbs(core, p1, "icon")
        tryCompare(zoom, "pictureState", "icon")
        const words = find(zoom, "zoomNoPreviewText")
        verify(words.visible)
        compare(words.text, "No preview for this kind of file")
        compare(zoom.Accessible.name, "t1.png: no preview for this kind of file")
        // A pending answer that never comes: the icon after the client's time-out.
        Thumbs.fallbackMs = 300
        keyClick(Qt.Key_Right)
        const p2 = takePath("img_dock", r2, "t2.png")
        tryVerify(() => open(core, "app/thumbs.request").some(c => c.args.large_px && c.args.items[0].path === p2))
        answerThumbs(core, p2, "pending")
        compare(zoom.pictureState, "pending")
        tryCompare(zoom, "pictureState", "icon", 3000)
        verify(find(zoom, "zoomNoPreviewText").visible)
    }

    // ---- Space in Grid ------------------------------------------------------------------------

    function test_space_in_grid_shows_the_current_take_while_held() { // spec: APP-143, APP-038
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        panel.grid.forceActiveFocus()
        keyClick(Qt.Key_Right)
        keyPress(Qt.Key_Space)
        tryVerify(() => !!panel.quickLook, 2000, "quick look shows")
        const pic = find(panel.quickLook, "reviewQuickLookPicture")
        compare(pic.path, takePath("img_dock", r2, "t2.png"))
        verify(pic.atFit)
        verify(panel.grid.activeFocus, "the grid keeps the keyboard")
        verify(!panel.loupe)
        compare(findAll(panel.quickLook, "filmstrip").length, 0, "no filmstrip")
        // Held, the arrows still move the grid, and quick look follows.
        keyClick(Qt.Key_Right)
        compare(current(panel), [r2, 3])
        tryCompare(find(panel.quickLook, "reviewQuickLookPicture"), "path", takePath("img_dock", r2, "t3.png"))
        // A mark during quick look is the grid's.
        keyClick(Qt.Key_P)
        answerMarks(core)
        compare(markArgs(core).pop().review_view, "grid")
        keyRelease(Qt.Key_Space)
        tryVerify(() => !panel.quickLook, 2000, "gone on release")
        // The keyboard leaving ends it.
        keyPress(Qt.Key_Space)
        tryVerify(() => !!panel.quickLook)
        tc.host.outside.forceActiveFocus()
        tryVerify(() => !panel.quickLook, 2000, "gone when the keyboard leaves")
        keyRelease(Qt.Key_Space)
        // In Loupe, Space does nothing.
        panel.showView({ref: ref("img_dock"), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe && panel.loupe.zoomView.activeFocus)
        keyPress(Qt.Key_Space)
        wait(50)
        verify(!panel.quickLook, "nothing in Loupe")
        keyRelease(Qt.Key_Space)
        // With no take, nothing.
        keyClick(Qt.Key_G)
        showAsset(core, panel, "img_two", sealedOnly("img_two"))
        keyPress(Qt.Key_Space)
        wait(50)
        verify(!panel.quickLook, "nothing with no take")
        keyRelease(Qt.Key_Space)
    }

    // ---- Speed / Quality ----------------------------------------------------------------------

    function test_quality_setting_is_kept() { // spec: APP-038, P4c-R27
        const core = makeCore()
        const dir = TestFiles.newDir("loupe-state")
        // With the browser's own keys: a source, its last source and a key this build doesn't know.
        TestFiles.write(dir + "/browser.json", JSON.stringify({
            version: 1, loupe: "speed", zoom_hint: 3, last_source: "project:q",
            sources: {"project:q": {filters: {tags: ["sea"]}, sort: null, tile_px: 96}}}))
        const panel = makePanel(core, dir)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        keyClick(Qt.Key_E)
        tryVerify(() => !!panel.loupe)
        verify(!panel.loupe.zoomView.quality, "Speed, as kept")
        compare(panel.loupe.zoomView.largePx, 0)
        tryVerify(() => thumbAsks(core).some(a => a.tier === 512 && a.items[0].path === takePath("img_dock", r2, "t1.png")))
        verify(!thumbAsks(core).some(a => a.large_px), "no large size under Speed")
        // Changed while Loupe is open: read at the next open.
        compare(ShellState.setLoupeQuality(dir, "quality"), "")
        keyClick(Qt.Key_G)
        tryVerify(() => !panel.loupe)
        keyClick(Qt.Key_E)
        tryVerify(() => !!panel.loupe)
        verify(panel.loupe.zoomView.quality, "Quality, read again")
        tryVerify(() => thumbAsks(core).some(a => a.large_px === panel.loupe.zoomView.largePx))
        // Grid's quick look reads it each time too.
        compare(ShellState.setLoupeQuality(dir, "speed"), "")
        keyClick(Qt.Key_G)
        tryVerify(() => panel.grid.activeFocus)
        keyPress(Qt.Key_Space)
        tryVerify(() => !!panel.quickLook)
        verify(!find(panel.quickLook, "reviewQuickLookPicture").quality, "quick look: Speed")
        keyRelease(Qt.Key_Space)
        // The file keeps the browser's keys.
        const kept = JSON.parse(TestFiles.read(dir + "/browser.json"))
        compare(kept.loupe, "speed")
        compare(kept.last_source, "project:q", "the browser's last source")
        compare(kept.sources["project:q"].tile_px, 96, "the browser's source")
        compare(kept.sources["project:q"].filters.tags, ["sea"])
        compare(kept.zoom_hint, 3, "a key this build doesn't know")
    }

    // ---- hostile names ------------------------------------------------------------------------

    function test_a_hostile_name_stays_plain_and_in_its_line() { // spec: APP-156, ARCH-060
        const core = makeCore()
        const panel = makePanel(core)
        const hostile = "<b>bold</b>\u202E" + "w".repeat(300) + ".png"
        const answer = detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 2, {}, {}, {}, {1: hostile})])
        showAsset(core, panel, "img_dock", answer)
        panel.showView({ref: ref("img_dock"), view: "loupe"}, true)
        tryVerify(() => !!panel.loupe, 2000, "the Loupe is made")
        const zoom = panel.loupe.zoomView
        const name = zoom.Accessible.name
        verify(name.indexOf("<b>bold</b>") === 0, "markup as written: " + name.slice(0, 30))
        verify(name.indexOf("\u202E") < 0, "no bidi control")
        const line = find(panel.loupe, "loupeLine")
        compare(line.textFormat, Text.PlainText)
        compare(line.elide, Text.ElideRight)
        waitForItemPolished(panel.loupe)
        verify(line.x + line.width <= panel.loupe.width, "the line stays inside")
        for (const cell of findAll(panel.loupe.filmstrip, "filmLabel")) {
            compare(cell.textFormat, Text.PlainText)
            verify(cell.width <= 96)
        }
    }

    // ---- accessibility and cost ---------------------------------------------------------------

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const zoom = loupeOn(core, panel, "img_dock")
        compare(walk.report(panel), [])
        verify(walk.interactiveCount(panel) >= 5, "the walk saw the controls")
        compare(zoom.Accessible.role, Accessible.Graphic)
        compare(zoom.Accessible.name, "t1.png, fit")
        // Tab reaches the buttons, the picture and the filmstrip.
        const chain = walk.tabChain(panel)
        for (const item of [find(panel.loupe, "loupeFit"), find(panel.loupe, "loupeFull"), zoom, panel.loupe.filmstrip])
            verify(chain.indexOf(item) >= 0, "in the tab chain: " + item)
        // Sealed.
        showAsset(core, panel, "img_two", sealedOnly("img_two"), "loupe")
        tryVerify(() => !!panel.loupe)
        waitPicture(core, panel)
        compare(walk.report(panel), [])
        // Grid with Space held: the quick look's picture is no tab stop (the grid keeps the
        // keyboard) and has no actions; its wheel, drag and double click have no keys by design
        // (Loupe has them), so its pointer handlers (zoomPointer) are what the walk exempts, and
        // nothing else but the button on a take's picture (no tab stop: Enter does the same).
        showAsset(core, panel, "img_dock", twoRounds("img_dock"), "grid")
        panel.grid.forceActiveFocus()
        keyPress(Qt.Key_Space)
        tryVerify(() => !!panel.quickLook, 2000, "quick look shows")
        const pic = find(panel.quickLook, "reviewQuickLookPicture")
        tryVerify(() => {
            answerThumbs(core)
            return pic.pictureState === "ready"
        }, 5000, "its picture shows")
        compare(walk.report(panel, item => item.objectName === "openInWindow"
                                            || (item.objectName === "zoomPointer" && !item.parent.activeFocusOnTab)), [])
        compare(LilShim.accessibleOf(pic).name, "t1.png, fit")
        keyRelease(Qt.Key_Space)
    }

    function test_loupe_opening_time() { // spec: APP-038
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        // The answers are in the client first (a cached picture).
        keyClick(Qt.Key_E)
        waitPicture(core, panel)
        const runs = []
        for (let i = 0; i < 5; ++i) {
            keyClick(Qt.Key_G)
            tryVerify(() => !panel.loupe)
            const t0 = Date.now()
            keyClick(Qt.Key_E)
            tryVerify(() => !!panel.loupe && panel.loupe.zoomView.pictureState === "ready", 3000)
            runs.push(Date.now() - t0)
        }
        console.log("Loupe: opening to the picture shown, a ready answer, ms: " + runs.join(", "))
    }
}
