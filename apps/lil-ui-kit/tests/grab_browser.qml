// grab_browser: the Asset browser (APP-147, APP-157; Appendix J "Asset browser") offscreen, saved as
// <grab dir>/browser-<state>.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer,
// on FakeCore's scripted answers: the panel alone at the shell's 1280 x 800 with the mockup's tiles
// (approved with its version, in review with rounds waiting, stale, blocked, a working document, a
// linked outside file, open notes, rated with a label, deprecated and dimmed, needs repair) at tile
// sizes 160 and 256; a selection of three with the keyboard's ring on the current tile; a tile's
// stack open on its latest round's four takes (one picked, one rejected); a stack of nine takes
// scrolled to its last; and a tile's tooltip. Every thumbnail is one fixture PNG. Each grab must
// have its window's size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabBrowser"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    // One of the spec tests' fixtures, as tst_thumb_image's thumbnails.
    readonly property url pngUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    readonly property string pngFile: decodeURIComponent(pngUrl.toString().replace(/^file:\/\/\//, ""))

    Component {
        id: fakeComponent
        FakeCore {
            project: "harbor"
            workspace: ({id: "ws1", path: "D:/art/harbor"})
        }
    }

    Component {
        id: selectionComponent
        Selection {}
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property int tilePx: 160
            readonly property alias panel: panel
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            BrowserPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Asset browser"
                shown: true
                tilePx: host.tilePx
            }
        }
    }

    property var answered: ({})
    // The takes in the crane's open round.
    property int craneTakes: 4

    function init() {
        answered = {}
        craneTakes = 4
    }

    function cleanup() {
        Thumbs.core = null
    }

    function s(id, over) {
        return Shapes.assetSummary("harbor", id, over)
    }

    // The mockup's tiles, then plain ones to fill the window.
    function assets() {
        const list = [
            s("bg_harbor_dusk", {status: "approved", approved_version: "1.4.0", rating: 4, label: "green",
                                 last_change: {to: "approved", by: "user", utc: "2026-12-01T00:00:00Z"}}),
            s("chr_crane", {status: "in_review", runs_waiting: 2, open_notes: 3}),
            s("prop_lantern", {status: "stale", approved_version: "2.1.0"}),
            s("fx_spray", {status: "blocked"}),
            s("ui_title_card", {working_doc: true, status: "in_progress"}),
            s("bg_pier_matte", {external: true, status: "candidate", rating: 3}),
            s("chr_gull", {status: "draft", open_notes: 1, label: "red"}),
            s("bg_old_quay", {status: "deprecated", approved_version: "1.0.0"}),
            s("prop_net", {needs_repair: true, repair: {kind: "moved"}, status: "approved", approved_version: "1.0.2"})
        ]
        for (let i = 0; i < 24; ++i)
            list.push(s("sketch_" + String(i + 1).padStart(2, "0"), {status: i % 3 === 0 ? "approved" : "candidate",
                                                                    approved_version: i % 3 === 0 ? "1.0." + i : null,
                                                                    rating: i % 6}))
        return list
    }

    // The crane's open round with four takes: 1 picked, 3 rejected.
    function craneDetail() {
        const run = "r_20261201_0900"
        const file = (name, take, extra) =>
            Object.assign({path: "candidates/" + run + "/" + name, role: "candidate", sha256: "a".repeat(64),
                           take: take, primary: true}, extra || {})
        const base = Shapes.assetGetResult("harbor", "chr_crane", {status: "in_review"})
        const runs = base.candidate_runs.slice(0, 2)
        const files = [file("take1.png", 1, {flag: "pick", rating: 4}), file("take2.png", 2),
                       file("take3.png", 3, {flag: "reject"}), file("take4.png", 4, {rating: 2})]
        for (let t = 5; t <= craneTakes; ++t)
            files.push(file("take" + t + ".png", t, t % 3 === 0 ? {flag: "reject"} : {}))
        runs.push({run_id: run, path: "candidates/" + run + "/", status: "open", created: "2026-12-01T09:00:00Z",
                   target_version: "1.2.0", selected: null, signed_off: null, files: files.slice(0, craneTakes)})
        return Shapes.tool(Object.assign(base, {candidate_runs: runs}))
    }

    // Answers what is open: the source list's lists (the project shown among them), the pages over
    // `all`, `asset.get` with the crane's detail, and every thumbnail ready with the fixture.
    function answerOpen(core, all) {
        for (const c of core.calls) {
            if (answered[c.id] || core.cancelled.indexOf(c.id) >= 0)
                continue
            if (c.name === "projects.list") {
                answered[c.id] = true
                core.respond(c.id, Shapes.projectsList([{project: "harbor", name: "Harbor", status: "active", assets: all.length}]))
            } else if (c.name === "collections.list") {
                answered[c.id] = true
                core.respond(c.id, Shapes.collectionsList([Shapes.quickCollection()]))
            } else if (c.name === "inbox.list") {
                answered[c.id] = true
                core.respond(c.id, Shapes.inboxPage([]))
            } else if (c.name === "assets.query") {
                answered[c.id] = true
                core.respond(c.id, core.assetsQueryAnswer(c.args, all))
            } else if (c.name === "asset.get") {
                answered[c.id] = true
                core.respond(c.id, craneDetail())
            } else if (c.name === "app/thumbs.request") {
                const views = {}
                for (const i of c.args.items || [])
                    views[i.path] = {state: "ready", sha256: i.sha256 || "a".repeat(64), file: pngFile}
                answered[c.id] = true
                core.answerThumbs(views)
            }
        }
    }

    function distinctColours(img) {
        const seen = {}
        let n = 0
        for (let y = 0; y < img.height; y += 7) {
            for (let x = 0; x < img.width; x += 7) {
                const c = String(img.pixel(x, y))
                if (!seen[c]) {
                    seen[c] = true
                    ++n
                }
            }
        }
        return n
    }

    function save(host, core, all, state) {
        for (let i = 0; i < 10; ++i) {
            answerOpen(core, all)
            wait(60)
        }
        compare(host.width, 1280)
        const img = grabImage(host.contentItem)
        const dpr = host.devicePixelRatio
        compare(img.width, Math.round(host.width * dpr))
        compare(img.height, Math.round(host.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/browser-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("browser-" + state + ".png") >= 0)
    }

    // The panel at `tilePx`, active, deprecated assets shown, its first page in.
    function makeHost(tilePx, all) {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core, tilePx: tilePx})
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        host.panel.filters = {deprecated: "show"}
        tryVerify(() => {
            answerOpen(core, all)
            return host.panel.assets.loaded && host.panel.grid.count === all.length
        }, 5000, "the page is in")
        return [host, core]
    }

    function test_grab_grid_160() { // spec: APP-147
        const all = assets()
        const [host, core] = makeHost(160, all)
        save(host, core, all, "grid-160")
    }

    function test_grab_grid_96() { // spec: APP-147, APP-038
        const all = assets()
        const [host, core] = makeHost(96, all)
        save(host, core, all, "grid-96")
    }

    function test_grab_grid_256() { // spec: APP-147, APP-038
        const all = assets()
        const [host, core] = makeHost(256, all)
        save(host, core, all, "grid-256")
    }

    function test_grab_selection() { // spec: APP-147, APP-156
        const all = assets()
        const [host, core] = makeHost(160, all)
        const g = host.panel.grid
        g.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => g.activeFocus, 2000)
        g.selectRow(2, "only")
        g.selectRow(4, "range")
        g.setCurrent(10)
        save(host, core, all, "selection")
    }

    function test_grab_stack() { // spec: APP-147, APP-163
        const all = assets()
        const [host, core] = makeHost(160, all)
        const g = host.panel.grid
        g.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => g.activeFocus, 2000)
        g.selectRow(1, "only")
        keyClick(Qt.Key_Return)
        compare(g.expandedRef, ws + "harbor/chr_crane")
        tryVerify(() => {
            answerOpen(core, all)
            return host.panel.takeStack.round === 3
        }, 5000, "the crane's round 3")
        compare(host.panel.takeStack.takeCount, 4)
        keyClick(Qt.Key_Right)
        save(host, core, all, "stack")
    }

    function test_grab_stack_of_nine_scrolled() { // spec: APP-147, APP-163, APP-142
        craneTakes = 9
        const all = assets()
        const [host, core] = makeHost(160, all)
        const g = host.panel.grid
        g.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => g.activeFocus, 2000)
        g.selectRow(1, "only")
        keyClick(Qt.Key_Return)
        tryVerify(() => {
            answerOpen(core, all)
            return host.panel.takeStack.takeCount === 9
        }, 5000, "the crane's nine takes")
        for (let i = 0; i < 8; ++i)
            keyClick(Qt.Key_Right)
        compare(host.panel.takeStack.currentTake, 9)
        save(host, core, all, "stack-9-takes")
    }

    function test_grab_tooltip() { // spec: APP-147
        const all = assets()
        const [host, core] = makeHost(160, all)
        const g = host.panel.grid
        g.hoveredIndex = 0
        tryVerify(() => g.tooltip.opened, 3000, "the tooltip shows")
        save(host, core, all, "tooltip")
        verify(g.tooltip.opened, "still shown")
    }
}
