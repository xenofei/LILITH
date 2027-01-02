// Review's Compare view (APP-141, APP-143, APP-145, APP-156, APP-113; OD-16; P4c-R8, P4c-R14,
// P4c-R16, P4c-R37; Appendix J "Review", "Shortcut map", "Thumbnails in the panels"): two pictures
// in two ZoomViews, side by side or stacked (the switch lasts for the session); linked zoom, unlink
// and link again, and a follower moving alone while the first picture isn't ready; Swap keeping
// each picture's view, and a kept view going with its picture; Next take (and plain Right and
// Left) skipping the first slot's take and wrapping, and saying why when it is off; the first two
// takes, and one take only; the active side made the Grid's current take, so the culling keys act
// on it with `review_view: "compare"`, Shift+P moving no slot, and a key before the view settles
// marking nothing else; a slot whose take is gone; the large sizes only, also at Speed; two sealed
// versions from the Inspector (`compareVersions`): waiting for the read, another asset, dropped by
// a workspace change, the asset gone or showView, the same request again changing nothing; no
// mark, no sign-off, no banner and the Grid's current take untouched on an asset that also has an
// open round; Next version skipping cloud-only rows and wrapping; the asset's own media kind; the
// three slot sentences; a hostile request; C leaving versions mode; nothing of Compare while
// the Grid shows; the versions' role numbers; the accessibility walk. The panel runs in a window
// of its own at the shell's 1280 x 800, on FakeCore and the core's own shapes (CoreShapes.js),
// with the real Thumbs answered with PNGs made here.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "ReviewCompare"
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
            property bool shown: true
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
                shown: host.shown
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
        const file = TestFiles.newDir("compare") + "/" + name + ".png"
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

    function makePanel(core, stateDir, shown) {
        Thumbs.core = core
        const h = createTemporaryObject(hostComponent, tc, {core: core, stateDir: stateDir || "",
                                                            shown: shown === undefined ? true : shown})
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

    function takesRun(runId, created, n, flags, ratings, extra, names, status) {
        const files = []
        for (let t = 1; t <= n; ++t) {
            const f = {take: t, primary: true}
            if (flags && flags[t])
                f.flag = flags[t]
            if (ratings && ratings[t])
                f.rating = ratings[t]
            files.push(Shapes.runFile(runId, names && names[t] ? names[t] : "t" + t + ".png", f))
        }
        return Shapes.candidateRun(runId, status || "open", created, files, extra)
    }

    function closedRun() {
        return Shapes.candidateRun(r1, "selected", "2026-11-01T09:00:00Z", [Shapes.runFile(r1, "a.png")],
                                   {selected: ["a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}})
    }

    function detailOf(id, runs, over) {
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id),
                                         {candidate_runs: runs, version: "1.0.0", approved_version: "1.0.0"}, over || {}))
    }

    // Round 2: four takes (take 3 picked and rated 4); round 3: two takes. Six takes in all, in
    // this order: round 2 takes 1 to 4, round 3 takes 1 and 2.
    function twoRounds(id) {
        return detailOf(id, [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {3: "pick"}, {3: 4}),
                             takesRun(r3, "2026-12-01T09:00:00Z", 2)])
    }

    // The core's own asset: 1.0.0 and 1.1.0 sealed (1.1.0 picked automatically, so the banner
    // shows), and an open round (round 3: x.exr picked and rated 4, shown by its preview; y.png).
    // `versions` (oldest first, as the manifest lists them) replaces its two versions.
    function sealedAndOpen(id, versions) {
        const over = versions ? {versions: versions} : {}
        return Shapes.tool(Shapes.assetGetResult("p", id, over))
    }

    // The same with no open round.
    function sealedOnly(id) {
        const all = Shapes.assetGetResult("p", id)
        return Shapes.tool(Object.assign(all, {candidate_runs: all.candidate_runs.slice(0, 2), runs_waiting: 0}))
    }

    function versionPath(id, v, name) {
        return "projects/p/assets/" + id + "/v" + v + "/" + name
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

    // Answers every open thumbnail request ready with a made PNG (or `state` for `only`), as the
    // core does: a ready answer above 512 px names the original, the r1024 PNG's size.
    function answerThumbs(core, only, state) {
        for (const c of open(core, "app/thumbs.request")) {
            const box = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
            const thumbs = (c.args.items || []).map(i => {
                const st = only && i.path === only ? state : "ready"
                const v = {path: i.path, sha256: sha, media_kind: "image", renderer: st === "icon" ? "icon@1" : "image@2",
                           state: st, px: box}
                if (st === "ready")
                    v.file = box <= 512 ? png.t96 : png.r1024
                if (st === "ready" && box > 512)
                    v.original = {w: 1024, h: 683}
                return v
            })
            core.respond(c.id, {status: "ok", thumbs: thumbs})
        }
    }

    // Both pictures ready (thumbnails answered as they are asked).
    function waitPictures(core, cmp) {
        tryVerify(() => {
            answerThumbs(core)
            return cmp.zoomA.pictureState === "ready" && cmp.zoomB.pictureState === "ready"
        }, 5000, "both pictures show")
    }

    // Compare shown on `id` (its read answered) with both pictures ready.
    function compareOn(core, panel, id, answer) {
        showAsset(core, panel, id, answer || twoRounds(id), "grid")
        panel.showView({ref: ref(id), view: "compare"}, true)
        tryVerify(() => !!panel.compare, 2000, "Compare is made")
        waitPictures(core, panel.compare)
        return panel.compare
    }

    function current(panel) {
        return [panel.grid.currentRunId, panel.grid.currentTake]
    }

    function shown(s) {
        return s ? (s.version !== undefined ? [s.version] : [s.run_id, s.take]) : null
    }

    function viewOf(z) {
        return [z.centreX, z.centreY, z.zoom]
    }

    function near(a, b, what) {
        for (let i = 0; i < a.length; ++i)
            verify(Math.abs(a[i] - b[i]) < 1e-6, what + ": " + JSON.stringify(a) + " vs " + JSON.stringify(b))
    }

    function answerMarks(core) {
        for (let n = 0; n < 100 && open(core, "asset.mark").length > 0; ++n) {
            for (const c of open(core, "asset.mark"))
                core.respond(c.id, Shapes.markResult(0, null))
        }
    }

    // ---- the layout and the link --------------------------------------------------------------

    function test_side_by_side_and_stacked() { // spec: APP-141, OD-16
        const core = makeCore()
        const panel = makePanel(core)
        let cmp = compareOn(core, panel, "img_dock")
        const layout = find(cmp, "compareLayout")
        compare(layout.text, "Side by side")
        compare(LilShim.accessibleOf(layout).role, Accessible.Button)
        verify(!panel.compareStacked, "side by side by default")
        const slots = c => [find(c, "compareSlotA"), find(c, "compareSlotB")]
        let [a, b] = slots(cmp)
        let pa = a.mapToItem(cmp, 0, 0), pb = b.mapToItem(cmp, 0, 0)
        verify(pa.x + a.width <= pb.x && Math.abs(pa.y - pb.y) < 1, "A on the left of B")
        verify(Math.abs(a.height - b.height) < 1 && a.height > a.width / 2, "side by side, the full height")
        mouseClick(layout)
        compare(layout.text, "Stacked")
        verify(panel.compareStacked, "the choice lives in the panel")
        pa = a.mapToItem(cmp, 0, 0)
        pb = b.mapToItem(cmp, 0, 0)
        verify(pa.y + a.height <= pb.y && Math.abs(pa.x - pb.x) < 1, "A above B")
        verify(Math.abs(a.width - b.width) < 1 && a.width > cmp.width - 2 * Theme.spacing, "stacked, the full width")
        // Kept across a change of view and of asset.
        keyClick(Qt.Key_G)
        tryVerify(() => !panel.compare)
        keyClick(Qt.Key_C)
        tryVerify(() => !!panel.compare)
        compare(find(panel.compare, "compareLayout").text, "Stacked", "kept across a change of view")
        showAsset(core, panel, "img_two", twoRounds("img_two"), "compare")
        tryVerify(() => !!panel.compare)
        cmp = panel.compare
        compare(find(cmp, "compareLayout").text, "Stacked", "kept across a change of asset")
        // By key: Space on the switch.
        waitPictures(core, cmp)
        find(cmp, "compareLayout").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!panel.compareStacked)
        ;[a, b] = slots(cmp)
        verify(a.mapToItem(cmp, 0, 0).x + a.width <= b.mapToItem(cmp, 0, 0).x, "side by side again")
    }

    function test_link_and_unlink() { // spec: APP-141
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        const A = cmp.zoomA
        const B = cmp.zoomB
        const link = find(cmp, "compareLink")
        compare(link.text, "Link zoom")
        verify(link.checked && panel.compareLinked, "linked by default")
        verify(B.follows === A, "B follows A")
        A.zoomAbout(300, 200, 2)
        near(viewOf(B), viewOf(A), "B follows A's zoom")
        // A gesture on B moves A.
        B.forceActiveFocus()
        keyClick(Qt.Key_Plus)
        verify(Math.abs(A.zoom - 2.5) < 1e-6, "+ on B zooms A: " + A.zoom)
        near(viewOf(B), viewOf(A), "and B with it")
        // Unlinked, each moves alone and stays where it was.
        mouseClick(link)
        verify(!link.checked && !panel.compareLinked)
        verify(B.follows === null)
        const kept = viewOf(B)
        near(viewOf(B), viewOf(A), "unlinking moves nothing")
        A.zoomAbout(200, 150, 1.5)
        near(viewOf(B), kept, "B stays while A moves")
        B.zoomAbout(100, 100, 0.8)
        verify(Math.abs(A.zoom - 3.75) < 1e-6, "A stays while B moves: " + A.zoom)
        // Linked again, B takes A's view.
        mouseClick(link)
        verify(link.checked && B.follows === A)
        near(viewOf(B), viewOf(A), "linked again: A's view")
        // By key: Space on the switch.
        link.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!panel.compareLinked)
        // The choice lives in the panel for the session.
        keyClick(Qt.Key_G)
        keyClick(Qt.Key_C)
        tryVerify(() => !!panel.compare)
        verify(!find(panel.compare, "compareLink").checked && panel.compare.zoomB.follows === null, "kept across a change of view")
    }

    function test_a_follower_moves_alone_while_a_isnt_ready() { // spec: APP-141, P4c-R37
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        panel.showView({ref: ref("img_dock"), view: "compare"}, true)
        tryVerify(() => !!panel.compare)
        const cmp = panel.compare
        const pa = takePath("img_dock", r2, "t1.png")
        tryVerify(() => {
            answerThumbs(core, pa, "icon")
            return cmp.zoomA.pictureState === "icon" && cmp.zoomB.pictureState === "ready"
        }, 5000, "A shows the icon, B its picture")
        verify(cmp.zoomB.follows === cmp.zoomA, "still linked")
        cmp.zoomB.forceActiveFocus()
        keyClick(Qt.Key_Plus)
        verify(Math.abs(cmp.zoomB.zoom - 1.25) < 1e-6, "B zooms alone: " + cmp.zoomB.zoom)
        compare(cmp.zoomA.zoom, 1)
        // Unlinked and linked again while A isn't ready: B stays where it is.
        mouseClick(find(cmp, "compareLink"))
        mouseClick(find(cmp, "compareLink"))
        verify(Math.abs(cmp.zoomB.zoom - 1.25) < 1e-6, "nothing to take from A: " + cmp.zoomB.zoom)
    }

    function test_swap() { // spec: APP-141
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        const A = cmp.zoomA
        const B = cmp.zoomB
        const swap = find(cmp, "compareSwap")
        compare(swap.text, "Swap")
        compare(shown(cmp.shownA), [r2, 1])
        compare(shown(cmp.shownB), [r2, 2])
        // Unlinked, each picture has a view of its own.
        mouseClick(find(cmp, "compareLink"))
        A.zoomAbout(300, 200, 2)
        B.zoomAbout(100, 100, 3)
        const vA = viewOf(A)
        const vB = viewOf(B)
        wait(200)
        mouseClick(swap)
        compare(shown(cmp.shownA), [r2, 2], "A shows B's take")
        compare(shown(cmp.shownB), [r2, 1], "B shows A's take")
        compare(A.path, takePath("img_dock", r2, "t2.png"))
        compare(B.path, takePath("img_dock", r2, "t1.png"))
        compare(cmp.activeSide, "a", "the active side stays")
        compare(current(panel), [r2, 2], "the take that arrived there is current")
        waitPictures(core, cmp)
        near(viewOf(A), vB, "the picture now in A keeps its view")
        near(viewOf(B), vA, "the picture now in B keeps its view")
        // Linked: one view, kept by the picture in A and followed by B.
        mouseClick(find(cmp, "compareLink"))
        A.zoomAbout(400, 300, 1.5)
        const v = viewOf(A)
        wait(200)
        swap.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(shown(cmp.shownA), [r2, 1])
        waitPictures(core, cmp)
        near(viewOf(A), v, "linked: the view stays")
        near(viewOf(B), v, "and B follows it")
    }

    function test_a_kept_view_goes_with_its_picture() { // spec: APP-141
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        const B = cmp.zoomB
        // Unlinked, A zoomed in.
        mouseClick(find(cmp, "compareLink"))
        cmp.zoomA.zoomAbout(300, 200, 2)
        wait(200)
        // Next take, then Swap within the ZoomView's rest (B's picture waits for it), then Next take
        // before B's swapped picture is ready: the take Next take brings comes up at fit, not in the
        // view kept for A's picture.
        cmp.next(1)
        cmp.swap()
        compare(shown(cmp.shownB), [r2, 1])
        compare(B.pictureState, "pending")
        cmp.next(1)
        compare(shown(cmp.shownB), [r2, 2])
        waitPictures(core, cmp)
        compare(B.path, takePath("img_dock", r2, "t2.png"))
        verify(B.atFit, "at fit: " + JSON.stringify(viewOf(B)))
    }

    function test_next_take_wraps() { // spec: APP-141
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        const next = find(cmp, "compareNext")
        compare(next.text, "Next take")
        // The order: round 2 takes 1 to 4, round 3 takes 1 and 2; A holds round 2 take 1.
        const order = [[r2, 3], [r2, 4], [r3, 1], [r3, 2], [r2, 2], [r2, 3]]
        for (const want of order) {
            mouseClick(next)
            compare(shown(cmp.shownB), want, "Next take")
        }
        compare(shown(cmp.shownA), [r2, 1], "A stays")
        compare(cmp.lineB, "Round 2, take 3 of 4 · picked · rated 4 of 5")
        // Plain Right and Left, with the keyboard on a picture.
        cmp.zoomA.forceActiveFocus()
        keyClick(Qt.Key_Right)
        compare(shown(cmp.shownB), [r2, 4])
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        compare(shown(cmp.shownB), [r2, 2])
        keyClick(Qt.Key_Left)
        compare(shown(cmp.shownB), [r3, 2], "Left skips A and wraps")
        compare(cmp.lineB, "Round 3, take 2 of 2 · not flagged · not rated")
        // Shift with an arrow pans; it steps nothing.
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        compare(shown(cmp.shownB), [r3, 2])
        // With A in the middle of the order.
        keyClick(Qt.Key_G)
        panel.grid.choose(r2, 3, false)
        keyClick(Qt.Key_C)
        tryVerify(() => !!panel.compare)
        compare(shown(panel.compare.shownA), [r2, 3])
        compare(shown(panel.compare.shownB), [r2, 4])
        panel.compare.next(-1)
        compare(shown(panel.compare.shownB), [r2, 2], "skips A")
    }

    function test_the_first_two_takes_and_one_take_only() { // spec: APP-141
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        panel.grid.choose(r2, 3, false)
        keyClick(Qt.Key_C)
        tryVerify(() => !!panel.compare)
        compare(shown(panel.compare.shownA), [r2, 3], "A: the Grid's current take")
        compare(shown(panel.compare.shownB), [r2, 4], "B: the next one")
        keyClick(Qt.Key_G)
        panel.grid.choose(r3, 2, false)
        keyClick(Qt.Key_C)
        tryVerify(() => !!panel.compare)
        compare(shown(panel.compare.shownB), [r2, 1], "from the last take, B wraps to the first")
        // One take in all.
        showAsset(core, panel, "img_one", detailOf("img_one", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 1, {}, {},
                                                                                      {qa: {"t1.png": {size: "pass"}}})]), "compare")
        tryVerify(() => !!panel.compare)
        const cmp = panel.compare
        tryVerify(() => cmp.zoomA.activeFocus, 2000)
        tryCompare(find(panel, "currentQaLine"), "text", "Round 2, take 1 · QA size: pass")
        compare(shown(cmp.shownA), [r2, 1])
        compare(cmp.shownB, null)
        compare(cmp.zoomB.path, "")
        const words = find(cmp, "compareWordsB")
        verify(words.visible)
        compare(words.text, "There is no other take to compare.")
        verify(!find(cmp, "compareNext").enabled, "Next take is off")
        compare([find(cmp, "compareNext").Accessible.description, cmp.nextTip.text],
                ["No other take to show.", "No other take to show."], "and says why")
        // The bar over the view has come back with the asset: the button is in its place once that is laid out.
        tryVerify(() => cmp.mapToItem(panel, 0, 0).y >= panel.viewBar.y + panel.viewBar.height && panel.viewBar.height > 0)
        mouseMove(find(cmp, "compareNext"))
        tryVerify(() => cmp.nextTip.visible, 2000, "the tooltip, under the pointer")
        verify(!find(cmp, "compareSwap").enabled, "Swap is off")
        cmp.next(1)
        compare(cmp.shownB, null)
        // The empty side made active (its picture took the keyboard): no take key marks A's take,
        // which isn't the active one; no QA line.
        cmp.zoomB.forceActiveFocus(Qt.TabFocusReason)
        compare(cmp.activeSide, "b")
        compare(cmp.activeTake, null)
        const before = markArgs(core).length
        for (const [key, mods] of [[Qt.Key_P, 0], [Qt.Key_X, 0], [Qt.Key_U, 0], [Qt.Key_0, 0], [Qt.Key_3, 0],
                                   [Qt.Key_P, Qt.ShiftModifier], [Qt.Key_X, Qt.ShiftModifier]])
            keyClick(key, mods)
        wait(50)
        compare(markArgs(core).length, before, "nothing marked while the active side shows no take")
        compare(find(panel, "currentQaLine").text, "", "no QA line while the active side shows no take")
        // A active again: the keys act on its take.
        cmp.zoomA.forceActiveFocus(Qt.TabFocusReason)
        compare(cmp.activeSide, "a")
        compare(cmp.activeTake, {run_id: r2, take: 1})
        keyClick(Qt.Key_P)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_one", run_id: r2, take: 1, flag: "pick", review_view: "compare"})
    }

    // ---- the active side and the keys ---------------------------------------------------------

    function test_keys_on_the_active_side_send_review_view_compare() { // spec: APP-141, APP-143, APP-145
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        tryVerify(() => cmp.zoomA.activeFocus, 2000, "A's picture takes the keyboard")
        compare(cmp.activeSide, "a")
        compare(panel.selection.scope, "active", "Compare writes the active scope")
        keyClick(Qt.Key_P)
        answerMarks(core)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick", review_view: "compare"})
        // Tab to B's picture: B is the active side, its take the Grid's current take.
        keyClick(Qt.Key_Tab)
        verify(cmp.zoomB.activeFocus, "Tab reaches B's picture")
        compare(cmp.activeSide, "b")
        compare(current(panel), [r2, 2])
        for (const [key, want] of [[Qt.Key_X, {flag: "reject"}], [Qt.Key_U, {flag: null}], [Qt.Key_3, {rating: 3}],
                                   [Qt.Key_0, {rating: 0}]]) {
            keyClick(key)
            answerMarks(core)
            compare(markArgs(core).pop(), Object.assign({project: "p", asset_id: "img_dock", run_id: r2, take: 2}, want,
                                                       {review_view: "compare"}))
        }
        // The label keys and B act on the asset, as everywhere.
        keyClick(Qt.Key_6)
        answerMarks(core)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", label: "red"})
        // A click on A's picture makes A active again.
        mouseClick(cmp.zoomA)
        compare(cmp.activeSide, "a")
        compare(current(panel), [r2, 1])
        // Sign-off from the bar goes with "compare".
        verify(panel.bar.visible, "the bar stays")
        // The QA line shows the Grid's current take while Compare has the keyboard.
        const qa = detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {1: "pick", 3: "pick"}, {3: 4},
                                                               {qa: {"t1.png": {size: "pass"}}}),
                                         takesRun(r3, "2026-12-01T09:00:00Z", 2)])
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(qa.structured)))
        cmp.zoomA.forceActiveFocus()
        tryCompare(find(panel, "currentQaLine"), "text", "Round 2, take 1 · QA size: pass")
        tc.host.outside.forceActiveFocus()
        tryCompare(find(panel, "currentQaLine"), "text", "")
    }

    // B active and stepped (Next take, Right, Left): the mark goes to the take B shows.
    function test_b_stepped_while_active_marks_the_take_b_shows() { // spec: APP-141, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        mouseClick(cmp.zoomB)
        compare(cmp.activeSide, "b")
        const markB = (how) => {
            keyClick(Qt.Key_P)
            answerMarks(core)
            const m = markArgs(core).pop()
            compare([m.run_id, m.take], shown(cmp.shownB), how + ": the mark is for B's take")
            compare(m.review_view, "compare")
        }
        mouseClick(find(cmp, "compareNext"))
        compare(shown(cmp.shownB), [r2, 3])
        compare(cmp.activeSide, "b")
        markB("Next take")
        mouseClick(cmp.zoomB)
        keyClick(Qt.Key_Right)
        compare(shown(cmp.shownB), [r2, 4])
        markB("Right")
        keyClick(Qt.Key_Left)
        compare(shown(cmp.shownB), [r2, 3])
        markB("Left")
    }

    function test_signoff_from_the_bar_sends_review_view_compare() { // spec: APP-141, CORE-176
        const core = makeCore()
        const panel = makePanel(core)
        compareOn(core, panel, "img_dock", detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 2, {1: "pick"})]))
        const button = find(panel.bar, "signoffButton")
        tryVerify(() => button.enabled, 2000)
        waitForItemPolished(panel.bar)
        mouseClick(button)
        tryVerify(() => open(core, "asset.signoff").length === 1, 2000)
        compare(open(core, "asset.signoff")[0].args.review_view, "compare")
        compare(open(core, "asset.signoff")[0].args.takes, [1])
    }

    function test_the_active_side_is_shown() { // spec: APP-141, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        tryVerify(() => cmp.zoomA.activeFocus)
        const ringA = find(cmp, "compareActiveRingA")
        const ringB = find(cmp, "compareActiveRingB")
        verify(ringA.visible && !ringB.visible, "A's edge")
        compare(String(ringA.border.color), String(Theme.accent))
        compare(String(find(cmp, "compareLineA").color), String(Theme.text))
        compare(String(find(cmp, "compareLineB").color), String(Theme.textMuted))
        verify(LilShim.accessibleOf(find(cmp, "compareSlotA")).name.endsWith(", active side"),
               LilShim.accessibleOf(find(cmp, "compareSlotA")).name)
        verify(!LilShim.accessibleOf(find(cmp, "compareSlotB")).name.endsWith(", active side"))
        // The ring stays while the keyboard is elsewhere (it isn't the focus ring).
        mouseClick(find(cmp, "compareNext"))
        verify(ringA.visible && !ringB.visible, "still A's")
        compare(cmp.activeSide, "a")
        mouseClick(cmp.zoomB)
        verify(!ringA.visible && ringB.visible, "B's edge")
        compare(String(find(cmp, "compareLineB").color), String(Theme.text))
        verify(LilShim.accessibleOf(find(cmp, "compareSlotB")).name.endsWith(", active side"))
        // The interface Task 24 builds on.
        compare(cmp.zoomA.objectName, "comparePictureA")
        compare(cmp.zoomB.objectName, "comparePictureB")
    }

    function test_shift_p_moves_no_slot() { // spec: APP-141, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        cmp.next(1)
        compare(shown(cmp.shownB), [r2, 3])
        tryVerify(() => cmp.zoomA.activeFocus)
        let changes = 0
        const count = () => { ++changes }
        panel.grid.currentTakeChanged.connect(count)
        try {
            // Shift+P flags A's take and moves the Grid on, to a take in neither slot: A's take is
            // current again, once.
            keyClick(Qt.Key_P, Qt.ShiftModifier)
            compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick", review_view: "compare"})
            tryCompare(panel.grid, "currentTake", 1)
            wait(100)
            compare(current(panel), [r2, 1], "A's take is current again")
            compare(changes, 2, "one move, one write back")
            compare(shown(cmp.shownA), [r2, 1], "no slot moves")
            compare(shown(cmp.shownB), [r2, 3])
            answerMarks(core)
            core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(
                detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {1: "pick", 3: "pick"}, {3: 4}),
                                      takesRun(r3, "2026-12-01T09:00:00Z", 2)]).structured)))
            wait(100)
            compare(changes, 2, "a re-read writes nothing")
            compare(cmp.lineA, "Round 2, take 1 of 4 · picked · not rated")
            // The Grid's current take moved to B's take: B is the active side.
            panel.grid.choose(r2, 3, false)
            tryCompare(cmp, "activeSide", "b")
            tryVerify(() => cmp.zoomB.activeFocus, 2000, "the keyboard goes with it")
            // To a take in neither: B's is current again.
            changes = 0
            panel.grid.choose(r3, 1, false)
            tryCompare(panel.grid, "currentTake", 3)
            wait(100)
            compare(current(panel), [r2, 3])
            compare(changes, 2)
        } finally {
            panel.grid.currentTakeChanged.disconnect(count)
        }
    }

    // A take key handled before Compare settles (both already queued while the GUI thread was busy;
    // sent here from a handler of the change) acts only on the take the view shows as active, which
    // is the Grid's current take: else it does nothing.
    function test_a_key_before_the_settle_after_shift_p() { // spec: APP-141, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        cmp.next(1)
        compare(shown(cmp.shownB), [r2, 3])
        tryVerify(() => cmp.zoomA.activeFocus)
        // Shift+P picks A's take and moves the Grid on, to take 2 (in neither slot); X comes in that
        // same pass.
        let sent = false
        const onMove = () => {
            if (sent)
                return
            sent = true
            panel._key("flag.reject")
        }
        panel.grid.currentTakeChanged.connect(onMove)
        try {
            keyClick(Qt.Key_P, Qt.ShiftModifier)
        } finally {
            panel.grid.currentTakeChanged.disconnect(onMove)
        }
        verify(sent, "X came before the settle")
        answerMarks(core)
        tryCompare(panel.grid, "currentTake", 1)
        wait(50)
        compare(markArgs(core).map(m => [m.run_id, m.take, m.flag]), [[r2, 1, "pick"]], "the pick for A's take, nothing else")
        // Settled: the same key acts on the take shown as active.
        keyClick(Qt.Key_X)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "reject", review_view: "compare"})
    }

    function test_a_key_before_the_settle_after_a_reread() { // spec: APP-141, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        panel.grid.choose(r3, 1, false)
        keyClick(Qt.Key_C)
        tryVerify(() => !!panel.compare && panel.compare.zoomA.activeFocus, 2000)
        const cmp = panel.compare
        compare(shown(cmp.shownA), [r3, 1])
        compare(shown(cmp.shownB), [r3, 2])
        // A re-read closes A's round; P comes in that same pass.
        let sent = false
        const onRead = () => {
            if (sent)
                return
            sent = true
            panel._key("flag.pick")
        }
        panel.detail.updated.connect(onRead)
        try {
            core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(
                detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {3: "pick"}, {3: 4}),
                                      takesRun(r3, "2026-12-01T09:00:00Z", 2, {}, {}, {}, null, "rejected")]).structured)))
            tryVerify(() => sent, 2000)
        } finally {
            panel.detail.updated.disconnect(onRead)
        }
        tryVerify(() => !!cmp.shownA && cmp.shownA.run_id === r2, 2000, "A moved to a take still there")
        wait(50)
        compare(markArgs(core).length, 0, "nothing marked: the take then current was shown nowhere")
        // Settled: the same key acts on the take shown as active.
        compare(shown(cmp.shownA), [r2, 1])
        keyClick(Qt.Key_P)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick", review_view: "compare"})
    }

    function test_a_slot_whose_take_is_gone() { // spec: APP-141
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        cmp.next(1)
        cmp.next(1)
        cmp.next(1)
        compare(shown(cmp.shownB), [r3, 1])
        // Round 3 closed: B takes the next take in the order that isn't A's (after round 3 the order
        // wraps to round 2's take 1, A's, so take 2).
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(
            detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {3: "pick"}, {3: 4}),
                                  takesRun(r3, "2026-12-01T09:00:00Z", 2, {}, {}, {}, null, "rejected")]).structured)))
        tryVerify(() => cmp.shownB && cmp.shownB.run_id === r2, 2000, "B moved to a take still there")
        compare(shown(cmp.shownB), [r2, 2], "the next in the order that isn't A's")
        compare(shown(cmp.shownA), [r2, 1])
        compare(current(panel), [r2, 1])
        // One take left, A's: B has none.
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(
            detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 1)]).structured)))
        tryVerify(() => cmp.shownB === null, 2000, "nothing left for B")
        compare(find(cmp, "compareWordsB").text, "There is no other take to compare.")
        verify(find(cmp, "compareWordsB").visible)
    }

    // ---- sizes --------------------------------------------------------------------------------

    function test_no_512_request_at_speed() { // spec: APP-141, P4c-R14, P4c-R27
        const core = makeCore()
        const dir = TestFiles.newDir("compare-speed")
        TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, loupe: "speed"}))
        const panel = makePanel(core, dir)
        const cmp = compareOn(core, panel, "img_dock")
        verify(cmp.zoomA.quality && cmp.zoomB.quality, "the large sizes, whatever the setting")
        const asks = thumbAsks(core)
        verify(!asks.some(a => a.tier === 512), "no 512-tier request")
        const large = asks.filter(a => a.large_px).reduce((l, a) => l.concat(a.items.map(i => i.path)), [])
        verify(large.indexOf(takePath("img_dock", r2, "t1.png")) >= 0 && large.indexOf(takePath("img_dock", r2, "t2.png")) >= 0,
               "both pictures at a large size: " + JSON.stringify(large))
        // Versions mode alike.
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.0.0", "1.0.0"]}, false)
        tryVerify(() => thumbAsks(core).some(a => a.large_px && a.items.some(i => i.path === versionPath("img_dock", "1.0.0", "a.png"))),
                  2000, "the version's picture asked at a large size")
        wait(300)
        verify(!thumbAsks(core).some(a => a.tier === 512), "no 512-tier request in versions mode")
    }

    // ---- two sealed versions ------------------------------------------------------------------

    function test_versions_mode_has_no_culling_or_signoff_and_reads_read_only() { // spec: APP-141, APP-113, P4c-R8
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", sealedAndOpen("img_dock"))
        verify(panel.hasOpenRound, "an open round")
        verify(panel.bar.visible && panel.banner.visible, "Grid: the bar and the banner")
        const before = current(panel)
        verify(before[1] > 0)
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, true)
        compare(panel.view, "compare")
        verify(panel.versionsMode, "versions mode")
        tryVerify(() => !!panel.compare, 2000, "Compare is made")
        const cmp = panel.compare
        compare(shown(cmp.shownA), ["1.1.0"])
        compare(shown(cmp.shownB), ["1.0.0"])
        compare(cmp.zoomA.path, versionPath("img_dock", "1.1.0", "b.png"))
        compare(cmp.zoomB.path, versionPath("img_dock", "1.0.0", "a.png"))
        compare(cmp.lineA, "Version 1.1.0")
        compare(cmp.lineB, "Version 1.0.0")
        waitPictures(core, cmp)
        const readOnly = find(cmp, "compareReadOnly")
        verify(readOnly.visible)
        compare(readOnly.text, "Read-only")
        verify(readOnly.Accessible.name !== "")
        compare(find(cmp, "compareNext").text, "Next version")
        verify(!panel.bar.visible, "no sign-off bar")
        verify(!panel.banner.visible, "no banner, no Override")
        tryVerify(() => cmp.zoomA.activeFocus, 2000)
        // No take key marks anything, on either side; the Grid's current take stays.
        const keys = [[Qt.Key_P, 0], [Qt.Key_X, 0], [Qt.Key_U, 0], [Qt.Key_P, Qt.ShiftModifier], [Qt.Key_X, Qt.ShiftModifier],
                      [Qt.Key_0, 0], [Qt.Key_1, 0], [Qt.Key_2, 0], [Qt.Key_3, 0], [Qt.Key_4, 0], [Qt.Key_5, 0]]
        for (const [key, mods] of keys)
            keyClick(key, mods)
        mouseClick(cmp.zoomB)
        compare(cmp.activeSide, "b")
        for (const [key, mods] of keys)
            keyClick(key, mods)
        wait(50)
        compare(markArgs(core).length, 0, "nothing marked")
        compare(current(panel), before, "the Grid's current take untouched")
        compare(panel.message.text, "", "and nothing said")
        // Nor do the bar's sign-off and the banner's Override, reached from their own signals.
        panel.bar.signOff(r3, [1], "minor", [])
        panel.banner.overrideRequested(r3, 1, "1.1.0")
        wait(50)
        compare(callsOf(core, "asset.signoff").length, 0, "no sign-off in versions mode")
        // 6 to 9 and B act on the asset, as everywhere.
        keyClick(Qt.Key_6)
        answerMarks(core)
        compare(markArgs(core), [{project: "p", asset_id: "img_dock", label: "red"}])
        keyClick(Qt.Key_B)
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "B reads the quick collection")
        // Swap, the link, the layout, Fit and 100% work.
        mouseClick(find(cmp, "compareSwap"))
        compare(shown(cmp.shownA), ["1.0.0"])
        compare(cmp.activeSide, "b")
        compare(current(panel), before, "a swap touches no take")
        waitPictures(core, cmp)
        mouseClick(find(cmp, "compareFull"))
        verify(cmp.zoomB.atFull, "100% on the active side")
        verify(Math.abs(cmp.zoomA.zoom - cmp.zoomB.zoom) < 1e-6, "A with it, through the link")
        mouseClick(find(cmp, "compareFit"))
        verify(cmp.zoomB.atFit && cmp.zoomA.atFit)
        mouseClick(find(cmp, "compareLayout"))
        verify(panel.compareStacked)
        compare(markArgs(core).length, 1, "still only the label")
    }

    function test_compare_versions_waits_for_the_read() { // spec: APP-113, APP-141
        // Before the panel is shown.
        let core = makeCore()
        let panel = makePanel(core, "", false)
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, false)
        compare(panel.view, "compare")
        compare(open(core, "asset.get").length, 0, "nothing read while not shown")
        verify(!panel.compare)
        tc.host.shown = true
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "read once shown")
        verify(!panel.compare, "not before the read")
        core.respond(open(core, "asset.get")[0].id, sealedAndOpen("img_dock"))
        tryVerify(() => !!panel.compare, 2000)
        verify(panel.versionsMode)
        compare(panel.compare.lineA, "Version 1.1.0")
        // For another asset than the one shown.
        core = makeCore()
        panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        panel.compareVersions({ref: ref("img_two"), versions: ["1.0.0", "1.1.0"]}, true)
        compare(panel.detail.assetRef, ref("img_two"), "that asset is shown")
        verify(!panel.compare, "it waits for the read")
        tryVerify(() => open(core, "asset.get").length === 1, 3000)
        core.respond(open(core, "asset.get")[0].id, sealedAndOpen("img_two"))
        tryVerify(() => !!panel.compare, 2000)
        verify(panel.versionsMode)
        compare(panel.compare.zoomA.path, versionPath("img_two", "1.0.0", "a.png"))
        tryVerify(() => panel.compare.zoomA.activeFocus, 2000, "with focus, it takes the keyboard")
        // The same asset under a ref with a version: no new read.
        const gets = callsOf(core, "asset.get").length
        panel.compareVersions({ref: ref("img_two") + "@1.1.0", versions: ["1.1.0", "1.0.0"]}, false)
        wait(200)
        compare(callsOf(core, "asset.get").length, gets, "the same asset")
        compare(panel.compare.lineA, "Version 1.1.0")
        // Dropped by a workspace change.
        // Not pinned: the shown asset's change drops it first, so the panel's own drop goes unseen.
        panel.compareVersions({ref: ref("img_two"), versions: ["1.0.0", "1.1.0"]}, false)
        verify(panel.versionsMode)
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: "ws2", path: "D:/art/quay"}})
        verify(!panel.versionsMode, "dropped by a workspace change")
        core.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
        verify(!panel.versionsMode, "and not back")
        // Dropped when the selection shows another asset.
        core = makeCore()
        panel = makePanel(core)
        showAsset(core, panel, "img_dock", sealedAndOpen("img_dock"))
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.0.0", "1.1.0"]}, false)
        verify(panel.versionsMode)
        panel.selection.active = ref("img_dock") + "@1.1.0"
        panel.selection.selectionChanged()
        verify(panel.versionsMode, "the same asset under another ref keeps it")
        panel.selection.active = ref("img_two")
        panel.selection.selectionChanged()
        verify(!panel.versionsMode, "another asset drops it")
        panel.selection.active = ref("img_dock")
        panel.selection.selectionChanged()
        verify(!panel.versionsMode, "and the first asset shown again doesn't bring it back")
        panel.selection.active = ref("img_two")
        panel.selection.selectionChanged()
        // Dropped when the asset is gone.
        tryVerify(() => open(core, "asset.get").length === 1, 3000)
        core.respond(open(core, "asset.get")[0].id, sealedAndOpen("img_two"))
        tryVerify(() => panel.detail.loaded)
        panel.compareVersions({ref: ref("img_two"), versions: ["1.0.0", "1.1.0"]}, false)
        tryVerify(() => !!panel.compare)
        core.emit("asset:" + ref("img_two"), "event", {kind: "trashed", entry_id: "t_1"})
        tryVerify(() => panel.detail.gone, 3000, "the asset is gone")
        verify(!panel.versionsMode, "dropped when the asset is gone")
    }

    function test_the_same_compare_versions_again_changes_nothing() { // spec: APP-113, APP-141
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", sealedAndOpen("img_dock"))
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel.compare && panel.compare.zoomA.activeFocus, 2000)
        const cmp = panel.compare
        mouseClick(cmp.zoomB)
        compare(cmp.activeSide, "b")
        verify(cmp.zoomB.activeFocus)
        // The same asset (also under a ref with a version) and the same two versions: B stays active
        // and keeps the keyboard.
        for (const [r, focus] of [[ref("img_dock"), true], [ref("img_dock"), false], [ref("img_dock") + "@1.1.0", true]]) {
            panel.compareVersions({ref: r, versions: ["1.1.0", "1.0.0"]}, focus)
            compare(cmp.activeSide, "b", r + ", focus " + focus)
            verify(cmp.zoomB.activeFocus, "the keyboard stays: " + r + ", focus " + focus)
        }
        verify(panel.compare === cmp, "the same Compare")
        // Another pair starts anew, A active.
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.0.0", "1.1.0"]}, true)
        compare(shown(cmp.shownA), ["1.0.0"])
        compare(cmp.activeSide, "a")
        verify(cmp.zoomA.activeFocus)
    }

    // Model (newest first): 1.1.0, 1.0.5 (cloud-only), 1.0.0, 0.9.0 (legacy, no picture).
    function fourVersions(id) {
        return sealedAndOpen(id, [Shapes.legacyVersion("p", id, "0.9.0"),
                                  {version: "1.0.0", ref: ref(id) + "@1.0.0#sha256=" + "a".repeat(64), legacy: false},
                                  Shapes.cloudOnlyVersion("p", id, "1.0.5"),
                                  {version: "1.1.0", ref: ref(id) + "@1.1.0#sha256=" + "b".repeat(64), legacy: false}])
    }

    function test_next_version_skips_cloud_only_and_wraps() { // spec: APP-141, APP-113
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", fourVersions("img_dock"))
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel.compare)
        const cmp = panel.compare
        const next = find(cmp, "compareNext")
        verify(next.enabled)
        compare(next.Accessible.description, "", "no reason while it is on")
        mouseClick(next)
        compare(shown(cmp.shownB), ["0.9.0"])
        mouseClick(next)
        compare(shown(cmp.shownB), ["1.0.0"], "wraps, skipping A's and the cloud-only one")
        tryVerify(() => cmp.zoomA.activeFocus || cmp.zoomB.activeFocus || next.activeFocus)
        cmp.zoomA.forceActiveFocus()
        keyClick(Qt.Key_Left)
        compare(shown(cmp.shownB), ["0.9.0"], "Left: back, wrapping")
        keyClick(Qt.Key_Right)
        compare(shown(cmp.shownB), ["1.0.0"])
        compare(shown(cmp.shownA), ["1.1.0"], "A stays")
        // With no other version to show, it is off.
        showAsset(core, panel, "img_two", sealedAndOpen("img_two"))
        panel.compareVersions({ref: ref("img_two"), versions: ["1.1.0", "1.0.0"]}, false)
        tryVerify(() => !!panel.compare)
        verify(!find(panel.compare, "compareNext").enabled, "off: no other version")
        compare([find(panel.compare, "compareNext").Accessible.description, panel.compare.nextTip.text],
                ["No other version to show.", "No other version to show."], "and says why")
    }

    function test_the_three_slot_texts() { // spec: APP-141, APP-113, ARCH-060
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", fourVersions("img_dock"))
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "9.9.9"]}, false)
        tryVerify(() => !!panel.compare)
        let cmp = panel.compare
        compare(cmp.zoomB.path, "")
        compare(find(cmp, "compareWordsB").text, "Version 9.9.9 isn't in this asset.")
        verify(find(cmp, "compareWordsB").visible)
        verify(!find(cmp, "compareWordsA").visible)
        // A legacy version: no display file.
        panel.compareVersions({ref: ref("img_dock"), versions: ["0.9.0", "1.0.0"]}, false)
        tryCompare(panel.compare, "lineA", "Version 0.9.0")
        cmp = panel.compare
        compare(cmp.zoomA.path, "")
        compare(find(cmp, "compareWordsA").text, "No picture is recorded for version 0.9.0.")
        // A cloud-only version named in the request: its file asks the service, which answers the
        // icon, shown by the ZoomView.
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.5"]}, false)
        tryCompare(panel.compare, "lineB", "Version 1.0.5")
        compare(find(panel.compare, "compareWordsB").text, "No picture is recorded for version 1.0.5.",
                "the fixture's cloud-only version has no sealing run either")
        // A hostile version string: plain, without bidi controls, cut to 40 characters.
        const hostile = "<b>x</b>\u202E" + "9".repeat(100)
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", hostile]}, false)
        tryVerify(() => panel.compare && panel.compare.shownB && panel.compare.shownB.version === hostile)
        const w = find(panel.compare, "compareWordsB")
        compare(w.textFormat, Text.PlainText)
        verify(w.text.indexOf("\u202E") < 0, "no bidi control")
        verify(w.text.indexOf("<b>x</b>") >= 0, "markup as written")
        verify(w.text.length < 80, "cut: " + w.text.length)
        compare(find(panel.compare, "compareLineB").textFormat, Text.PlainText)
        verify(panel.compare.lineB.indexOf("\u202E") < 0)
    }

    // The core's own asset with sounds in place of pictures (a.wav, b.wav), sealed, no open round.
    function sealedSounds(id) {
        const all = JSON.parse(JSON.stringify(Shapes.assetGetResult("p", id)).replace(/\.png"/g, ".wav\""))
        all.display.media_kind = "audio"
        return Shapes.tool(Object.assign(all, {candidate_runs: all.candidate_runs.slice(0, 2), runs_waiting: 0}))
    }

    function test_versions_show_the_assets_kind() { // spec: APP-141, APP-113, P4c-R37
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "snd_bell", sealedSounds("snd_bell"))
        panel.compareVersions({ref: ref("snd_bell"), versions: ["1.1.0", "1.0.0"]}, false)
        tryVerify(() => !!panel.compare, 2000)
        const cmp = panel.compare
        compare([cmp.zoomA.path, cmp.zoomB.path], [versionPath("snd_bell", "1.1.0", "b.wav"), versionPath("snd_bell", "1.0.0", "a.wav")])
        compare([cmp.zoomA.mediaKind, cmp.zoomB.mediaKind], ["audio", "audio"], "the asset's kind, for the placeholder")
        // The service answers the icon: the kind's own.
        tryVerify(() => {
            for (const c of open(core, "app/thumbs.request"))
                core.respond(c.id, {status: "ok", thumbs: (c.args.items || []).map(i => ({path: i.path, sha256: sha, media_kind: "audio",
                                                                                         renderer: "icon@1", state: "icon", px: c.args.large_px}))})
            return cmp.zoomA.pictureState === "icon" && cmp.zoomB.pictureState === "icon"
        }, 5000, "both show the icon")
        compare(find(cmp.zoomA, "zoomNoPreview").children[0].kind, "audio")
    }

    function test_a_hostile_request_is_ignored() { // spec: APP-113, ARCH-060
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        const warning = "Review: compareVersions needs an asset of this workspace and two versions, so it is ignored."
        const bad = [{ref: ref("img_dock"), versions: "1.0.0"},
                     {ref: ref("img_dock"), versions: ["1.0.0"]},
                     {ref: ref("img_dock"), versions: ["1.0.0", 2]},
                     {ref: ref("img_dock"), versions: ["1.0.0", "1.1.0", "1.2.0"]},
                     {ref: "inbox/i_1", versions: ["1.0.0", "1.1.0"]},
                     {ref: "lil://ffffffffffffffff/p/img_dock", versions: ["1.0.0", "1.1.0"]},
                     {versions: ["1.0.0", "1.1.0"]},
                     null]
        for (const arg of bad) {
            ignoreWarning(warning)
            panel.compareVersions(arg, true)
            compare(panel.view, "grid", JSON.stringify(arg))
            verify(!panel.versionsMode)
            compare(panel.detail.assetRef, ref("img_dock"))
        }
    }

    function test_c_in_versions_mode_ends_it() { // spec: APP-141, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", sealedAndOpen("img_dock"))
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel.compare && panel.compare.zoomA.activeFocus, 2000)
        keyClick(Qt.Key_C)
        verify(!panel.versionsMode, "C ends versions mode")
        tryVerify(() => !!panel.compare && !panel.compare.versionsMode, 2000, "Compare with takes")
        compare(panel.compare.lineA, "Round 3, take 1 of 2 · picked · rated 4 of 5")
        verify(panel.bar.visible, "the bar is back")
        verify(!find(panel.compare, "compareReadOnly").visible)
        compare(find(panel.compare, "compareNext").text, "Next take")
        // E, G and N end it too; with no open round, C shows the nothing-to-review text.
        showAsset(core, panel, "img_two", sealedOnly("img_two"))
        panel.compareVersions({ref: ref("img_two"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel.compare)
        verify(!find(panel, "nothingToReview").visible)
        keyClick(Qt.Key_C)
        verify(!panel.versionsMode)
        tryVerify(() => !panel.compare, 2000)
        verify(find(panel, "nothingToReview").visible, "nothing to review")
        panel.compareVersions({ref: ref("img_two"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel.compare)
        keyClick(Qt.Key_E)
        verify(!panel.versionsMode, "E ends it")
    }

    // ---- cost ---------------------------------------------------------------------------------

    function test_nothing_of_compare_exists_while_the_grid_shows() { // spec: APP-141, P4c-R14
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        verify(!panel.compare)
        compare(findAll(panel, "compareView").length, 0)
        verify(!find(panel, "compareLoader").active)
        wait(200)
        verify(!thumbAsks(core).some(a => a.large_px), "no large size asked")
        keyClick(Qt.Key_C)
        tryVerify(() => !!panel.compare)
        waitPictures(core, panel.compare)
        keyClick(Qt.Key_G)
        tryVerify(() => !panel.compare)
        compare(findAll(panel, "compareView").length, 0, "gone with the view")
        const n = thumbAsks(core).length
        wait(300)
        compare(thumbAsks(core).filter(a => a.large_px).length, thumbAsks(core).slice(0, n).filter(a => a.large_px).length,
                "nothing large asked after")
    }

    function test_version_roles_are_the_bridges() { // spec: APP-113
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", fourVersions("img_dock"))
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.1.0", "1.0.0"]}, false)
        tryVerify(() => !!panel.compare)
        const names = panel.compare.versionRoleNames
        const m = panel.detail.versions
        for (let row = 0; row < m.rowCount(); ++row) {
            const r = m.get(row)
            compare(Object.keys(r).sort(), names.slice().sort(), "row " + row)
            for (const name of names)
                compare(m.data(m.index(row, 0), panel.compare.versionRole(name)), r[name], name)
        }
    }

    // ---- accessibility ------------------------------------------------------------------------

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const cmp = compareOn(core, panel, "img_dock")
        compare(walk.report(panel), [])
        verify(walk.interactiveCount(panel) >= 8, "the walk saw the controls")
        const chain = walk.tabChain(panel)
        const order = ["compareLayout", "compareLink", "compareSwap", "compareNext", "compareFit", "compareFull"]
                      .map(n => find(cmp, n)).concat([cmp.zoomA, cmp.zoomB])
        for (const item of order)
            verify(chain.indexOf(item) >= 0, "in the tab chain: " + item)
        for (let i = 1; i < order.length; ++i)
            verify(chain.indexOf(order[i - 1]) < chain.indexOf(order[i]), "in order: " + order[i])
        for (const item of order.slice(0, 6)) {
            const a = LilShim.accessibleOf(item)
            verify(a.name !== "", "named: " + item.objectName)
        }
        compare(LilShim.accessibleOf(cmp.zoomA).name, "t1.png, fit")
        // Stacked, and two sealed versions.
        mouseClick(find(cmp, "compareLayout"))
        compare(walk.report(panel), [])
        showAsset(core, panel, "img_two", sealedAndOpen("img_two"))
        panel.compareVersions({ref: ref("img_two"), versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => !!panel.compare)
        waitPictures(core, panel.compare)
        compare(walk.report(panel), [])
        compare(LilShim.accessibleOf(panel.compare.zoomA).name, "b.png, fit")
    }
}
