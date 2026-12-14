// ZoomView (APP-038, APP-141, APP-143, APP-156; P4c-R14, P4c-R27; Appendix J "Thumbnails in the
// panels"): one zoomable picture from the thumbnail service, through the real Thumbs singleton on a
// FakeCore. The PNGs the fake core names are made here, at the sizes a render of each box would have
// (a picture of 3000 x 2000: 1024 x 683 at 1024, 2048 x 1365 at 2048, itself at 4096), so the
// pictures really load and the view reads their size. Covered: fit and full (and the 512 tier
// scaled up to fit under Speed), zoom about a point, the pan limits, the double click (its distance,
// a drag between), the sizes asked (1024, 2048 and 4096 under Quality, the 512 tier under Speed;
// the first ask by the last shape shown; never smaller than one shown), the 150 ms rest, a render
// smaller than its box, the smaller render kept while a larger one loads and while a changed file's
// new render loads, an icon after a change and for a larger size (and the fresh render after a
// step-up's icon), the icon state, the keys (and the keys it passes on), two views bound and
// unlinked (one level; a follower hidden and shown), the overlay in picture coordinates and its
// children's presses (a pin's own drag; only visible, enabled children), a hidden view and one with
// no size, no switch where fit is full, the actions (none while not interactive), the
// description of a view that is no tab stop, a quick run of paths (the first and the last asked),
// a known original zoomed past full, a follower whose leader isn't ready or is shown again, the
// size asked first after a show (capped by an original it knew), the need at another screen scale,
// the accessibility walk.
// test_speed_fills_the_view_at_fit is also run at screen scales 1.25 and 2 (by hand, with the
// offscreen platform's configfile).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    name: "ZoomView"
    when: windowShown
    width: 200
    height: 100

    readonly property string sha: "c".repeat(64)
    readonly property url craneUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    readonly property string path: "projects/p/assets/img_dock/candidates/r_1/t1.png"
    readonly property string path2: "projects/p/assets/img_dock/candidates/r_1/t2.png"
    readonly property string path3: "projects/p/assets/img_dock/candidates/r_1/t3.png"
    readonly property string path4: "projects/p/assets/img_dock/candidates/r_1/t4.png"
    readonly property real dpr: Screen.devicePixelRatio > 0 ? Screen.devicePixelRatio : 1

    // The made PNGs: name -> absolute path.
    property var png: ({})

    A11yWalk { id: walk }

    Window {
        id: win
        visible: true
        width: 1000
        height: 700

        // What a key the view passes on reaches.
        Item {
            id: holder
            width: 800
            height: 600
            property var keys: []
            Keys.onPressed: event => {
                holder.keys = holder.keys.concat([event.key])
                event.accepted = true
            }
        }

        // The PNG maker's canvas.
        Rectangle {
            id: canvas
            width: 64
            height: 64
            gradient: Gradient {
                GradientStop { position: 0; color: "#7aa2f7" }
                GradientStop { position: 1; color: "#f7768e" }
            }
        }
    }

    Component {
        id: fakeComponent
        FakeCore {}
    }

    Component {
        id: viewComponent
        ZoomView {
            width: 800
            height: 600
            name: "t1.png"
            mediaKind: "image"
        }
    }

    Component {
        id: overlayComponent
        ZoomView {
            id: zv
            width: 800
            height: 600
            name: "t1.png"
            property alias pin: pin
            property alias pinArea: pinArea
            property alias pinHover: pinHover
            property int clicks: 0
            Rectangle {
                id: pin
                x: 0.25 * parent.width - width / 2
                y: 0.75 * parent.height - height / 2
                width: 20
                height: 20
                color: "red"
                HoverHandler { id: pinHover }
                MouseArea {
                    id: pinArea
                    anchors.fill: parent
                    onClicked: zv.clicks++
                }
            }
        }
    }

    // A pin that takes its clicks with a TapHandler (the kit's usual handler).
    Component {
        id: tapPinComponent
        ZoomView {
            id: tv
            width: 800
            height: 600
            name: "t1.png"
            property alias pin: tapPin
            property int clicks: 0
            Rectangle {
                id: tapPin
                x: 0.25 * parent.width - width / 2
                y: 0.75 * parent.height - height / 2
                width: 20
                height: 20
                color: "red"
                TapHandler {
                    onTapped: tv.clicks++
                }
            }
        }
    }

    // A pin dragged by its own DragHandler (Task 24's pins may be). It declares a property, as a
    // pin's handler well may: that makes it a type of its own, which the view's DragHandler may take
    // a drag over from (from one of its very own type it may not), so only the view keeping off the
    // press leaves the drag to the pin.
    Component {
        id: dragPinComponent
        ZoomView {
            width: 800
            height: 600
            name: "t1.png"
            property alias pin: dragPin
            Rectangle {
                id: dragPin
                x: 0.25 * parent.width - width / 2
                y: 0.75 * parent.height - height / 2
                width: 30
                height: 30
                color: "red"
                DragHandler {
                    property int drags: 0
                    onActiveChanged: if (active) drags++
                }
            }
        }
    }

    // An overlay child with no handler (a note region drawn).
    Component {
        id: barePinComponent
        ZoomView {
            width: 800
            height: 600
            name: "t1.png"
            property alias pin: barePin
            Rectangle {
                id: barePin
                x: 0.25 * parent.width - width / 2
                y: 0.75 * parent.height - height / 2
                width: 30
                height: 30
                color: "red"
            }
        }
    }

    // A 1600 x 1000 view (a named original asked by the last picture's shape).
    Component {
        id: bigComponent
        ZoomView {
            width: 1600
            height: 1000
            name: "big.png"
        }
    }

    // A wide view (1600 x 500), where a picture's shape decides the size it needs.
    Component {
        id: wideComponent
        ZoomView {
            width: 1600
            height: 500
            name: "wide.png"
        }
    }

    // Makes a w x h PNG named `name` in the test folder.
    function makePng(name, w, h) {
        const dir = TestFiles.newDir("zoomview")
        const file = dir + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        png[name] = file
        return file
    }

    function initTestCase() {
        makePng("r1024", 1024, 683)
        makePng("r2048", 2048, 1365)
        makePng("p3000", 3000, 2000)
        makePng("p600", 600, 400)
        makePng("p300", 300, 200)
        makePng("q1024", 1024, 768)
        makePng("q2048", 2048, 1536)
        makePng("t512", 512, 341)
        makePng("n1024", 1024, 683)
        makePng("r4096", 4096, 2731)
        makePng("w1024", 1024, 256)
        makePng("w2048", 2048, 512)
        makePng("o1024", 1024, 512)
        makePng("tall2048", 1024, 2048)
    }

    // The smallest of the fixed large sizes that covers `px` device pixels.
    function cover(px) {
        return px <= 1024 ? 1024 : px <= 2048 ? 2048 : 4096
    }

    // The box of the 512 tier at this screen's scale, and a 3:2 render of that box (a 512-tier
    // render of a 3000 x 2000 picture).
    function speedBox() {
        return Math.min(2048, Math.round(512 * Math.max(100, Math.min(400, Math.round(dpr * 100))) / 100))
    }

    function speedPng() {
        const box = speedBox()
        const name = "s" + box
        if (!png[name])
            makePng(name, box, Math.round(box * 2 / 3))
        return png[name]
    }

    // The keys go to the active window: this one.
    function init() {
        win.requestActivate()
        tryVerify(() => win.active, 5000, "the view's window is active")
    }

    function cleanup() {
        Thumbs.fallbackMs = 15000
        Thumbs.core = null
    }

    function fakeCore() {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        return core
    }

    function requests(core) {
        return core.calls.filter(c => c.kind === "appCall" && c.name === "app/thumbs.request")
    }

    function openRequests(core) {
        return requests(core).filter(c => c.id in core._open)
    }

    // Answers the open requests for `p` at box `px` (large_px, or tier × scale) ready with `file`, or
    // with `state` ("icon", "pending"); a ready answer names `original` ({w, h}) when given. Returns
    // how many.
    function answer(core, p, px, file, state, original) {
        let n = 0
        for (const c of openRequests(core)) {
            const box = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
            if (box !== px || !(c.args.items || []).some(i => i.path === p))
                continue
            const st = state || "ready"
            const view = {path: p, sha256: sha, media_kind: "image", renderer: st === "icon" ? "icon@1" : "image@2",
                          state: st, px: box}
            if (st === "ready")
                view.file = file
            if (st === "ready" && original)
                view.original = original
            core.respond(c.id, {status: "ok", thumbs: [view]})
            ++n
        }
        return n
    }

    // A view of `path` on `core`, shown with the 1024 render of a 3000 x 2000 picture (or `file`
    // at 1024).
    function readyView(core, props, file) {
        const view = createTemporaryObject(viewComponent, win.contentItem, Object.assign({path: path}, props || {}))
        tryVerify(() => openRequests(core).length > 0, 2000, "asked")
        compare(answer(core, view.path, 1024, file || png.r1024), 1)
        tryCompare(view, "pictureState", "ready", 5000)
        return view
    }

    function near(a, b, eps, what) {
        verify(Math.abs(a - b) <= (eps || 1e-6), (what || "") + ": " + a + " vs " + b)
    }

    // ---- Qt's Image (decision 5) -----------------------------------------------------------------

    Component {
        id: imageComponent
        Image { asynchronous: true }
    }

    function test_image_reports_its_own_size() { // spec: APP-038, P4c-R14
        // With no sourceSize set, a loaded PNG reports its own pixel size: the fixture is 4 x 4
        // (its IHDR), a made one 600 x 400.
        const a = createTemporaryObject(imageComponent, win.contentItem, {source: craneUrl})
        tryCompare(a, "status", Image.Ready)
        compare([a.implicitWidth, a.implicitHeight], [4, 4])
        compare([a.sourceSize.width, a.sourceSize.height], [4, 4])
        const b = createTemporaryObject(imageComponent, win.contentItem, {source: "file:///" + png.p600})
        tryCompare(b, "status", Image.Ready)
        compare([b.implicitWidth, b.implicitHeight], [600, 400])
        compare([b.sourceSize.width, b.sourceSize.height], [600, 400])
    }

    // ---- fit, full and the view ------------------------------------------------------------------

    function test_fit_and_full() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        // Until the 4096 render is known, full is 4096 on the long side: 4096 x 2731.
        verify(view.atFit)
        compare([view.centreX, view.centreY, view.zoom], [0.5, 0.5, 1])
        const r = view.pictureRect
        near(r.width, 800, 1e-6, "fits the width")
        near(r.height, 800 * 683 / 1024, 1e-6, "keeps the aspect")
        near(r.y, (600 - r.height) / 2, 1e-6, "centred")
        near(view.zoomAtFull, 4096 / (800 * dpr), 1e-6, "zoomAtFull")
        compare(view.percent, Math.round(800 * dpr / 4096 * 100))
        compare(view.Accessible.name, "t1.png, fit")
        view.showFull()
        verify(view.atFull)
        compare(view.percent, 100)
        compare(view.Accessible.name, "t1.png, 100%")
        view.showFit()
        verify(view.atFit)
    }

    function test_a_small_picture_sits_at_its_own_size() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core, {}, png.p300)
        // The 1024 answer is 300 x 200: the original. Fit never scales it up.
        compare(view.zoomAtFull, 1)
        near(view.pictureRect.width, 300 / dpr)
        near(view.pictureRect.height, 200 / dpr)
        near(view.pictureRect.x, (800 - 300 / dpr) / 2)
        verify(view.atFit && view.atFull)
        compare(view.percent, 100)
    }

    function test_speed_fills_the_view_at_fit() { // spec: APP-038, APP-143, P4c-R14
        // Run at screen scales 1, 1.25 and 2 (the offscreen platform's configfile); the 512 tier's
        // box is 512 × the scale.
        const core = fakeCore()
        const box = speedBox()
        const file = speedPng()
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: path, quality: false})
        tryVerify(() => openRequests(core).length === 1, 2000, "the 512 tier asked")
        compare(answer(core, path, box, file), 1, "answered at its box")
        tryCompare(view, "pictureState", "ready", 5000)
        // The render's long side is the box asked: not the original, so it is scaled up to fit.
        verify(view.atFit)
        near(view.pictureRect.width, 800, 1e-6, "fills the width at screen scale " + dpr)
        near(view.pictureRect.height, 800 * Math.round(box * 2 / 3) / box, 1e-6, "keeps the aspect")
        near(view.pictureRect.y, (600 - view.pictureRect.height) / 2, 1e-6, "centred")
        // Full is one pixel of that render, never below fit: here fit itself.
        near(view.zoomAtFull, Math.max(1, box / (800 * dpr)), 1e-6, "zoomAtFull")
        verify(view.atFull)
        compare(view.percent, Math.round(800 / box * dpr * 100))
        // The range is 1 to max(8, 8 × zoomAtFull).
        view.zoom = 1000
        near(view.zoom, Math.max(8, 8 * view.zoomAtFull), 1e-6, "the range's end")
        // A small original (its 512-tier render smaller than the box) sits at its own size.
        const small = createTemporaryObject(viewComponent, win.contentItem, {path: path2, quality: false})
        tryVerify(() => openRequests(core).length === 1, 2000, "the small one asked")
        compare(answer(core, path2, box, png.p300), 1, "answered at its box")
        tryCompare(small, "pictureState", "ready", 5000)
        near(small.pictureRect.width, 300 / dpr, 1e-6, "at its own size")
        compare(small.zoomAtFull, 1)
        verify(small.atFit && small.atFull)
        compare(small.percent, 100)
    }

    function test_zoom_about_a_point_keeps_it_still() { // spec: APP-038
        const core = fakeCore()
        const view = readyView(core)
        for (const [x, y] of [[200, 300], [700, 150], [400, 300]]) {
            const before = view.toPicture(x, y)
            view.zoomAbout(x, y, 1.6)
            const p = view.fromPicture(before.x, before.y)
            near(p.x, x, 1e-6, "x at " + x)
            near(p.y, y, 1e-6, "y at " + y)
        }
        // The wheel too, one notch × 1.25 about the pointer.
        const z = view.zoom
        const before = view.toPicture(300, 250)
        mouseWheel(view, 300, 250, 0, 120)
        near(view.zoom, z * 1.25, 1e-6, "one notch")
        const p = view.fromPicture(before.x, before.y)
        near(p.x, 300, 1e-6)
        near(p.y, 250, 1e-6)
        mouseWheel(view, 300, 250, 0, -120)
        near(view.zoom, z, 1e-6, "and back")
        // Where the pan limits forbid it, the edge wins: zoomed about the top left corner of the
        // view at fit, the picture's left edge stays at the view's.
        view.showFit()
        view.zoomAbout(0, 0, 2)
        near(view.pictureRect.x, 0, 1e-6, "left edge at the view's")
    }

    function test_pan_limits() { // spec: APP-038
        const core = fakeCore()
        const view = readyView(core)
        // At fit the centre is the middle, whatever is written.
        view.centreX = 0.1
        view.centreY = 0.9
        compare([view.centreX, view.centreY], [0.5, 0.5])
        view.zoom = 3
        // Larger than the view on both axes: the edges never come inside.
        view.panBy(10000, 10000)
        near(view.pictureRect.x, 0)
        near(view.pictureRect.y, 0)
        view.panBy(-100000, -100000)
        near(view.pictureRect.x + view.pictureRect.width, 800)
        near(view.pictureRect.y + view.pictureRect.height, 600)
        view.centreX = -5
        near(view.pictureRect.x, 0, 1e-6, "a write is clamped")
        // Wider than the view, not as tall: centred on the short axis.
        view.zoom = 1.1
        verify(view.pictureRect.height < 600)
        compare(view.centreY, 0.5)
        near(view.pictureRect.y, (600 - view.pictureRect.height) / 2)
        // The zoom's range is 1 to 8 × zoomAtFull.
        view.zoom = 0.2
        compare(view.zoom, 1)
        view.zoom = 1000
        near(view.zoom, 8 * view.zoomAtFull)
        compare(view.percent, 800)
    }

    function test_double_click_switches_fit_and_full() { // spec: APP-038
        const core = fakeCore()
        const view = readyView(core)
        const before = view.toPicture(500, 320)
        mouseDoubleClickSequence(view, 500, 320)
        tryVerify(() => view.atFull, 2000, "full about the pointer")
        const p = view.fromPicture(before.x, before.y)
        near(p.x, 500, 1e-6)
        near(p.y, 320, 1e-6)
        mouseDoubleClickSequence(view, 500, 320)
        tryVerify(() => view.atFit, 2000, "and fit again")
    }

    function test_double_click_distance_and_a_drag_between_clicks() { // spec: APP-038
        const core = fakeCore()
        const view = readyView(core)
        view.zoomAbout(400, 300, 1.5)
        const z = view.zoom
        // Two clicks farther apart than the platform's double-click distance: no switch.
        const d = Qt.styleHints.mouseDoubleClickDistance
        mouseClick(view, 400, 300)
        mouseClick(view, 400 + d + 2, 300)
        compare(view.zoom, z, "farther apart than " + d + " px: no double click")
        wait(Qt.styleHints.mouseDoubleClickInterval + 50)
        // A click, a drag, a click: the drag cancels the first click.
        mouseClick(view, 400, 300)
        mousePress(view, 300, 200)
        mouseMove(view, 330, 220)
        mouseMove(view, 360, 240)
        mouseRelease(view, 360, 240)
        verify(view.centreX !== 0.5, "the drag panned")
        mouseClick(view, 400, 300)
        compare(view.zoom, z, "a drag between two clicks: no double click")
    }

    // ---- the sizes asked -------------------------------------------------------------------------

    function test_sizes_asked_are_1024_2048_4096_only() { // spec: APP-038, P4c-R14, P4c-R27
        const core = fakeCore()
        const view = readyView(core)
        compare(view.largePx, 1024, "the 800 px view: 1024")
        compare(requests(core)[0].args.large_px, 1024)
        // Zoom in step by step to the end (8 × full of a picture larger than 4096, so no answer is
        // the original) and out again, answering every size as it is asked.
        const files = {1024: png.r1024, 2048: png.r2048, 4096: png.r4096}
        const seen = []
        const step = (factor) => {
            view.zoomAbout(400, 300, factor)
            wait(200)
            for (const c of openRequests(core))
                answer(core, path, c.args.large_px, files[c.args.large_px])
            seen.push(view.largePx)
            verify([0, 1024, 2048, 4096].indexOf(view.largePx) >= 0, "largePx " + view.largePx + " at zoom " + view.zoom)
        }
        for (let i = 0; i < 14; ++i)
            step(1.5)
        near(view.zoom, 8 * view.zoomAtFull, 1e-6, "zoomed in to 8 × full")
        wait(200)
        verify([0, 1024, 2048, 4096].indexOf(view.largePx) >= 0, "largePx at 8 × full: " + view.largePx)
        for (let i = 0; i < 14; ++i)
            step(1 / 1.5)
        for (const c of requests(core)) {
            verify([1024, 2048, 4096].indexOf(c.args.large_px) >= 0, "asked " + JSON.stringify(c.args))
            verify(c.args.tier === undefined, "no tier under Quality")
        }
        const asked = requests(core).map(c => c.args.large_px)
        compare(asked, [1024, 2048, 4096], "each once, each larger")
        verify(seen.every((px, i) => i === 0 || px >= seen[i - 1]), "never smaller: " + seen)

        // Speed: the 512 tier at the screen's scale, whatever the zoom.
        const speedCore = fakeCore()
        const ofSlow = () => requests(speedCore).filter(c => c.args.items.some(i => i.path === path2))
        const slow = createTemporaryObject(viewComponent, win.contentItem, {path: path2, quality: false})
        compare(slow.largePx, 0)
        tryVerify(() => ofSlow().length === 1, 2000, "the Speed view asked")
        const args = ofSlow()[0].args
        compare(args.tier, 512)
        compare(args.scale, Math.max(100, Math.min(400, Math.round(dpr * 100))) / 100)
        verify(args.large_px === undefined)
        answer(speedCore, path2, speedBox(), speedPng())
        tryCompare(slow, "pictureState", "ready", 5000)
        for (let i = 0; i < 10; ++i) {
            slow.zoomAbout(400, 300, 1.5)
            wait(200)
        }
        compare(ofSlow().length, 1, "nothing more asked")
        compare(slow.largePx, 0)
        // Full under Speed is one pixel of the 512-tier render, never below fit.
        slow.showFull()
        near(slow.pictureRect.width, Math.max(800, speedBox() / dpr), 1e-6, "full is the tier render's pixels, or fit")
    }

    function test_never_smaller_than_one_shown() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        // Stepped up to 2048 with a render that isn't the original (the picture is larger).
        view.zoomAbout(400, 300, 2.2)
        tryVerify(() => openRequests(core).some(c => c.args.large_px === 2048), 1000, "2048 asked")
        answer(core, path, 2048, png.r2048)
        tryVerify(() => String(front(view).source).indexOf("r2048") > 0, 5000, "the 2048 render shows")
        // Back at fit, past the rest: nothing smaller is asked.
        view.showFit()
        wait(400)
        compare(requests(core).map(c => c.args.large_px), [1024, 2048], "nothing new asked")
        compare(view.largePx, 2048)
    }

    function test_the_first_ask_follows_the_last_shape() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const of = p => openRequests(core).filter(c => c.args.items[0].path === p)
        const files = {1024: png.r1024, 2048: png.r2048, 4096: png.p3000}
        const wide = {1024: png.w1024, 2048: png.w2048, 4096: png.w2048}
        // Nothing shown yet: the cover of the view's long side.
        const view = createTemporaryObject(wideComponent, win.contentItem, {path: path})
        const first = cover(1600 * dpr)
        tryVerify(() => of(path).length === 1, 2000, "asked")
        compare(of(path)[0].args.large_px, first, "the view's long side")
        answer(core, path, first, files[first])
        tryCompare(view, "pictureState", "ready", 5000)
        // 3:2 at fit in 1600 x 500 is 750 x 500.
        near(view.pictureRect.width, 750, 1)
        // The next path: the cover of the long side that shape has at fit.
        const next = cover(750 * dpr)
        view.path = path2
        tryVerify(() => of(path2).length === 1, 2000, "the next asked")
        compare(of(path2)[0].args.large_px, next, "the last shape's long side")
        compare(view.largePx, next)
        if (dpr === 1)
            compare([first, next], [2048, 1024])
        answer(core, path2, next, files[next])
        tryCompare(view, "pictureState", "ready", 5000)
        wait(300)
        compare(requests(core).length, 2, "it covers the next one: nothing more")
        // Another shape that needs more (4:1 at fit is 1600 x 400): asked by the last shape, then
        // the larger size after the rest.
        view.path = path3
        tryVerify(() => of(path3).length === 1, 2000, "the third asked")
        compare(of(path3)[0].args.large_px, next)
        answer(core, path3, next, wide[next])
        tryCompare(view, "pictureState", "ready", 5000)
        near(view.pictureRect.width, 1600, 1)
        tryVerify(() => of(path3).some(c => c.args.large_px === cover(1600 * dpr)), 2000, "stepped up after the rest")
        // A new view keeps nothing of it: the view's long side again.
        const fresh = createTemporaryObject(wideComponent, win.contentItem, {path: path4})
        tryVerify(() => of(path4).length === 1, 2000, "the new view asked")
        compare(of(path4)[0].args.large_px, first, "a new view: the view's long side")
    }

    function test_a_larger_size_waits_for_a_150_ms_rest() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        compare(requests(core).length, 1)
        // Zoomed past what 1024 covers, then on again before 150 ms: nothing is asked meanwhile.
        // Each "nothing asked" is checked straight after a change (no event runs in between) or
        // where the clock shows the rest can't have ended (a Timer may fire up to 5% early, so
        // 140 ms); a stall skips that check rather than failing it.
        const t0 = Date.now()
        view.zoomAbout(400, 300, 1.6)
        compare(requests(core).length, 1, "not straight after the change")
        wait(50)
        const t1 = Date.now()
        const restarted = t1 - t0 < 140
        view.zoomAbout(400, 300, 1.1)
        if (restarted)
            compare(requests(core).length, 1, "not before the first change rested")
        wait(110)
        const t2 = Date.now()
        // Past the first change's 150 ms, inside the second's: the second change started it again.
        if (restarted && t2 - t1 < 140) {
            compare(requests(core).length, 1, "not while zooming (" + (t2 - t0) + " ms after the first change)")
            compare(view.largePx, 1024)
        } else {
            console.log("ZoomView: a stall (" + (t1 - t0) + ", " + (t2 - t1) + " ms) skipped the check inside the rest")
        }
        tryVerify(() => requests(core).length === 2, 2000, "asked once it rested")
        if (restarted)
            verify(Date.now() - t1 >= 140, "asked no earlier than the rest after the last change")
        compare(requests(core)[1].args.large_px, 2048)
        compare(view.largePx, 2048)
    }

    function test_a_render_smaller_than_its_box_is_the_original() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        // A 600 x 400 original: the 1024 answer is the picture itself.
        const view = readyView(core, {}, png.p600)
        near(view.zoomAtFull, Math.max(1, 600 / (800 * dpr)) === 1 ? 1 : 1, 1e-6)
        compare(view.zoomAtFull, 1, "600 px fit in 800: at its own size")
        // In to the end: nothing larger is asked for it.
        for (let i = 0; i < 10; ++i)
            view.zoomAbout(400, 300, 1.5)
        wait(300)
        compare(requests(core).length, 1, "only 1024 was asked")
        compare(view.largePx, 1024)
        near(view.zoom, 8)
        compare(view.percent, 800)
    }

    function test_full_follows_a_render_that_shows_the_original() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        // Full is taken as 4096 until a render shows otherwise.
        view.showFull()
        verify(view.atFull)
        near(view.pictureRect.width, 4096 / dpr)
        // At full the long side is 4096 device pixels: 4096 is asked after the rest.
        tryVerify(() => openRequests(core).some(c => c.args.large_px === 4096), 1000, "4096 asked")
        // Its render is 3000 x 2000: the original. The view stays at full, now 3000 wide.
        answer(core, path, 4096, png.p3000)
        tryVerify(() => Math.abs(view.pictureRect.width - 3000 / dpr) < 1e-6, 5000, "full is the original's")
        verify(view.atFull, "still at full")
        compare(view.percent, 100)
        near(view.zoomAtFull, 3000 / (800 * dpr))
        // And nothing larger is ever asked.
        view.zoom = 1000
        wait(300)
        compare(openRequests(core).length, 0)
    }

    // ---- the swap --------------------------------------------------------------------------------

    function front(view) {
        return [view.children.find(c => String(c).startsWith("QQuickImage") && c.visible)]
            .filter(x => !!x)[0] || null
    }

    function test_smaller_render_shows_while_larger_loads() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        const small = front(view)
        verify(small, "the 1024 render shows")
        view.zoomAbout(250, 200, 2.2)
        view.panBy(-37, 21)
        tryVerify(() => openRequests(core).some(c => c.args.large_px === 2048), 1000, "2048 asked")
        // While it is out, the 1024 render shows; the view is live.
        compare(view.pictureState, "ready")
        compare(front(view), small)
        verify(String(small.source).indexOf("r1024") > 0)
        const was = [view.centreX, view.centreY, view.zoom]
        // Copied: a rect read from a property is read again at each use.
        const r = view.pictureRect
        const rect = {x: r.x, y: r.y, width: r.width, height: r.height}
        answer(core, path, 2048, png.r2048)
        // From the answer until the 2048 render shows, a render shows all along.
        tryVerify(() => {
            verify(front(view) !== null && view.pictureState === "ready", "a render shows while the 2048 one loads")
            return String(front(view).source).indexOf("r2048") > 0
        }, 5000, "the 2048 render shows")
        // The swap doesn't move the view.
        compare([view.centreX, view.centreY, view.zoom], was)
        // (Within a pixel: the two renders' heights are rounded differently, 683 of 1024 and 1365 of
        // 2048.)
        for (const k of ["x", "y", "width", "height"])
            near(view.pictureRect[k], rect[k], 1, k)
        compare(String(small.source), "", "the smaller one is let go")
    }

    function test_a_changed_files_new_render_replaces_the_old_without_a_blank() { // spec: APP-038
        const core = fakeCore()
        const view = readyView(core)
        view.zoomAbout(300, 300, 1.2)
        wait(200)
        compare(requests(core).length, 1, "1024 still covers it")
        const was = [view.centreX, view.centreY, view.zoom]
        const old = front(view)
        // The file changed in place: the client forgets the path, the view asks again.
        Thumbs.forget(path)
        tryVerify(() => openRequests(core).length === 1, 2000, "asked again")
        compare(requests(core).length, 2)
        for (let i = 0; i < 5; ++i) {
            compare(view.pictureState, "ready", "no blank while the new render is made")
            compare(front(view), old)
            verify(old.visible && String(old.source) !== "")
            wait(20)
        }
        answer(core, path, 1024, png.n1024)
        tryVerify(() => {
            verify(front(view) !== null && view.pictureState === "ready", "a render shows while the new one loads")
            return String(front(view).source).indexOf("n1024") > 0
        }, 5000, "the new render shows")
        compare([view.centreX, view.centreY, view.zoom], was)
    }

    function test_an_icon_answer_after_a_change_replaces_the_picture() { // spec: APP-038, Review Focus 5
        const core = fakeCore()
        const view = readyView(core)
        view.zoomAbout(300, 300, 1.2)
        // The file changed to one with no renderer: the new answer decides.
        Thumbs.forget(path)
        tryVerify(() => openRequests(core).length === 1, 2000, "asked again")
        compare(view.pictureState, "ready", "the old render shows while the new answer is out")
        answer(core, path, 1024, "", "icon")
        tryCompare(view, "pictureState", "icon", 2000)
        compare(front(view), null, "the old picture is gone")
        verify(view.children.filter(c => String(c).startsWith("QQuickImage")).every(i => String(i.source) === ""),
               "no image held")
        verify(findChild(view, "zoomNoPreviewText").visible)
        verify(view.atFit)
    }

    function test_a_step_up_icon_after_a_change_shows_the_fresh_render() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        // 1024 shows; zoomed, 2048 is out.
        view.zoomAbout(400, 300, 2.2)
        tryVerify(() => openRequests(core).some(c => c.args.large_px === 2048), 1000, "2048 asked")
        // The file changed in place: 2048 asked again, and it comes back as the icon.
        const n = requests(core).length
        Thumbs.forget(path)
        tryVerify(() => requests(core).length > n, 2000, "asked again")
        answer(core, path, 2048, "", "icon")
        tryCompare(view, "pictureState", "icon", 2000)
        const since = () => requests(core).slice(n).map(c => c.args.large_px)
        tryVerify(() => since().length >= 2, 2000, "the size shown asked again")
        compare(since(), [2048, 1024])
        // That size's fresh render comes back: it shows.
        compare(answer(core, path, 1024, png.n1024), 1)
        tryVerify(() => view.pictureState === "ready" && front(view) !== null
                        && String(front(view).source).indexOf("n1024") > 0, 5000, "the fresh render shows")
        verify(view.atFit)
        compare(view.largePx, 1024)
    }

    function test_an_icon_or_time_out_for_a_larger_size_keeps_the_smaller() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        const small = front(view)
        // A larger size of the same file comes back as the icon: the smaller render stays.
        view.zoomAbout(400, 300, 2.2)
        tryVerify(() => openRequests(core).some(c => c.args.large_px === 2048), 1000, "2048 asked")
        answer(core, path, 2048, "", "icon")
        wait(100)
        compare(view.pictureState, "ready", "an icon for 2048")
        compare(front(view), small)
        verify(String(small.source).indexOf("r1024") > 0)
        // A larger one that times out: the same.
        Thumbs.fallbackMs = 300
        view.zoomAbout(400, 300, 3)
        tryVerify(() => openRequests(core).some(c => c.args.large_px === 4096), 1000, "4096 asked")
        answer(core, path, 4096, "", "pending")
        tryVerify(() => Thumbs.requestLarge(path, 4096).state === "icon", 3000, "4096 timed out")
        wait(50)
        compare(view.pictureState, "ready", "a time-out for 4096")
        compare(front(view), small)
        verify(String(small.source).indexOf("r1024") > 0)
    }

    // ---- nothing to show -------------------------------------------------------------------------

    function test_icon_state_text() { // spec: APP-038, Review Focus 5
        const core = fakeCore()
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: path, mediaKind: "model_3d", name: "boat.glb"})
        compare(view.pictureState, "pending")
        compare(view.Accessible.name, "boat.glb, loading")
        tryVerify(() => openRequests(core).length === 1)
        answer(core, path, 1024, "", "icon")
        tryCompare(view, "pictureState", "icon")
        const words = findChild(view, "zoomNoPreviewText")
        verify(words.visible)
        compare(words.text, "No preview for this kind of file")
        compare(words.textFormat, Text.PlainText)
        compare(view.Accessible.name, "boat.glb: no preview for this kind of file")
        verify(!findChild(view, "zoomOverlay").visible, "no overlay")
        // No zoom, no pan.
        mouseWheel(view, 400, 300, 0, 120)
        view.zoomAbout(400, 300, 2)
        view.zoom = 3
        compare(view.zoom, 1)

        // A pending answer that never completes times out to the icon.
        Thumbs.fallbackMs = 300
        const late = createTemporaryObject(viewComponent, win.contentItem, {path: path2, name: "late.png"})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2))
        answer(core, path2, 1024, "", "pending")
        compare(late.pictureState, "pending")
        tryCompare(late, "pictureState", "icon", 3000)
        compare(late.Accessible.name, "late.png: no preview for this kind of file")
        verify(findChild(late, "zoomNoPreviewText").visible)
    }

    // Second audit N-1: a ready PNG that can't be loaded (the cache's clean-up removed it) is
    // forgotten and asked for again, once, as ThumbImage does; a second failure for the same path is
    // the icon.
    function test_a_gone_cached_file_is_asked_for_again_once() { // spec: APP-038
        const core = fakeCore()
        const p = "projects/p/x.png"
        const gone = png.r1024.replace("r1024", "gone")
        const asked = () => requests(core).filter(c => c.args.items[0].path === p)
        const lost = createTemporaryObject(viewComponent, win.contentItem, {path: p})
        tryVerify(() => asked().length === 1)
        compare(answer(core, p, 1024, gone), 1)
        tryVerify(() => asked().length === 2, 5000, "asked again after the first failure")
        compare(lost.pictureState, "pending")
        verify(!findChild(lost, "zoomNoPreviewText").visible)
        compare(answer(core, p, 1024, gone), 1)
        tryCompare(lost, "pictureState", "icon", 5000)
        verify(findChild(lost, "zoomNoPreviewText").visible, "No preview after the second failure")
        wait(200)
        compare(asked().length, 2, "not asked a third time")

        // Asked again, a PNG that loads shows.
        const p2 = "projects/p/y.png"
        const healed = createTemporaryObject(viewComponent, win.contentItem, {path: p2})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === p2))
        compare(answer(core, p2, 1024, gone), 1)
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === p2), 5000, "asked again")
        compare(answer(core, p2, 1024, png.r1024), 1)
        tryCompare(healed, "pictureState", "ready", 5000)
        // Healed, a later loss of the same path is asked again once more (the review's L-1): its
        // file rewritten, the re-render gone too.
        const asked2 = () => requests(core).filter(c => c.args.items[0].path === p2).length
        const before = asked2()
        Thumbs.forget(p2)
        tryVerify(() => asked2() === before + 1, 2000, "asked for the changed file")
        compare(answer(core, p2, 1024, gone), 1)
        tryVerify(() => asked2() === before + 2, 5000, "a second loss is asked again once")
        compare(answer(core, p2, 1024, png.r1024), 1)
        compare(healed.pictureState, "ready")

        // Another path, then the lost one again: its next failure is asked again once.
        const lostAsks = asked().length
        lost.path = "projects/p/w.png"
        wait(200)
        lost.path = p
        tryVerify(() => asked().length === lostAsks + 1, 5000, "the path shown again is asked again after its failure")
        compare(lost.pictureState, "pending")

        // Asked again, an ask that never answers ends in the client's time-out: No preview, not
        // pending for good.
        Thumbs.fallbackMs = 300
        const p3 = "projects/p/z.png"
        const silent = createTemporaryObject(viewComponent, win.contentItem, {path: p3})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === p3))
        compare(answer(core, p3, 1024, gone), 1)
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === p3), 5000, "asked again")
        compare(silent.pictureState, "pending")
        tryCompare(silent, "pictureState", "icon", 3000)
        verify(findChild(silent, "zoomNoPreviewText").visible)
    }

    // ---- the keys --------------------------------------------------------------------------------

    function test_keyboard_zoom_and_pan() { // spec: APP-038, APP-156
        const core = fakeCore()
        const view = readyView(core)
        view.forceActiveFocus()
        verify(view.activeFocus)
        keyClick(Qt.Key_Plus)
        near(view.zoom, 1.25, 1e-6, "+")
        keyClick(Qt.Key_Equal)
        near(view.zoom, 1.25 * 1.25, 1e-6, "=")
        keyClick(Qt.Key_Minus)
        near(view.zoom, 1.25, 1e-6, "-")
        view.zoom = 3
        const cx = view.centreX
        const x = view.pictureRect.x
        keyClick(Qt.Key_Left, Qt.ShiftModifier)
        near(view.pictureRect.x, x + 80, 1e-6, "Shift+Left pans a tenth of the view")
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        near(view.centreX, cx)
        const y = view.pictureRect.y
        keyClick(Qt.Key_Down, Qt.ShiftModifier)
        near(view.pictureRect.y, y - 60, 1e-6, "Shift+Down")
        keyClick(Qt.Key_Up, Qt.ShiftModifier)
        near(view.pictureRect.y, y)
        keyClick(Qt.Key_Return)
        verify(view.atFull, "Return: full")
        keyClick(Qt.Key_Enter)
        verify(view.atFit, "Enter: fit")
        // Key repeat zooms on.
        keyPress(Qt.Key_Plus)
        keyPress(Qt.Key_Plus, Qt.NoModifier, -1)
        keyRelease(Qt.Key_Plus)
        verify(view.zoom > 1.25, "repeat")
    }

    function test_other_keys_pass_through() { // spec: APP-143, APP-156
        const core = fakeCore()
        const view = createTemporaryObject(viewComponent, holder, {path: path})
        tryVerify(() => openRequests(core).length > 0)
        answer(core, path, 1024, png.r1024)
        tryCompare(view, "pictureState", "ready", 5000)
        view.forceActiveFocus()
        holder.keys = []
        const pass = [Qt.Key_3, Qt.Key_0, Qt.Key_P, Qt.Key_X, Qt.Key_G, Qt.Key_Left, Qt.Key_Right, Qt.Key_Up,
                      Qt.Key_Down, Qt.Key_Home, Qt.Key_End, Qt.Key_Space]
        for (const k of pass)
            keyClick(k)
        compare(holder.keys, pass, "each reached what holds the view")
        compare(view.zoom, 1)
        // Its own keys don't.
        keyClick(Qt.Key_Plus)
        compare(holder.keys.length, pass.length)
        // Not interactive: nothing is its own.
        view.interactive = false
        keyClick(Qt.Key_Plus)
        keyClick(Qt.Key_Return)
        compare(holder.keys.length, pass.length + 2, "+ and Return passed on")
        near(view.zoom, 1.25)
        mouseWheel(view, 400, 300, 0, 120)
        near(view.zoom, 1.25, 1e-6, "no wheel")
        mouseDrag(view, 400, 300, 100, 50)
        compare(view.centreX, 0.5, "no drag")
    }

    // ---- two views -------------------------------------------------------------------------------

    function test_bound_views_stay_in_step_and_unlink() { // spec: APP-141
        const core = fakeCore()
        const a = readyView(core)
        const b = createTemporaryObject(viewComponent, win.contentItem, {path: path2, y: 0})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2))
        answer(core, path2, 1024, png.q1024)
        tryCompare(b, "pictureState", "ready", 5000)
        a.zoomAbout(300, 200, 2.5)
        b.follows = a
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom], "takes the other's view")
        // A gesture on either moves both.
        a.panBy(-40, 30)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom])
        mouseWheel(b, 500, 300, 0, 120)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom], "b's wheel moves a")
        mouseDrag(b, 400, 300, -60, -40)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom], "b's drag moves a")
        b.forceActiveFocus()
        keyClick(Qt.Key_Plus)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom], "b's key moves a")
        const sizes = [a.largePx, b.largePx]
        // Unlinked: b stays where it is, then each moves alone.
        b.follows = null
        const bWas = [b.centreX, b.centreY, b.zoom]
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom])
        a.showFit()
        compare([b.centreX, b.centreY, b.zoom], bWas, "a moves alone")
        b.panBy(30, 30)
        verify(a.atFit, "b moves alone")
        // Linked again: b takes a's view.
        b.follows = a
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom])
        compare([a.path, b.path], [path, path2], "each keeps its own picture")
        // One level only: a view that follows can't be followed.
        const c = createTemporaryObject(viewComponent, win.contentItem, {path: path})
        tryCompare(c, "pictureState", "ready", 5000)
        ignoreWarning("ZoomView: a view that follows another can't be followed; it moves alone.")
        a.showFit()
        c.follows = b
        // A gesture on c moves c alone: neither b nor the one b follows.
        c.zoomAbout(200, 150, 2)
        verify(c.zoom > 1, "c zoomed")
        verify(a.atFit && b.atFit, "c moves alone")
        // And c takes no view from b when b moves.
        const cWas = [c.centreX, c.centreY, c.zoom]
        b.zoomAbout(600, 400, 3)
        verify(b.zoom > 1 && !a.atFit, "b moved (with a)")
        compare([c.centreX, c.centreY, c.zoom], cWas, "c doesn't follow b")
    }

    function test_a_follower_hidden_and_shown_keeps_following() { // spec: APP-141, APP-038
        const core = fakeCore()
        const a = readyView(core)
        const b = createTemporaryObject(viewComponent, win.contentItem, {path: path2})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2))
        answer(core, path2, 1024, png.q1024)
        tryCompare(b, "pictureState", "ready", 5000)
        b.follows = a
        a.zoomAbout(300, 200, 2.5)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom])
        const kept = [b.centreX, b.centreY, b.zoom]
        // Hidden while its leader moves, then shown: it shows the leader's view, not the one it had.
        b.visible = false
        a.panBy(-60, 40)
        a.zoomAbout(500, 300, 1.3)
        verify(a.zoom !== kept[2])
        b.visible = true
        tryCompare(b, "pictureState", "ready", 5000)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom], "it keeps following")
        // And it still moves with it.
        a.panBy(30, -20)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom])
    }

    // ---- the overlay -----------------------------------------------------------------------------

    function test_overlay_in_picture_coordinates() { // spec: APP-165
        const core = fakeCore()
        const view = createTemporaryObject(overlayComponent, win.contentItem, {path: path})
        verify(!findChild(view, "zoomOverlay").visible, "hidden until ready")
        tryVerify(() => openRequests(core).length > 0)
        answer(core, path, 1024, png.r1024)
        tryCompare(view, "pictureState", "ready", 5000)
        const at = () => view.pin.mapToItem(view, view.pin.width / 2, view.pin.height / 2)
        for (const step of [() => {}, () => view.zoomAbout(100, 400, 3), () => view.panBy(70, -40),
                            () => view.zoomAbout(600, 100, 1.7), () => view.showFit()]) {
            step()
            const p = view.fromPicture(0.25, 0.75)
            const q = at()
            near(q.x, p.x, 1e-6, "x")
            near(q.y, p.y, 1e-6, "y")
        }
        // The pin gets the hover and the click; a drag from it doesn't pan the view.
        view.zoomAbout(400, 300, 2)
        const c = at()
        mouseMove(view, c.x, c.y)
        tryVerify(() => view.pinHover.hovered, 2000, "hovered")
        mouseClick(view, c.x, c.y)
        compare(view.clicks, 1)
        const was = [view.centreX, view.centreY]
        mouseDrag(view, c.x, c.y, 80, 60)
        compare([view.centreX, view.centreY], was, "the pin's drag isn't the view's")
        // Off the pin, a drag pans.
        mouseDrag(view, 700, 500, -80, -60)
        verify(view.centreX !== was[0], "the view's own drag pans")
    }

    function test_a_press_on_an_overlay_child_is_the_childs() { // spec: APP-165, APP-038
        const core = fakeCore()
        // A pin that takes the press with a TapHandler, then one with a MouseArea.
        for (const [comp, p, kind] of [[tapPinComponent, path, "TapHandler"], [overlayComponent, path2, "MouseArea"]]) {
            const view = createTemporaryObject(comp, win.contentItem, {path: p})
            tryVerify(() => {
                answer(core, p, 1024, png.r1024)
                return view.pictureState === "ready"
            }, 5000, kind + ": ready")
            view.zoomAbout(400, 300, 1.5)
            const c = view.pin.mapToItem(view, view.pin.width / 2, view.pin.height / 2)
            win.contentItem.forceActiveFocus()
            verify(!view.activeFocus)
            // One click: the pin's only.
            mouseClick(view, c.x, c.y)
            compare(view.clicks, 1, kind + ": the pin has its click")
            verify(!view.activeFocus, kind + ": the view doesn't take the keyboard")
            // Two quick clicks: the pin's twice, and the zoom stays.
            const was = [view.centreX, view.centreY, view.zoom]
            mouseClick(view, c.x, c.y)
            mouseClick(view, c.x, c.y)
            compare(view.clicks, 3, kind + ": two more clicks")
            compare([view.centreX, view.centreY, view.zoom], was, kind + ": two clicks on the pin leave the zoom alone")
            // A drag begun on the pin doesn't pan.
            mouseDrag(view, c.x, c.y, 80, 60)
            compare([view.centreX, view.centreY, view.zoom], was, kind + ": a drag from the pin doesn't pan")
            // The wheel over it still zooms the view.
            mouseWheel(view, c.x, c.y, 0, 120)
            near(view.zoom, was[2] * 1.25, 1e-6, kind + ": the wheel over the pin zooms")
            // A click beside it gives the view the keyboard.
            wait(Qt.styleHints.mouseDoubleClickInterval + 50)
            mouseClick(view, c.x + 100, c.y - 100)
            verify(view.activeFocus, kind + ": a click beside the pin gives the view the keyboard")
            compare(view.clicks, 3)
            // Gone before the next, which would lie over it.
            view.destroy()
            wait(0)
        }
    }

    function test_a_pins_own_drag_is_the_pins() { // spec: APP-165, APP-038
        const core = fakeCore()
        const view = createTemporaryObject(dragPinComponent, win.contentItem, {path: path})
        tryVerify(() => openRequests(core).length > 0)
        answer(core, path, 1024, png.r1024)
        tryCompare(view, "pictureState", "ready", 5000)
        view.zoomAbout(400, 300, 1.5)
        verify(view.interactive)
        const centre = () => view.pin.mapToItem(view, view.pin.width / 2, view.pin.height / 2)
        // The pin's own DragHandler drags it; the view doesn't move.
        let c = centre()
        const pinWas = [view.pin.x, view.pin.y]
        const was = [view.centreX, view.centreY, view.zoom]
        mouseDrag(view, c.x, c.y, 80, 60)
        near(view.pin.x - pinWas[0], 80, 1, "the pin moved across")
        near(view.pin.y - pinWas[1], 60, 1, "the pin moved down")
        compare([view.centreX, view.centreY, view.zoom], was, "the view's centre and zoom stay")
        // Disabled, the pin takes no press: the drag pans the view.
        view.pin.enabled = false
        c = centre()
        const pinAt = [view.pin.x, view.pin.y]
        mouseDrag(view, c.x, c.y, 80, 60)
        verify(view.centreX !== was[0] && view.centreY !== was[1], "a disabled pin: the drag pans")
        compare([view.pin.x, view.pin.y], pinAt, "the disabled pin isn't dragged")
        // Hidden, the same.
        view.setView(was[0], was[1], was[2])
        view.pin.enabled = true
        view.pin.visible = false
        c = centre()
        mouseDrag(view, c.x, c.y, 80, 60)
        verify(view.centreX !== was[0] && view.centreY !== was[1], "a hidden pin: the drag pans")
    }

    function test_an_overlay_child_takes_the_press_only_while_enabled() { // spec: APP-165, APP-038
        const core = fakeCore()
        const view = createTemporaryObject(barePinComponent, win.contentItem, {path: path})
        tryVerify(() => openRequests(core).length > 0)
        answer(core, path, 1024, png.r1024)
        tryCompare(view, "pictureState", "ready", 5000)
        view.zoomAbout(400, 300, 1.5)
        const c = view.pin.mapToItem(view, view.pin.width / 2, view.pin.height / 2)
        const was = [view.centreX, view.centreY, view.zoom]
        // Visible and enabled, with no handler: no tap (no keyboard, no double click), no pan.
        win.contentItem.forceActiveFocus()
        mouseClick(view, c.x, c.y)
        verify(!view.activeFocus, "a click on the child gives no keyboard")
        mouseDoubleClickSequence(view, c.x, c.y)
        wait(50)
        compare([view.centreX, view.centreY, view.zoom], was, "a double click on the child: no switch")
        mouseDrag(view, c.x, c.y, 80, 60)
        compare([view.centreX, view.centreY, view.zoom], was, "a drag from the child: no pan")
        // Disabled: the press is the view's.
        view.pin.enabled = false
        wait(Qt.styleHints.mouseDoubleClickInterval + 50)
        mouseClick(view, c.x, c.y)
        verify(view.activeFocus, "a disabled child: the click gives the keyboard")
        mouseDrag(view, c.x, c.y, 80, 60)
        verify(view.centreX !== was[0], "a disabled child: the drag pans")
    }

    // ---- cost ------------------------------------------------------------------------------------

    function test_a_hidden_view_asks_nothing() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: path, visible: false})
        wait(100)
        compare(requests(core).length, 0, "hidden: nothing asked")
        compare(view.pictureState, "none")
        const none = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        wait(100)
        compare(requests(core).length, 0, "no path: nothing asked")
        compare(none.pictureState, "none")
        view.visible = true
        tryVerify(() => requests(core).length === 1, 2000, "shown: asked")
        answer(core, path, 1024, png.r1024)
        tryCompare(view, "pictureState", "ready", 5000)
        view.zoomAbout(250, 200, 2)
        view.panBy(-30, 20)
        const kept = [view.centreX, view.centreY, view.zoom]
        view.visible = false
        compare(view.pictureState, "none")
        verify(view.children.filter(c => String(c).startsWith("QQuickImage")).every(i => String(i.source) === ""),
               "no image held")
        view.zoom = 3
        wait(300)
        compare(requests(core).length, 1, "nothing asked while hidden")
        // Shown again with the same path: its centre and zoom once the picture is ready.
        view.visible = true
        tryCompare(view, "pictureState", "ready", 5000)
        compare([view.centreX, view.centreY, view.zoom], kept, "the view as it was")
        // Hidden, then shown on another path: from fit.
        view.visible = false
        view.path = path2
        view.visible = true
        tryVerify(() => {
            answer(core, path2, 1024, png.r1024)
            return view.pictureState === "ready"
        }, 5000, "the other path shows")
        verify(view.atFit)
    }

    function test_a_view_with_no_size_asks_nothing() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const flat = createTemporaryObject(viewComponent, win.contentItem, {path: path, width: 0})
        const low = createTemporaryObject(viewComponent, win.contentItem, {path: path2, height: 0})
        wait(100)
        compare(requests(core).length, 0, "no width or no height: nothing asked")
        compare([flat.pictureState, low.pictureState], ["none", "none"])
        compare(flat.largePx, 0)
        flat.width = 800
        tryVerify(() => requests(core).length === 1, 2000, "a size: asked")
        answer(core, path, 1024, png.r1024)
        tryCompare(flat, "pictureState", "ready", 5000)
        flat.width = 0
        compare(flat.pictureState, "none")
        verify(flat.children.filter(c => String(c).startsWith("QQuickImage")).every(i => String(i.source) === ""),
               "no image held")
    }

    function test_quality_or_path_starts_from_fit() { // spec: APP-038, P4c-R27
        const core = fakeCore()
        const view = readyView(core)
        view.zoomAbout(400, 300, 3)
        view.quality = false
        verify(view.atFit)
        compare(view.largePx, 0)
        tryVerify(() => openRequests(core).some(c => c.args.tier === 512))
        answer(core, path, Math.round(512 * Math.max(1, Math.min(4, Math.round(dpr * 100) / 100))), png.t512)
        tryCompare(view, "pictureState", "ready", 5000)
        view.zoom = 4
        view.path = path2
        verify(view.atFit)
        compare(view.pictureState, "pending", "a new path drops both images at once")
        verify(view.children.filter(c => String(c).startsWith("QQuickImage")).every(i => !i.visible))
    }

    function test_one_wheel_step() { // spec: APP-038
        const core = fakeCore()
        const view = readyView(core)
        waitForRendering(view)
        const runs = []
        for (let i = 0; i < 10; ++i) {
            const t0 = Date.now()
            mouseWheel(view, 400, 300, 0, i < 5 ? 120 : -120)
            waitForRendering(view)
            runs.push(Date.now() - t0)
        }
        console.log("ZoomView: one wheel step to its frame, ms: " + runs.join(", "))
        verify(runs.every(ms => ms < 1000))
    }

    // ---- accessibility ---------------------------------------------------------------------------

    function test_a11y() { // spec: APP-156
        const core = fakeCore()
        const view = readyView(core)
        compare(view.Accessible.role, Accessible.Graphic)
        verify(view.activeFocusOnTab)
        verify(view.Accessible.description.indexOf("Return") >= 0)
        compare(walk.report(view), [])
        verify(walk.interactiveCount(view) >= 1)
        view.forceActiveFocus()
        const ring = findChild(view, "zoomFocusRing")
        verify(ring && ring.visible, "the focus ring")
        verify(Qt.colorEqual(ring.border.color, Theme.focus))
        // A click gives it the keyboard.
        view.focus = false
        win.contentItem.forceActiveFocus()
        mouseClick(view, 400, 300)
        verify(view.activeFocus)
        // A tab stop's actions: zoom in, zoom out, fit and 100%.
        const others = item => LilShim.accessibleOf(item).actions.filter(n => n.replace(/\s/g, "") !== "SetFocus")
        compare(others(view).sort(), ["Decrease", "Increase", "Press"])

        // A view that is no tab stop (quick look) exposes no action; its role and name stay.
        const look = createTemporaryObject(viewComponent, win.contentItem, {path: path, activeFocusOnTab: false})
        tryCompare(look, "pictureState", "ready", 5000)
        compare(others(look), [])
        compare(LilShim.accessibleOf(look).role, Accessible.Graphic)
        compare(LilShim.accessibleOf(look).name, "t1.png, fit")
        // The walk still reports its pointer handlers (wheel, drag and double click, with no keys
        // there by design), held by one item, zoomPointer: that item alone is what to exempt.
        verify(walk.report(look).length > 0, "its pointer handlers have no tab stop to own them")
        verify(walk.report(look).every(w => w.indexOf("zoomPointer") >= 0), "only zoomPointer: " + walk.report(look))
        compare(walk.report(look, item => item.objectName === "zoomPointer" && !item.parent.activeFocusOnTab), [])
        look.activeFocusOnTab = true
        compare(others(look).sort(), ["Decrease", "Increase", "Press"], "a tab stop again: the actions again")

        // One of Survey's cells (interactive false, a tab stop): the walk passes with nothing
        // exempted, its handlers being off.
        const cell = createTemporaryObject(viewComponent, win.contentItem, {path: path, interactive: false})
        tryCompare(cell, "pictureState", "ready", 5000)
        compare(walk.report(cell), [])
    }

    function test_a_view_that_isnt_interactive_offers_no_actions() { // spec: APP-156, APP-038
        const core = fakeCore()
        const view = readyView(core, {interactive: false})
        verify(view.activeFocusOnTab, "a tab stop")
        const others = item => LilShim.accessibleOf(item).actions.filter(n => n.replace(/\s/g, "") !== "SetFocus")
        compare(others(view), [], "no actions")
        view.Accessible.increaseAction()
        verify(view.atFit, "the increase action doesn't zoom it")
        compare(view.Accessible.description, "", "no input in the description")
        compare(LilShim.accessibleOf(view).name, "t1.png, fit")
        // Interactive again: they return.
        view.interactive = true
        compare(others(view).sort(), ["Decrease", "Increase", "Press"])
        verify(view.Accessible.description.indexOf("Return") >= 0)
        view.Accessible.increaseAction()
        near(view.zoom, 1.25, 1e-6, "the increase action zooms")
        // Off again (a note being drawn): gone again.
        view.interactive = false
        compare(others(view), [], "no actions once more")
        view.Accessible.increaseAction()
        near(view.zoom, 1.25, 1e-6, "the increase action doesn't zoom it")
        compare(view.Accessible.description, "")
    }

    function test_no_switch_where_fit_is_full() { // spec: APP-038, APP-156, P4c-R14
        // Under Speed the 512-tier render is scaled up to fill the view: fit and full at once.
        const core = fakeCore()
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: path, quality: false})
        tryVerify(() => openRequests(core).length === 1, 2000, "the 512 tier asked")
        compare(answer(core, path, speedBox(), speedPng()), 1)
        tryCompare(view, "pictureState", "ready", 5000)
        verify(view.atFit && view.atFull, "fit is full")
        const others = item => LilShim.accessibleOf(item).actions.filter(n => n.replace(/\s/g, "") !== "SetFocus")
        const state = () => [view.centreX, view.centreY, view.zoom]
        const was = state()
        // Nothing offers the switch.
        compare(others(view).sort(), ["Decrease", "Increase"], "no press action")
        verify(view.Accessible.description.indexOf("Return") < 0, "no Return: " + view.Accessible.description)
        verify(view.Accessible.description.indexOf("double click") < 0, "no double click")
        verify(view.Accessible.description.indexOf("Plus and minus") >= 0, "the zoom keys stay")
        compare(view.Accessible.name, "t1.png, fit")
        // And nothing switches.
        view.forceActiveFocus()
        keyClick(Qt.Key_Return)
        compare(state(), was, "Return")
        mouseDoubleClickSequence(view, 400, 300)
        wait(50)
        compare(state(), was, "a double click")
        view.Accessible.pressAction()
        compare(state(), was, "the press action")
        // After one +, the switch works again.
        view.forceActiveFocus()
        keyClick(Qt.Key_Plus)
        near(view.zoom, 1.25, 1e-6, "+ zooms")
        compare(others(view).sort(), ["Decrease", "Increase", "Press"])
        verify(view.Accessible.description.indexOf("Return") >= 0)
        keyClick(Qt.Key_Return)
        verify(view.atFit && view.atFull, "Return switches to full, here fit")
        keyClick(Qt.Key_Plus)
        view.Accessible.pressAction()
        verify(view.atFull, "the press action switches")
    }

    function test_a_view_that_is_no_tab_stop_describes_no_keys() { // spec: APP-156
        // Read from the attached Accessible.description itself (LilShim's accessibleOf doesn't carry
        // the description).
        const core = fakeCore()
        const look = readyView(core, {activeFocusOnTab: false})
        compare(look.Accessible.description, "The wheel zooms, a drag pans, a double click switches between fit and 100%.")
        look.interactive = false
        compare(look.Accessible.description, "")
        // Where fit is full (Speed, the render scaled up), no double click either.
        const speed = createTemporaryObject(viewComponent, win.contentItem, {path: path2, quality: false, activeFocusOnTab: false})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2), 2000)
        compare(answer(core, path2, speedBox(), speedPng()), 1)
        tryCompare(speed, "pictureState", "ready", 5000)
        verify(speed.atFit && speed.atFull)
        compare(speed.Accessible.description, "The wheel zooms, a drag pans.")
    }

    // ---- a quick run of paths (the audit's M-2) --------------------------------------------------

    function test_a_quick_run_of_paths_asks_for_the_first_and_the_last() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        const p = n => "projects/p/assets/img_dock/candidates/r_1/s" + n + ".png"
        // Each path asked, in order (a request may carry several items).
        const asked = n0 => requests(core).slice(n0).reduce((l, c) => l.concat(c.args.items.map(i => i.path)), [])
        // After a pause, a new path asks at once.
        wait(200)
        let n = requests(core).length
        view.path = p(1)
        verify(!view._askAfterRest, "a path after a pause asks at once")
        tryVerify(() => asked(n).length === 1, 2000, "asked")
        compare(asked(n), [p(1)])
        // Five, each sooner than the rest after the one before: the first at once, the last once it
        // has rested, nothing for the three between. (Set back to back: no wait between them.)
        wait(200)
        n = requests(core).length
        view.path = p(2)
        verify(!view._askAfterRest, "the first of five asks at once")
        view.path = p(3)
        view.path = p(4)
        view.path = p(5)
        view.path = p(6)
        verify(view._askAfterRest, "the fifth waits for the rest")
        compare(view.pictureState, "pending", "the placeholder meanwhile")
        tryVerify(() => asked(n).length === 2, 2000, "the fifth asked once rested")
        wait(300)
        compare(asked(n), [p(2), p(6)], "nothing for the three between")
        compare(answer(core, p(6), 1024, png.r1024), 1)
        tryCompare(view, "pictureState", "ready", 5000)
        // Speed asks (the 512 tier) follow the same rule.
        const speed = createTemporaryObject(viewComponent, win.contentItem, {path: path2, quality: false})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2), 2000)
        compare(answer(core, path2, speedBox(), speedPng()), 1)
        tryCompare(speed, "pictureState", "ready", 5000)
        wait(200)
        n = requests(core).length
        speed.path = p(7)
        speed.path = p(8)
        speed.path = p(9)
        tryVerify(() => asked(n).length === 2, 2000, "Speed: the last asked once rested")
        wait(300)
        compare(asked(n), [p(7), p(9)], "Speed: the first and the last")
        verify(requests(core).slice(n).every(c => c.args.tier === 512), "the 512 tier")
    }

    function test_a_views_first_path_asks_at_once() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        view.path = path
        verify(!view._askAfterRest, "the first path asks at once")
        const asked = () => requests(core).reduce((l, c) => l.concat(c.args.items.map(i => i.path)), [])
        // Sooner than the rest, before any picture came: these wait too, and only the last is asked.
        // (No wait between: on a slow machine a wait could outlast the rest.)
        view.path = path2
        verify(view._askAfterRest, "a quick second path waits for the rest")
        view.path = path
        view.path = path2
        tryVerify(() => asked().length === 2, 2000, "the last asked after the rest")
        compare(asked(), [path, path2])
        // After an empty path, a path asks at once again.
        view.path = ""
        view.path = path
        verify(!view._askAfterRest, "a path after an empty one asks at once")
    }

    // ---- the audit's M-3, L-1, L-2, L-6, L-7 -----------------------------------------------------

    function test_a_known_original_zoomed_past_full_asks_nothing_more() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        // The 1024 answer is 600 x 400: the original.
        const view = readyView(core, {}, png.p600)
        compare(view.zoomAtFull, 1)
        view.zoomAbout(400, 300, 6)
        verify(view.zoom > view.zoomAtFull, "past full")
        view.zoom = 1000
        wait(400)
        compare(requests(core).length, 1, "nothing more asked for a known original")
        compare(view.largePx, 1024)
    }

    function test_a_follower_moves_alone_while_its_leader_isnt_ready() { // spec: APP-141, APP-038
        const core = fakeCore()
        // The leader shows the icon.
        const a = createTemporaryObject(viewComponent, win.contentItem, {path: path})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path), 2000)
        answer(core, path, 1024, "", "icon")
        tryCompare(a, "pictureState", "icon", 2000)
        const b = createTemporaryObject(viewComponent, win.contentItem, {path: path2})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2), 2000)
        answer(core, path2, 1024, png.q1024)
        tryCompare(b, "pictureState", "ready", 5000)
        b.follows = a
        // The wheel, zoomAbout, a key and setView move the follower alone.
        mouseWheel(b, 400, 300, 0, 120)
        near(b.zoom, 1.25, 1e-6, "the wheel zooms the follower")
        b.zoomAbout(400, 300, 1.6)
        near(b.zoom, 2, 1e-6, "zoomAbout zooms it")
        b.forceActiveFocus()
        keyClick(Qt.Key_Plus)
        near(b.zoom, 2.5, 1e-6, "a key zooms it")
        b.setView(0.4, 0.45, 3)
        compare([b.centreX, b.centreY, b.zoom], [0.4, 0.45, 3], "setView sets it")
        compare(a.zoom, 1)
        // The leader's picture turns ready (its file changed): the follower takes its view.
        Thumbs.forget(path)
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path), 2000, "the leader asks again")
        answer(core, path, 1024, png.r1024)
        tryCompare(a, "pictureState", "ready", 5000)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom], "the leader's view again")
        // And from then on it moves with it.
        b.zoomAbout(400, 300, 2)
        compare([a.centreX, a.centreY, a.zoom], [b.centreX, b.centreY, b.zoom])
        verify(a.zoom > 1)
    }

    function test_a_follower_takes_its_leader_shown_again() { // spec: APP-141, APP-038
        const core = fakeCore()
        const a = readyView(core)
        const b = createTemporaryObject(viewComponent, win.contentItem, {path: path2})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2))
        answer(core, path2, 1024, png.q1024)
        tryCompare(b, "pictureState", "ready", 5000)
        b.follows = a
        a.setView(0.4, 0.45, 3)
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom])
        // The leader hidden and shown again: it comes back at zoom 3, and so does the follower.
        a.visible = false
        a.visible = true
        tryCompare(a, "pictureState", "ready", 5000)
        near(a.zoom, 3, 1e-6, "the leader as it was")
        compare([b.centreX, b.centreY, b.zoom], [a.centreX, a.centreY, a.zoom], "the follower at the leader's view")
    }

    function test_a_view_shown_again_asks_first_the_size_it_showed() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        view.zoomAbout(400, 300, 2.2)
        tryVerify(() => openRequests(core).some(c => c.args.large_px === 2048), 1000, "2048 asked")
        answer(core, path, 2048, png.r2048)
        tryVerify(() => front(view) !== null && String(front(view).source).indexOf("r2048") > 0, 5000, "2048 shows")
        view.visible = false
        // The client forgets what it had, so what the view asks reaches the core.
        Thumbs.reset()
        const n = requests(core).length
        view.visible = true
        compare(view.largePx, 2048, "the size it showed")
        tryVerify(() => requests(core).length > n, 2000, "asked")
        compare(requests(core)[n].args.large_px, 2048, "the first ask after the show")
        answer(core, path, 2048, png.r2048)
        tryCompare(view, "pictureState", "ready", 5000)
        verify(String(front(view).source).indexOf("r2048") > 0)
        wait(300)
        verify(!requests(core).slice(n).some(c => c.args.large_px === 1024), "no 1024 asked")
    }

    function test_a_view_shown_again_asks_no_box_above_an_original_it_knew() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const of = p => requests(core).filter(c => c.args.items[0].path === p).map(c => c.args.large_px)
        // A tall picture first, then a 1024 x 512 original whose answer names its size: the last
        // shape is now 2:1, so after a hide the need at fit is the view's width (1600 px).
        const view = createTemporaryObject(bigComponent, win.contentItem, {path: path})
        tryVerify(() => of(path).length === 1, 2000, "asked")
        compare(answer(core, path, cover(1600 * dpr), png.tall2048), 1)
        tryCompare(view, "pictureState", "ready", 5000)
        wait(200)
        const box = cover(1000 * dpr)
        view.path = path2
        tryVerify(() => of(path2).length === 1, 2000, "the next asked")
        compare(answer(core, path2, box, png.o1024, "", {w: 1024, h: 512}), 1)
        tryVerify(() => view.pictureState === "ready" && front(view) !== null
                        && String(front(view).source).indexOf("o1024") > 0, 5000, "the original shows")
        wait(300)
        compare(of(path2), [box], "before the hide")
        view.visible = false
        view.visible = true
        compare(view.largePx, box, "the first ask after the show holds the original")
        tryCompare(view, "pictureState", "ready", 5000)
        wait(300)
        compare(of(path2), [box], "nothing new asked after the show")
    }

    function test_a_view_shown_again_asks_by_its_need_when_the_original_wasnt_known() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        // The 1024 render of a 3000 x 2000 picture names nothing: full is taken as 4096.
        const view = readyView(core)
        wait(300)
        view.visible = false
        // Larger while hidden: the 3:2 shape at fit is now 1500 px wide.
        view.width = 1600
        view.height = 1000
        const n = requests(core).length
        view.visible = true
        compare(view.largePx, cover(1500 * dpr), "by the view's need")
        tryVerify(() => requests(core).length > n, 2000, "asked")
        compare(requests(core)[n].args.large_px, cover(1500 * dpr), "the first ask after the show")
    }

    function test_the_need_follows_the_screen_scale() { // spec: APP-038, P4c-R14
        // Offscreen can't change the scale: the need the scale handler works out again, at two
        // scales (the handler itself is checked by reading).
        const core = fakeCore()
        const view = readyView(core)
        near(view._needAt(1), 800, 1e-6, "the picture's long side at scale 1")
        near(view._needAt(2), 1600, 1e-6, "twice at scale 2")
        compare([view._cover(view._needAt(1)), view._cover(view._needAt(2))], [1024, 2048])
        // Before any picture, by the view's own long side.
        const fresh = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        near(fresh._needAt(2), 1600, 1e-6)
    }
    // ---- the original's size, a late answer, the quick path's look-up, the wait (Task 32) --------

    // A view of `p` answered at its first box with the 1024 x 512 render, naming `original`.
    function namedView(core, p, original) {
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: p})
        const box = cover(800 * dpr)
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === p), 2000, "asked " + p)
        compare(answer(core, p, box, png.o1024, "", original), 1)
        tryCompare(view, "pictureState", "ready", 5000)
        return view
    }

    // Whether one of the view's two images holds the PNG named `name` (shown or loading).
    function holds(view, name) {
        return view.children.some(c => String(c).startsWith("QQuickImage") && String(c.source).indexOf(name) > 0)
    }

    function test_a_named_original_is_full_from_the_first_answer() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const of = p => requests(core).filter(c => c.args.items[0].path === p).map(c => c.args.large_px)
        // A tall picture first, so the next path's first ask covers the long side that shape has
        // at fit (1000 px in a 1600 x 1000 view).
        const view = createTemporaryObject(bigComponent, win.contentItem, {path: path})
        const first = cover(1600 * dpr)
        tryVerify(() => of(path).length === 1, 2000, "asked")
        compare(answer(core, path, first, png.tall2048), 1)
        tryCompare(view, "pictureState", "ready", 5000)
        wait(200)
        const box = cover(1000 * dpr)
        view.path = path2
        tryVerify(() => of(path2).length === 1, 2000, "the next asked")
        compare(of(path2), [box], "by the last shape")
        // A 1024 x 512 original, its answer naming its size.
        compare(answer(core, path2, box, png.o1024, "", {w: 1024, h: 512}), 1)
        tryVerify(() => view.pictureState === "ready" && holds(view, "o1024") && front(view) !== null
                        && String(front(view).source).indexOf("o1024") > 0, 5000, "the original shows")
        // At its own size from the first answer, never more than a screen pixel a picture pixel.
        const fit = Math.min(1600 / 1024, 1000 / 512, 1 / dpr)
        near(view.pictureRect.width, 1024 * fit, 1e-6, "its own size")
        near(view.zoomAtFull, Math.max(1, 1 / (dpr * fit)), 1e-6, "zoomAtFull")
        view.showFull()
        verify(view.atFull)
        compare(view.percent, 100, "100% is exact")
        // And no box it can't use: zoomed to the end, nothing larger than the one that holds it.
        view.zoom = 1000
        wait(400)
        compare(of(path2), [box], "nothing larger asked")
    }

    function test_a_named_original_sets_full_and_the_largest_box() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const of = p => requests(core).filter(c => c.args.items[0].path === p).map(c => c.args.large_px)
        // 3000 x 1500, answered at 1024: full is 3000 x 1500, and "100%" asks 4096.
        const big = namedView(core, path, {w: 3000, h: 1500})
        near(big.pictureRect.width, 800, 1e-6, "fit")
        near(big.zoomAtFull, 3000 / (800 * dpr), 1e-6, "full is the original's")
        big.showFull()
        near(big.pictureRect.width, 3000 / dpr, 1e-6)
        near(big.pictureRect.height, 1500 / dpr, 1e-6)
        compare(big.percent, 100)
        tryVerify(() => of(path).indexOf(4096) >= 0, 2000, "100% asks 4096")
        // 8000 x 4000: full is that, scaled down to fit a 4096 box.
        const huge = namedView(core, path2, {w: 8000, h: 4000})
        near(huge.zoomAtFull, 4096 / (800 * dpr), 1e-6, "4096 x 2048")
        huge.showFull()
        near(huge.pictureRect.width, 4096 / dpr, 1e-6)
        near(huge.pictureRect.height, 2048 / dpr, 1e-6)
        // 2000 x 1000: zoomed to the end, 2048 holds it; 4096 is never asked.
        const mid = namedView(core, path3, {w: 2000, h: 1000})
        mid.zoom = 1000
        tryVerify(() => of(path3).indexOf(2048) >= 0, 2000, "2048 asked")
        wait(300)
        compare(of(path3).indexOf(4096), -1, "no box it can't use")
        // A size that disagrees with the render's shape, 0 x 0, or past 16384 is ignored: 4096 is
        // assumed, as for an answer naming none.
        // 1000 x 503 predicts a short side of 515.07 for the 1024 px render: 3 px off. 512 x 256 has
        // the render's shape but is smaller than the 1024 x 512 render (a render is never scaled up).
        const odd = [{w: 3000, h: 3000}, {w: 0, h: 0}, {w: 20000, h: 10}, {w: 1000, h: 503}, {w: 512, h: 256}]
        for (let i = 0; i < odd.length; ++i) {
            const v = namedView(core, "projects/p/assets/img_dock/candidates/r_1/odd" + i + ".png", odd[i])
            near(v.zoomAtFull, 4096 / (800 * dpr), 1e-6, "ignored: " + JSON.stringify(odd[i]))
            near(v.pictureRect.width, 800, 1e-6)
        }
        // Within a pixel: 2050 x 1026 predicts 512.5 for the 1024 px render (a 2050 x 1026 picture
        // scaled to 1024 is 512.5 tall, rounded to 512 or 513 by the encoder), so it is used.
        const edge = namedView(core, "projects/p/assets/img_dock/candidates/r_1/edge.png", {w: 2050, h: 1026})
        near(edge.zoomAtFull, 2050 / (800 * dpr), 1e-6, "used: 2050 x 1026")
        // The render's own size, and one a pixel smaller on the long side, are used.
        const same = namedView(core, "projects/p/assets/img_dock/candidates/r_1/same.png", {w: 1024, h: 512})
        near(same.zoomAtFull, Math.max(1, 1024 / (800 * dpr)), 1e-6, "used: 1024 x 512")
        const less = namedView(core, "projects/p/assets/img_dock/candidates/r_1/less.png", {w: 1023, h: 512})
        near(less.zoomAtFull, Math.max(1, 1023 / (800 * dpr)), 1e-6, "used: 1023 x 512")
    }

    function test_a_late_answer_keeps_the_picture_until_a_real_one() { // spec: APP-038, P4c-R14
        Thumbs.fallbackMs = 300
        const core = fakeCore()
        const view = readyView(core)
        const old = front(view)
        // The file changed in place: asked again, and no answer comes in time (the client's
        // fallback icon, provisional).
        Thumbs.forget(path)
        tryVerify(() => openRequests(core).length === 1, 2000, "asked again")
        compare(answer(core, path, 1024, "", "pending"), 1)
        tryVerify(() => Thumbs.heldLarge(path, 1024).late === true, 5000, "late")
        wait(50)
        compare(view.pictureState, "ready", "the picture stays")
        compare(front(view), old)
        verify(String(old.source).indexOf("r1024") > 0)
        // The real answer replaces it.
        core.emit("thumbs", "event", {kind: "ready", sha256: sha, renderer: "image@2", px: 1024, file: png.n1024})
        tryVerify(() => view.pictureState === "ready" && front(view) !== null
                        && String(front(view).source).indexOf("n1024") > 0, 5000, "the real answer shows")
        // With no picture to keep, a late answer shows the icon.
        const fresh = createTemporaryObject(viewComponent, win.contentItem, {path: path2})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === path2), 2000)
        tryCompare(fresh, "pictureState", "icon", 5000)
        verify(findChild(fresh, "zoomNoPreviewText").visible)
    }

    function test_quick_paths_show_what_the_client_holds() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const box = cover(800 * dpr)
        // The client already holds two takes at the size the view asks (another view showed them).
        Thumbs.requestLarge(path2, box)
        Thumbs.requestLarge(path3, box)
        tryVerify(() => openRequests(core).length > 0, 2000)
        core.answerThumbs({[path2]: {state: "ready", sha256: sha, file: png.r1024},
                           [path3]: {state: "ready", sha256: "d".repeat(64), file: png.n1024}})
        compare(Thumbs.heldLarge(path3, box).state, "ready")
        const n = requests(core).length
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        view.path = path
        const t = Date.now()
        view.path = path2
        verify(view._askAfterRest, "a quick path")
        // Taken at once (no event has run since, so the rest can't have ended).
        verify(holds(view, "r1024"), "the second take's picture at once")
        tryVerify(() => view.pictureState === "ready" && String(front(view).source).indexOf("r1024") > 0, 5000,
                  "the second take shows")
        view.path = path3
        if (!view._askAfterRest)
            console.log("ZoomView: a stall (" + (Date.now() - t) + " ms) made the third path not a quick one")
        verify(holds(view, "n1024"), "the third take's picture at once")
        tryVerify(() => view.pictureState === "ready" && String(front(view).source).indexOf("n1024") > 0, 5000,
                  "the third take shows")
        wait(300)
        compare(requests(core).length, n + 1, "only the first path reached the core")
    }

    function test_quick_paths_over_uncached_takes_ask_for_the_first_and_the_last() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const asked = n0 => requests(core).slice(n0).reduce((l, c) => l.concat(c.args.items.map(i => i.path)), [])
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        view.path = path
        view.path = path2
        view.path = path3
        verify(view._askAfterRest)
        compare(view.pictureState, "pending", "the placeholder")
        tryVerify(() => asked(0).length === 2, 2000, "the last asked once rested")
        wait(300)
        compare(asked(0), [path, path3], "two in all")
        compare(requests(core).length, 2)
        // A held answer that is no picture changes nothing on a quick path: a real icon waits for
        // the rest like an unknown path.
        const icon = "projects/p/assets/img_dock/candidates/r_1/clip.mp4"
        const box = cover(800 * dpr)
        Thumbs.requestLarge(icon, box)
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === icon), 2000)
        compare(answer(core, icon, box, "", "icon"), 1)
        compare(Thumbs.heldLarge(icon, box).state, "icon")
        const other = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        other.path = path4
        other.path = icon
        verify(other._askAfterRest)
        compare(other.pictureState, "pending", "a held icon isn't taken at once")
        tryCompare(other, "pictureState", "icon", 2000)
    }

    // A quick path onto `file`, which the client holds at the view's box (answered with
    // `original`), zoomed in to 8 before the wait ends: the end of the wait asks no larger box.
    function heldZoomedDuringTheWait(file, name, original) {
        const core = fakeCore()
        const box = cover(800 * dpr)
        const asked = () => requests(core).filter(c => c.args.items.some(i => i.path === path2)).map(c => c.args.large_px)
        Thumbs.requestLarge(path2, box)
        tryVerify(() => openRequests(core).length > 0, 2000)
        const held = {state: "ready", sha256: sha, file: file}
        if (original)
            held.original = original
        core.answerThumbs({[path2]: held})
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        view.path = path
        view.path = path2
        verify(view._askAfterRest, "a quick path")
        // The client's picture is taken at once (no event has run since): a broken look-up fails
        // here, so the skip below is only ever a slow machine.
        verify(holds(view, name), name + ": the client's picture taken at once")
        tryVerify(() => view.pictureState === "ready" && front(view) !== null
                        && String(front(view).source).indexOf(name) > 0, 2000, name + " shows")
        if (!view._askAfterRest)
            skip("a stall: " + name + " showed after the wait, so the end of the wait can't be tested in this run")
        // 8 x full needs more than 4096 on screen.
        view.zoom = 8
        tryVerify(() => !view._askAfterRest, 2000, "the wait ended")
        wait(300)
        compare(view.largePx, box, name + ": the box it holds")
        verify(asked().every(px => px <= box), name + ": nothing larger asked: " + asked())
    }

    function test_a_held_named_original_zoomed_during_the_wait_asks_no_box_above_it() { // spec: APP-038, P4c-R14
        // A 1024 x 512 original whose answer names its size.
        heldZoomedDuringTheWait(png.o1024, "o1024", {w: 1024, h: 512})
    }

    function test_a_held_unnamed_original_zoomed_during_the_wait_asks_no_box_above_it() { // spec: APP-038, P4c-R14
        // A 600 x 400 render at box 1024 that names nothing: smaller than its box, so the original.
        heldZoomedDuringTheWait(png.p600, "p600", undefined)
    }

    function test_a_resize_while_a_path_waits_doesnt_push_the_ask_back() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const of = p => requests(core).filter(c => c.args.items.some(i => i.path === p))
        const view = createTemporaryObject(viewComponent, win.contentItem, {path: ""})
        view.path = path
        view.path = path2
        const t0 = Date.now()
        verify(view._askAfterRest, "the second path waits for the rest")
        // Five width changes 100 ms apart, the first at once. Nothing shows, so the size needed is
        // the view's long side: 2048 at each of these widths at scale 1, 1024 at the start.
        let askedAt = 0
        let widthThen = 0
        for (let i = 0; i < 5; ++i) {
            view.width = 1100 + 100 * i
            for (let k = 0; k < 5; ++k) {
                wait(20)
                if (!askedAt && !view._askAfterRest) {
                    askedAt = Date.now() - t0
                    widthThen = view.width
                }
            }
        }
        // Sampled on past the bound, so a late ask is measured rather than missed.
        while (!askedAt && Date.now() - t0 < 800) {
            wait(20)
            if (!view._askAfterRest) {
                askedAt = Date.now() - t0
                widthThen = view.width
            }
        }
        // Measured from the second path's set (the wait's start; its rest is 150 ms), sampled
        // every 20 ms: 500 ms leaves room for a busy machine, and a wait pushed back by each
        // change would ask at about 550 ms (the last change at 400 ms, then a whole rest).
        verify(askedAt > 0 && askedAt <= 500, "asked " + askedAt + " ms after the wait began")
        tryVerify(() => of(path2).length === 1, 2000, "the request went out")
        compare(of(path2)[0].args.large_px, cover(widthThen * dpr), "the size needed when it was asked")
        if (dpr === 1)
            compare(of(path2)[0].args.large_px, 2048, "not the 1024 of the width the wait began at")
    }
}
