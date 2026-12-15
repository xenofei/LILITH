// grab_inspector_notes: the Inspector's Notes tab (APP-165, APP-156; Appendix J "Notes in Review and
// the Inspector") offscreen with one asset, saved as <grab dir>/inspector-notes.png and
// inspector-notes-delete.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer, on
// FakeCore's answers in the core's shapes: the panel alone at a side dock's width, the filter on
// All with notes of yours and of agents, open and resolved, on the approved version, carried
// forward from an older one, on a take of the open round and on a closed round's take, one long;
// then the same with a row asking "Delete this note?". Each grab must have its window's size and
// not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as Scene

TestCase {
    id: tc
    name: "GrabInspectorNotes"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    // One of the spec tests' fixtures, as grab_inspector's picture.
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

    property var answered: ({})

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    function craneResult() {
        const note = (n, target, extra) => Object.assign({id: "n_" + ("0000000" + n.toString(16)).slice(-8), target: target,
                                                          text: "note", state: "open", by: {kind: "owner"},
                                                          utc: "2026-12-01T10:00:00Z"}, extra)
        return Shapes.assetGetResult("harbor", "chr_paper_crane", {
            notes: [note(1, {version: "1.1.0"}, {text: "Darken the sky over the harbour, mostly on the left side.",
                                                  region: {kind: "point", x: 0.12, y: 0.08}}),
                    note(2, {version: "1.1.0"}, {text: "The rope is cut here.\nMend it before the next round.",
                                                  by: {kind: "claude_code"},
                                                  region: {kind: "rect", x: 0.4, y: 0.3, w: 0.2, h: 0.15}}),
                    note(3, {version: "1.0.0"}, {text: "Keep the lighthouse", region: {kind: "point", x: 0.9, y: 0.9}}),
                    note(4, {version: "1.0.0"}, {text: "Too bright", state: "resolved"}),
                    note(5, {run_id: "r_20261201_0900", file: "y.png"}, {text: "Too much grain", by: {kind: "tether"}}),
                    note(13, {run_id: "r_20261001_0900", file: "old.png"},
                         {text: "A long note that runs on. ".repeat(20)})]
        })
    }

    function answerOpen(core) {
        for (const c of core.calls) {
            if (answered[c.id] || core.cancelled.indexOf(c.id) >= 0)
                continue
            if (c.name === "asset.get") {
                answered[c.id] = true
                core.respond(c.id, Shapes.tool(craneResult()))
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

    function test_grab_inspector_notes() { // spec: APP-165, APP-156
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = Scene.shellStub()
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        host.panel.shown = true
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
            return host.panel.detail.loaded && host.panel.canWrite
        }, 5000, "the crane is read")
        host.panel.showTab("notes")
        tryVerify(() => host.panel.tabPage("notes") !== null, 2000)
        const tab = host.panel.tabPage("notes")
        tab.setFilter("all")
        tryVerify(() => tab.list.count === 6, 2000)
        tab.setCurrent(1)
        save(host, core, "notes")
        tab.askDelete()
        tryVerify(() => tab.confirmingId === "n_00000002", 2000)
        save(host, core, "notes-delete")
    }
}
