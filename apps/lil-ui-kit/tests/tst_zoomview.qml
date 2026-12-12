// ZoomView (APP-038, APP-141, APP-143, APP-156; P4c-R14, P4c-R27; Appendix J "Thumbnails in the
// panels"): one zoomable picture from the thumbnail service, through the real Thumbs singleton on a
// FakeCore. The PNGs the fake core names are made here, at the sizes a render of each box would have
// (a picture of 3000 x 2000: 1024 x 683 at 1024, 2048 x 1365 at 2048, itself at 4096), so the
// pictures really load and the view reads their size. Covered: fit and full, zoom about a point, the
// pan limits, the sizes asked (1024, 2048 and 4096 under Quality, the 512 tier under Speed), the
// 150 ms rest, a render smaller than its box, the smaller render kept while a larger one loads and
// while a changed file's new render loads, the icon state, the keys (and the keys it passes on),
// two views bound and unlinked, the overlay in picture coordinates, a hidden view, the accessibility
// walk.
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
    // with `state` ("icon", "pending"). Returns how many.
    function answer(core, p, px, file, state) {
        let n = 0
        for (const c of openRequests(core)) {
            const box = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
            if (box !== px || !(c.args.items || []).some(i => i.path === p))
                continue
            const st = state || "ready"
            const view = {path: p, sha256: sha, media_kind: "image", renderer: st === "icon" ? "icon@1" : "image@1",
                          state: st, px: box}
            if (st === "ready")
                view.file = file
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

    // ---- the sizes asked -------------------------------------------------------------------------

    function test_sizes_asked_are_1024_2048_4096_only() { // spec: APP-038, P4c-R14, P4c-R27
        const core = fakeCore()
        const view = readyView(core)
        compare(view.largePx, 1024, "the 800 px view: 1024")
        compare(requests(core)[0].args.large_px, 1024)
        // Zoom in step by step to the end and out again, answering every size as it is asked.
        const files = {1024: png.r1024, 2048: png.r2048, 4096: png.p3000}
        const seen = []
        const step = (factor) => {
            view.zoomAbout(400, 300, factor)
            wait(200)
            for (const c of openRequests(core))
                answer(core, path, c.args.large_px, files[c.args.large_px])
            seen.push(view.largePx)
        }
        for (let i = 0; i < 14; ++i)
            step(1.5)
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
        answer(speedCore, path2, Math.round(512 * args.scale), png.t512)
        tryCompare(slow, "pictureState", "ready", 5000)
        for (let i = 0; i < 10; ++i) {
            slow.zoomAbout(400, 300, 1.5)
            wait(200)
        }
        compare(ofSlow().length, 1, "nothing more asked")
        compare(slow.largePx, 0)
        // Full under Speed is one pixel of the 512-tier render.
        slow.showFull()
        near(slow.pictureRect.width, 512 / dpr, 1e-6, "full is the tier render's pixels")
    }

    function test_a_larger_size_waits_for_a_150_ms_rest() { // spec: APP-038, P4c-R14
        const core = fakeCore()
        const view = readyView(core)
        compare(requests(core).length, 1)
        // Zoomed past what 1024 covers, then on again before 150 ms: nothing is asked meanwhile.
        view.zoomAbout(400, 300, 1.6)
        wait(100)
        view.zoomAbout(400, 300, 1.1)
        wait(100)
        compare(requests(core).length, 1, "not while zooming")
        compare(view.largePx, 1024)
        tryVerify(() => requests(core).length === 2, 1000, "asked once it rested")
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
        const rect = view.pictureRect
        answer(core, path, 2048, png.r2048)
        // From the answer until the 2048 render shows, a render shows all along.
        tryVerify(() => {
            verify(front(view) !== null && view.pictureState === "ready", "a render shows while the 2048 one loads")
            return String(front(view).source).indexOf("r2048") > 0
        }, 5000, "the 2048 render shows")
        // The swap doesn't move the view.
        compare([view.centreX, view.centreY, view.zoom], was)
        compare([view.pictureRect.x, view.pictureRect.y, view.pictureRect.width, view.pictureRect.height],
                [rect.x, rect.y, rect.width, rect.height])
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

        // A PNG that can't be loaded is the icon too.
        const lost = createTemporaryObject(viewComponent, win.contentItem, {path: "projects/p/x.png"})
        tryVerify(() => openRequests(core).some(c => c.args.items[0].path === "projects/p/x.png"))
        answer(core, "projects/p/x.png", 1024, png.r1024.replace("r1024", "gone"))
        tryCompare(lost, "pictureState", "icon", 5000)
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
        c.follows = b
        c.zoom = 2
        verify(a.atFit && b.atFit, "c moves alone")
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
        view.zoom = 2
        view.visible = false
        compare(view.pictureState, "none")
        verify(view.children.filter(c => String(c).startsWith("QQuickImage")).every(i => String(i.source) === ""),
               "no image held")
        view.zoom = 3
        wait(300)
        compare(requests(core).length, 1, "nothing asked while hidden")
        // Shown again: from fit.
        view.visible = true
        tryCompare(view, "pictureState", "ready", 5000)
        verify(view.atFit)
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
    }
}
