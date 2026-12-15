// grab_inspector_multi: the Inspector (APP-145) offscreen with three selected in the grid, saved as
// <grab dir>/inspector-<state>.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the
// reviewer, on FakeCore: the panel alone at a side dock's 360 x 800. The states: three assets that
// share a project, a type and a rating, with "‹mixed›" for their status, label and some tags; and
// the same after a rating edit that failed for one of the three. Each grab must have its window's
// size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as Scene

TestCase {
    id: tc
    name: "GrabInspectorMulti"
    when: windowShown
    width: 200
    height: 100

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

    function cleanup() {
        Thumbs.core = null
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

    function save(host, state) {
        wait(200)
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

    // The panel, shown, with three selected in the grid as the browser writes them.
    function makeHost() {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = Scene.shellStub()
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        host.panel.shown = true
        const row = (id, over) => Shapes.listRow(Shapes.assetSummary("harbor", id, over))
        const rows = [row("chr_crane", {type: "character", status: "approved", rating: 4, label: "green",
                                        tags: ["paper", "hero", "dawn"]}),
                      row("chr_gull", {type: "character", status: "in_review", rating: 4, label: "red",
                                       tags: ["Paper", "dawn"]}),
                      row("chr_heron", {type: "character", status: "approved", rating: 4, label: "green",
                                        tags: ["paper", "dawn", "night"]})]
        const s = host.panel.selection
        s.refs = rows.map(r => r.ref)
        s.rows = rows
        s.active = rows[0].ref
        s.source = "project:harbor"
        s.scope = "grid"
        s.selectionChanged()
        tryVerify(() => host.panel.severalView !== null && host.panel.shared !== null && host.panel.shared.count === 3,
                  2000, "the shared values")
        return [host, core]
    }

    function test_grab_several() { // spec: APP-145
        const [host] = makeHost()
        save(host, "multi")
    }

    function test_grab_several_failed_edit() { // spec: APP-145
        const [host, core] = makeHost()
        host.panel.edit("rating", {rating: 5})
        const marks = core.calls.filter(c => c.name === "asset.mark")
        compare(marks.length, 3)
        core.respond(marks[0].id, Shapes.markResultWithTags(["paper", "hero", "dawn"], 5, "green"))
        core.respond(marks[1].id, Shapes.refusal("store.io", "The manifest is locked by another program."))
        core.respond(marks[2].id, Shapes.markResultWithTags(["paper", "dawn", "night"], 5, "green"))
        tryVerify(() => host.panel.editError !== "", 2000, "the failure line")
        save(host, "multi-failed")
    }
}
