// grab_inspector: the Inspector (APP-145, APP-148; Appendix J "Inspector"; OD-16) offscreen with one
// asset, saved as <grab dir>/inspector-<state>.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs)
// for the reviewer, on FakeCore's answers in the core's shapes: the panel alone at a side dock's
// 360 x 800, the asset's picture one fixture PNG. The states: the Info tab with tags, a rating, a
// label, the approved version's recipe and the status log (its statuses filter links); the File
// preset; the Links tab with an input that is fine, one renamed since (its "Now:" line), one that
// made the asset stale, a broken one and a library input; the asset
// gone to the trash; and an Inbox item. Each grab must have its window's size and not be one flat
// colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as Scene

TestCase {
    id: tc
    name: "GrabInspector"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    // One of the spec tests' fixtures, as grab_browser's thumbnails.
    readonly property url pngUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    readonly property string pngFile: decodeURIComponent(pngUrl.toString().replace(/^file:\/\/\//, ""))

    Component {
        id: fakeComponent
        FakeCore {
            project: "harbor"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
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
            readonly property alias panel: panel
            width: 360
            height: 800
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

    property var answered: ({})

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    // The crane: approved 1.1.0 with tags, a rating, a label, two rounds of status log, and links.
    function craneResult(over) {
        return Shapes.assetGetResult("harbor", "chr_paper_crane", Object.assign({
            type: "character", status: "stale", tags: ["paper", "crane", "hero"], rating: 4, label: "green",
            status_log: [{from: "draft", to: "approved", by: "user", utc: "2026-11-01T09:05:00Z"},
                         {from: "approved", to: "stale", by: "core", utc: "2026-12-02T00:00:00Z",
                          reason: {code: "input_changed", ref: "proj:sketchbook/bg_harbor@2.0.0"}}],
            uses: [{ref: "prop_lantern@1.0.0", role: "reference",
                    resolved: Shapes.resolvedSealed("harbor", "prop_lantern", "1.0.0")},
                   {ref: "bg_quay@1.0.0", role: "input",
                    resolved: Shapes.resolvedRedirected("harbor", "bg_quay", "sketchbook", "bg_harbor_quay", "1.0.0")},
                   {ref: "proj:sketchbook/bg_harbor@2.0.0", role: "input",
                    resolved: Shapes.resolvedSealed("sketchbook", "bg_harbor", "2.0.0")},
                   {ref: "fx_spray@1.0.0", role: "reference", resolved: null,
                    error: Shapes.errorBody("asset.trashed", "The asset is in the trash.")},
                   {ref: "lib:paper_brush@1.0.0", role: "style", resolved: null}],
            used_by: [{ref: "harbor/scene_pier", kind: "input"}, {ref: "harbor/ui_title_card", kind: "reference"}],
            files: [{path: "v1.0.0/crane_a.png", state: "ok"}, {path: "v1.1.0/crane_b.png", state: "ok"},
                    {path: "v1.1.0/crane_b.psd", state: "cloud_only"}]}, over || {}))
    }

    // Answers what is open: asset.get, the version's recipe, and every thumbnail with the fixture.
    function answerOpen(core) {
        for (const c of core.calls) {
            if (answered[c.id] || core.cancelled.indexOf(c.id) >= 0)
                continue
            if (c.name === "asset.get") {
                answered[c.id] = true
                core.respond(c.id, Shapes.tool(craneResult()))
            } else if (c.name === "asset.get_version") {
                const vd = Shapes.versionDetail("harbor", "chr_paper_crane", c.args.version)
                vd.recipe = {tool: "comfyui", model: "sdxl_base.safetensors", seed: 184467,
                             prompt: "a folded paper crane on a harbour wall at dawn, soft light", steps: 30, cfg: 6.5}
                answered[c.id] = true
                core.respond(c.id, Shapes.tool(vd))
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

    function save(host, core, state) {
        for (let i = 0; i < 10; ++i) {
            answerOpen(core)
            wait(60)
        }
        compare(host.width, 360)
        const img = grabImage(host.contentItem)
        const dpr = host.devicePixelRatio
        compare(img.width, Math.round(host.width * dpr))
        compare(img.height, Math.round(host.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/inspector-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("inspector-" + state + ".png") >= 0)
    }

    // The panel, shown, with a Selection and a recording shell.
    function makeHost() {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = Scene.shellStub()
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        host.panel.shown = true
        return [host, core]
    }

    // The crane selected in the grid, as the browser writes it, and read.
    function showCrane(host, core) {
        const r = Shapes.listRow(Shapes.assetSummary("harbor", "chr_paper_crane"))
        const s = host.panel.selection
        s.refs = [r.ref]
        s.rows = [r]
        s.active = r.ref
        s.source = "project:harbor"
        s.scope = "grid"
        s.selectionChanged()
        tryVerify(() => {
            answerOpen(core)
            return host.panel.detail.loaded
        }, 5000, "the crane is read")
    }

    function test_grab_info() { // spec: APP-145, CORE-156
        const [host, core] = makeHost()
        showCrane(host, core)
        tryVerify(() => {
            answerOpen(core)
            return host.panel.tabPage("info").fields.some(f => f.key === "recipe_seed")
        }, 5000, "the recipe is read")
        save(host, core, "info")
    }

    function test_grab_file_preset() { // spec: APP-145
        const [host, core] = makeHost()
        showCrane(host, core)
        host.panel.tabPage("info").preset = "file"
        save(host, core, "file")
    }

    function test_grab_links() { // spec: APP-148
        const [host, core] = makeHost()
        showCrane(host, core)
        host.panel.showTab("links")
        tryVerify(() => host.panel.tabPage("links") !== null, 2000)
        save(host, core, "links")
    }

    function test_grab_gone() { // spec: APP-145
        const [host, core] = makeHost()
        showCrane(host, core)
        core.emit("asset:" + ws + "harbor/chr_paper_crane", "event", {kind: "trashed", entry_id: "te_0011223344556677"})
        tryVerify(() => host.panel.detail.gone, 2000)
        save(host, core, "gone")
    }

    function test_grab_inbox() { // spec: APP-145, CORE-179; P4c-R29
        const [host, core] = makeHost()
        const entry = Shapes.inboxEntry("in_00112233aabbccdd", "ComfyUI_00012_.png", {
            size: 1258291, detected_utc: "2026-12-15T12:00:00Z",
            metadata: {prompt: "a paper crane on a harbour wall, dawn", negative: "blurry, text",
                       model: "sdxl_base.safetensors", seed: 42, sampler: "euler", untrusted: true}})
        const r = Shapes.inboxListRow(entry)
        const s = host.panel.selection
        s.refs = [r.ref]
        s.rows = [r]
        s.active = r.ref
        s.source = "inbox"
        s.scope = "grid"
        s.selectionChanged()
        tryVerify(() => host.panel.inboxView !== null, 2000)
        save(host, core, "inbox")
    }
}
