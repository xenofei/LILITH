// grab_review_loupe: Review's Loupe view (APP-112, APP-143, APP-163; Appendix J "Review") offscreen,
// saved as <grab dir>/review-loupe.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the
// reviewer, on FakeCore's scripted answers: the panel alone at the shell's 1280 x 800 on an asset with
// one open round of four takes (one picked and rated, one rejected), Loupe on take 2 at fit, its line,
// the Fit and 100% buttons, and the filmstrip. The pictures are PNGs drawn here (a 1024 render of a
// landscape picture, a small one for the filmstrip). The grab must have its window's size and not be
// one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabReviewLoupe"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string assetRef: ws + "harbor/chr_crane"
    readonly property string run: "r_20261201_0900"

    property var answered: ({})
    property string bigPng
    property string smallPng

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

    // The picture drawn for the renders: sky, sea, a sun and a crane's wing.
    Window {
        id: maker
        visible: true
        width: 120
        height: 80
        Rectangle {
            id: canvas
            width: 120
            height: 80
            gradient: Gradient {
                GradientStop { position: 0; color: "#7aa2f7" }
                GradientStop { position: 0.6; color: "#c0caf5" }
                GradientStop { position: 0.61; color: "#2ac3de" }
                GradientStop { position: 1; color: "#1a1b26" }
            }
            Rectangle { x: 80; y: 12; width: 18; height: 18; radius: 9; color: "#e0af68" }
            Rectangle { x: 30; y: 30; width: 40; height: 14; rotation: -20; color: "#f7768e" }
        }
    }

    function makePng(name, w, h) {
        const file = TestFiles.newDir("grab-loupe") + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        return file
    }

    function initTestCase() {
        bigPng = makePng("render", 1024, 683)
        smallPng = makePng("small", 192, 128)
    }

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    function detail() {
        const f = (name, extra) => Shapes.runFile(run, name, extra)
        const runs = [
            Shapes.candidateRun("r_20261101_0900", "selected", "2026-11-01T09:00:00Z",
                                [Shapes.runFile("r_20261101_0900", "crane_a.png")],
                                {selected: ["crane_a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}}),
            Shapes.candidateRun(run, "open", "2026-12-01T09:00:00Z", [
                f("wing_1.png", {take: 1, primary: true, rating: 2}),
                f("wing_2.png", {take: 2, primary: true, flag: "pick", rating: 4}),
                f("wing_3.png", {take: 3, primary: true, flag: "reject"}),
                f("wing_4.png", {take: 4, primary: true, rating: 3})
            ], {qa: {"wing_2.png": {size: "pass", vision_score: 0.86}}})
        ]
        return Shapes.tool(Object.assign(Shapes.assetGetResult("harbor", "chr_crane"),
                                         {candidate_runs: runs, version: "1.0.0", approved_version: "1.0.0"}))
    }

    // Answers what is open: `asset.get` with the detail, and every thumbnail ready with a drawn PNG.
    function answerOpen(core) {
        for (const c of core.calls) {
            if (answered[c.id] || !(c.id in core._open))
                continue
            if (c.name === "asset.get") {
                answered[c.id] = true
                core.respond(c.id, detail())
            } else if (c.name === "app/thumbs.request") {
                // Each request answered on its own (answerThumbs would answer every open request
                // naming the same paths with one file): the large size with the render, the tiers
                // with the small one.
                const px = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
                // As the core answers: `image@2`, and above 512 px the original's size (the render's).
                const thumbs = (c.args.items || []).map(i => Object.assign(
                    {path: i.path, sha256: "a".repeat(64), media_kind: "image", renderer: "image@2", state: "ready",
                     px: px, file: c.args.large_px ? bigPng : smallPng},
                    px > 512 ? {original: {w: 1024, h: 683}} : {}))
                answered[c.id] = true
                core.respond(c.id, {status: "ok", thumbs: thumbs})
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

    function test_grab_review_loupe() { // spec: APP-112, APP-143, APP-163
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
            return panel.detail.loaded && panel.grid.rounds.length === 1
        }, 5000, "the asset is in")
        tryVerify(() => panel.grid.activeFocus, 2000)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_E)
        tryVerify(() => {
            answerOpen(core)
            return !!panel.loupe && panel.loupe.zoomView.pictureState === "ready"
        }, 5000, "the Loupe's picture shows")
        for (let i = 0; i < 10; ++i) {
            answerOpen(core)
            wait(60)
        }
        verify(panel.loupe.zoomView.atFit)
        compare(host.width, 1280)
        const img = grabImage(host.contentItem)
        const dpr = host.devicePixelRatio
        compare(img.width, Math.round(host.width * dpr))
        compare(img.height, Math.round(host.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/review-loupe.png")
        verify(TestFiles.list(dir).indexOf("review-loupe.png") >= 0)
    }
}
