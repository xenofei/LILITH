// grab_review_compare_stacked: Review's Compare view of two sealed versions (APP-141, APP-113;
// Appendix J "Review") offscreen, stacked, saved as <grab dir>/review-compare-stacked.png
// (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer, on FakeCore's scripted
// answers: the panel alone at the shell's 1280 x 800 on the core's own asset (versions 1.0.0 and
// 1.1.0, and an open round), Compare asked by the Inspector for 1.1.0 (A, above) and 1.0.0 (B,
// below), linked, at fit; the row with "Read-only" and Next version, the two "Version" lines; no
// sign-off bar and no automatic-pick banner. Each version's picture is a PNG drawn here in a colour
// of its own. The grab must have its window's size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabReviewCompareStacked"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string assetRef: ws + "harbor/chr_crane"

    property var answered: ({})
    // The drawn renders, one per take (index 0 for anything else).
    property var renders: []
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

    // The picture drawn for the renders: sky, sea, a sun and a crane's wing in a colour of its own.
    Window {
        id: maker
        visible: true
        width: 120
        height: 80
        Rectangle {
            id: canvas
            property color wing: "#f7768e"
            width: 120
            height: 80
            gradient: Gradient {
                GradientStop { position: 0; color: "#7aa2f7" }
                GradientStop { position: 0.6; color: "#c0caf5" }
                GradientStop { position: 0.61; color: "#2ac3de" }
                GradientStop { position: 1; color: "#1a1b26" }
            }
            Rectangle { x: 80; y: 12; width: 18; height: 18; radius: 9; color: "#e0af68" }
            Rectangle { x: 30; y: 30; width: 40; height: 14; rotation: -20; color: canvas.wing }
        }
    }

    function makePng(name, w, h, wing) {
        canvas.wing = wing
        const file = TestFiles.newDir("grab-compare-stacked") + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        return file
    }

    function initTestCase() {
        const wings = ["#f7768e", "#9ece6a", "#bb9af7", "#ff9e64", "#e0af68"]
        renders = wings.map((c, i) => makePng("render" + i, 1024, 683, c))
        smallPng = makePng("small", 192, 128, wings[0])
    }

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    // The render of a path: version 1.0.0 shows a.png, 1.1.0 b.png.
    function renderOf(path) {
        return renders[/\/a\.png$/.test(path) ? 1 : /\/b\.png$/.test(path) ? 2 : 0]
    }

    function detail() {
        return Shapes.tool(Shapes.assetGetResult("harbor", "chr_crane"))
    }

    // Answers what is open: `asset.get` with the detail, and each thumbnail request on its own with
    // its paths' renders (the large sizes) or the small PNG (the tiers).
    function answerOpen(core) {
        for (const c of core.calls) {
            if (answered[c.id] || !(c.id in core._open))
                continue
            if (c.name === "asset.get") {
                answered[c.id] = true
                core.respond(c.id, detail())
            } else if (c.name === "app/thumbs.request") {
                const px = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
                // As the core answers: `image@2`, and above 512 px the original's size (the render's).
                const thumbs = (c.args.items || []).map(i => Object.assign(
                    {path: i.path, sha256: "a".repeat(64), media_kind: "image", renderer: "image@2", state: "ready",
                     px: px, file: c.args.large_px ? renderOf(i.path) : smallPng},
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

    function test_grab_review_compare_stacked() { // spec: APP-141, APP-113
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        const panel = host.panel
        panel.compareStacked = true
        panel.compareVersions({ref: assetRef, versions: ["1.1.0", "1.0.0"]}, true)
        tryVerify(() => {
            answerOpen(core)
            return !!panel.compare && panel.compare.zoomA.pictureState === "ready" && panel.compare.zoomB.pictureState === "ready"
        }, 5000, "both pictures show")
        for (let i = 0; i < 10; ++i) {
            answerOpen(core)
            wait(60)
        }
        verify(panel.versionsMode)
        compare(panel.compare.lineA, "Version 1.1.0")
        compare(panel.compare.lineB, "Version 1.0.0")
        verify(!panel.bar.visible && !panel.banner.visible)
        verify(panel.compare.zoomA.atFit && panel.compare.zoomA.activeFocus)
        compare(host.width, 1280)
        const img = grabImage(host.contentItem)
        const dpr = host.devicePixelRatio
        compare(img.width, Math.round(host.width * dpr))
        compare(img.height, Math.round(host.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/review-compare-stacked.png")
        verify(TestFiles.list(dir).indexOf("review-compare-stacked.png") >= 0)
    }
}
