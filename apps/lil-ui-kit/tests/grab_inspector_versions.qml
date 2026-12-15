// grab_inspector_versions: the Inspector's Versions tab and its actions area (APP-113, CORE-177,
// CORE-154, APP-039, OD-10) offscreen with one asset, saved as <grab dir>/inspector-<state>.png
// (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer, on FakeCore's answers in the
// core's shapes: the panel alone at a side dock's width. The states: the Versions tab with a
// version restored from another, a legacy and a cloud-only version and two hand edits (one that
// can be marked as an AI edit), over the actions area with a repair block and the trust block;
// and the same with the restore dialog open; and the confirmation card of the asset's trash with its
// facts (the dependents, the sealed versions, the locked files). Each grab must have its window's
// size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as Scene

TestCase {
    id: tc
    name: "GrabInspectorVersions"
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

    // The trash confirmation's card alone, at the same width.
    Component {
        id: cardHostComponent
        Window {
            id: cardHost
            required property var core
            required property var view
            width: 360
            height: 520
            visible: true
            color: Theme.bg

            ConfirmationCard {
                x: Theme.spacing
                y: Theme.spacing
                width: cardHost.width - 2 * Theme.spacing
                core: cardHost.core
                confirmationId: cardHost.view.id
                view: cardHost.view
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

    // The crane: four versions (1.1.0 restored from 1.0.0, 0.2.0 legacy, 0.1.0 cloud-only), two
    // hand edits, a copy of another folder, two untrusted files.
    function craneResult() {
        const base = Shapes.assetGetResult("harbor", "chr_paper_crane")
        return Shapes.assetGetResult("harbor", "chr_paper_crane", {
            type: "character", tags: ["paper", "crane"], rating: 4,
            versions: [Shapes.cloudOnlyVersion("harbor", "chr_paper_crane", "0.1.0"),
                       Shapes.legacyVersion("harbor", "chr_paper_crane", "0.2.0")].concat(base.versions),
            human_edits: [Shapes.humanEdit("source/crane_fold.psd", {date: "2026-11-18"}),
                          Shapes.humanEdit("source/crane_wing.psd", {date: "2026-11-20", actor: {kind: "owner"}})],
            trust: {"source/ref_harbor.png": Shapes.trustRecord("untrusted"),
                    "source/ref_paper.png": Shapes.trustRecord("untrusted")},
            repair: Shapes.repairCopy("harbor/chr_paper_crane_old"), needs_repair: true})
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

    // The panel, shown, with the crane read and its Versions tab shown.
    function makeHost() {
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
            return host.panel.detail.loaded
        }, 5000, "the crane is read")
        host.panel.showTab("versions")
        tryVerify(() => host.panel.tabPage("versions") !== null, 2000)
        return [host, core]
    }

    function test_grab_versions() { // spec: APP-113, CORE-154, APP-039
        const [host, core] = makeHost()
        const tab = host.panel.tabPage("versions")
        tryVerify(() => tab.list.count === 4, 2000)
        tab.setCurrent(1)
        save(host, core, "versions")
    }

    function test_grab_trash_confirmation() { // spec: CORE-157, APP-115; Appendix H "Trash an asset"
        const core = createTemporaryObject(fakeComponent, tc)
        const dependents = []
        for (let i = 0; i < 12; ++i)
            dependents.push("harbor/scene_quay_" + (i + 1))
        const view = Shapes.confirmation("cf_00112233aabbccdd", "asset.trash", "2026-12-05T10:00:00Z", {
            caller_kind: "ui:image", arguments: {project: "harbor", asset_id: "chr_paper_crane"},
            expires_at: new Date(Date.now() + 9 * 60 * 1000).toISOString(),
            facts: Shapes.trashFacts(dependents, 14, ["0.1.0", "0.2.0", "1.0.0", "1.1.0"],
                                     ["projects/harbor/assets/chr_paper_crane/v1.1.0/crane_b.png"], 1)})
        const host = createTemporaryObject(cardHostComponent, tc, {core: core, view: view})
        tryVerify(() => host.visible && host.width === 360, 5000)
        save(host, core, "trash-confirmation")
    }

    function test_grab_restore_dialog() { // spec: CORE-177
        const [host, core] = makeHost()
        const tab = host.panel.tabPage("versions")
        tryVerify(() => tab.list.count === 4, 2000)
        tab.setCurrent(1)
        tab.openRestore()
        tryVerify(() => tab.restoreDialog.opened, 2000)
        save(host, core, "versions-restore")
    }
}
