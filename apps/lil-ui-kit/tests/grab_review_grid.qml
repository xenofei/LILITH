// grab_review_grid: Review's Grid view (APP-112, APP-161, APP-163, CORE-052; Appendix J "Review")
// offscreen, saved as <grab dir>/review-grid.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs)
// for the reviewer, on FakeCore's scripted answers: the panel alone at the shell's 1280 x 800 on an
// asset whose approved version was picked automatically (the banner, its sealing round's three takes
// with their gate results and Override), two open rounds with flags, ratings and QA chips (one
// take with more checks than its two lines hold, so "+N"), the keyboard's ring on a take, and the
// sign-off bar with two picks in one round and the other round kept open. Every thumbnail is one
// fixture PNG. The grab must have its window's size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabReviewGrid"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string assetRef: ws + "harbor/chr_crane"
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

    property var answered: ({})

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    // Round 1 signed off as 1.0.0; round 2 sealed 1.1.0 automatically (take 2 of three); rounds 3
    // and 4 open.
    function detail() {
        const r1 = "r_20261101_0900", r2 = "r_20261115_0900", r3 = "r_20261201_0900", r4 = "r_20261205_0900"
        const f = (run, name, extra) => Shapes.runFile(run, name, extra)
        const runs = [
            Shapes.candidateRun(r1, "selected", "2026-11-01T09:00:00Z", [f(r1, "crane_a.png")],
                                {selected: ["crane_a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}}),
            Shapes.candidateRun(r2, "selected", "2026-11-15T09:00:00Z",
                                [1, 2, 3].map(t => f(r2, "fold_" + t + ".png", {take: t, primary: true})), {
                selected: ["fold_2.png"],
                signed_off: {by: "auto", date: "2026-11-15", version: "1.1.0", takes: [2],
                             auto_pick: Shapes.autoPick("fold_2.png", "vision_score", [
                                 {file: "fold_1.png", gates: {size: "pass", seams: "fail"}},
                                 {file: "fold_2.png", gates: {size: "pass", seams: "pass"}, vision_score: 0.86,
                                  vision_reason: "clean silhouette"},
                                 {file: "fold_3.png", gates: {size: "pass", seams: "pass"}, vision_score: 0.71}])}}),
            Shapes.candidateRun(r3, "open", "2026-12-01T09:00:00Z", [
                f(r3, "wing_1.png", {take: 1, primary: true, flag: "pick", rating: 4}),
                f(r3, "wing_2.png", {take: 2, primary: true, rating: 2}),
                f(r3, "wing_3.png", {take: 3, primary: true, flag: "reject"}),
                f(r3, "wing_4.png", {take: 4, primary: true, flag: "pick", rating: 5}),
                f(r3, "wing_5.png", {take: 5, primary: true, rating: 3})
            ], {qa: {"wing_1.png": {size: "pass", seams: "pass", palette: "pass", sharpness: "fail",
                                    silhouette: "pass", vision_score: 0.82}, "wing_3.png": {size: "fail"},
                     "wing_4.png": {size: "pass", vision_score: 0.9}}}),
            Shapes.candidateRun(r4, "open", "2026-12-05T09:00:00Z", [
                f(r4, "tail_1.png", {take: 1, primary: true, rating: 1}),
                f(r4, "tail_2.png", {take: 2, primary: true}),
                f(r4, "tail_3.png", {take: 3, primary: true, flag: "reject"})
            ], {qa: {"tail_2.png": {size: "pass"}}})
        ]
        return Shapes.tool(Object.assign(Shapes.assetGetResult("harbor", "chr_crane"),
                                         {candidate_runs: runs, version: "1.1.0", approved_version: "1.1.0"}))
    }

    // Answers what is open: `asset.get` with the detail, and every thumbnail ready with the fixture.
    function answerOpen(core) {
        for (const c of core.calls) {
            if (answered[c.id])
                continue
            if (c.name === "asset.get") {
                answered[c.id] = true
                core.respond(c.id, detail())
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

    function test_grab_review_grid() { // spec: APP-112, APP-163, CORE-052
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        const panel = host.panel
        panel.showView({ref: assetRef, view: "grid"}, true)
        tryVerify(() => {
            answerOpen(core)
            return panel.detail.loaded && panel.grid.rounds.length === 2
        }, 5000, "the asset is in")
        verify(panel.banner.visible && panel.bar.visible)
        // The keyboard's ring on round 3's take 4, and round 4 kept open.
        tryVerify(() => panel.grid.activeFocus, 2000)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        panel.bar.setKept("r_20261205_0900", true)
        for (let i = 0; i < 10; ++i) {
            answerOpen(core)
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
        img.save(dir + "/review-grid.png")
        verify(TestFiles.list(dir).indexOf("review-grid.png") >= 0)
    }
}
