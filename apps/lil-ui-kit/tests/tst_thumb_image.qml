// ThumbImage and the Thumbs singleton (APP-038; spec Appendix J "Thumbnails in the panels"): every
// picture is the PNG the core's thumbnail service names, asked for with `app/thumbs.request` in a
// frame's batch and, when the answer was pending, announced on the `thumbs` topic at its size; a
// file with no picture shows its media kind's icon, and one whose answer never comes falls back
// to the icon. FakeCore answers the requests (answerThumbs); the PNG is one of the spec tests'
// fixtures, so the image really loads.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    name: "ThumbImage"
    when: windowShown
    width: 400
    height: 400

    readonly property string sha: "c".repeat(64)
    readonly property url pngUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    // The PNG's absolute path, as the core's answer names its cached file.
    readonly property string pngFile: decodeURIComponent(pngUrl.toString().replace(/^file:\/\/\//, ""))
    readonly property string cranePath: "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png"

    A11yWalk { id: walk }

    // The thumbnails are shown here: the TestCase item itself isn't visible.
    Window {
        id: win
        visible: true
        width: 400
        height: 400
    }

    Component {
        id: fakeComponent
        FakeCore {}
    }

    Component {
        id: thumbComponent
        ThumbImage {
            width: 128
            height: 128
        }
    }

    function cleanup() {
        Thumbs.fallbackMs = 15000
        Thumbs.core = null
    }

    // A new FakeCore as Thumbs' core: the client starts empty.
    function fakeCore() {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        return core
    }

    function requests(core) {
        return core.calls.filter(c => c.kind === "appCall" && c.name === "app/thumbs.request")
    }

    function test_ready_shows_the_png() { // spec: APP-038
        const core = fakeCore()
        verify(core.subscribed.indexOf("thumbs") >= 0, "Thumbs follows the thumbs topic")
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        compare(thumb.thumbState, "pending")
        tryVerify(() => requests(core).length === 1)
        const args = requests(core)[0].args
        compare(args.items, [{path: cranePath}])
        compare(args.tier, 256)
        compare(args.scale, 1)
        verify(args.large_px === undefined)

        compare(core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}}), 1)
        compare(thumb.thumbState, "ready")
        compare(thumb.image.source.toString(), pngUrl.toString())
        verify(thumb.image.asynchronous)
        compare(thumb.image.sourceSize.width, 256)
        compare(thumb.image.sourceSize.height, 256)
        tryCompare(thumb.image, "status", Image.Ready)
        verify(thumb.image.visible)
        verify(!thumb.icon.visible)

        // Another ThumbImage of the same path and size is answered at once, with nothing asked.
        const again = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        compare(again.thumbState, "ready")
        // A large size is another thumbnail: asked for on its own.
        const large = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, largePx: 1024})
        compare(large.thumbState, "pending")
        tryVerify(() => requests(core).length === 2)
        const largeArgs = requests(core)[1].args
        compare(largeArgs.large_px, 1024)
        verify(largeArgs.tier === undefined)

        // A reset while the large batch is out (a new default workspace) cancels it, and every
        // thumbnail asks anew: one request a size.
        Thumbs.reset()
        verify(core.cancelled.indexOf(requests(core)[1].id) >= 0)
        compare(thumb.thumbState, "pending")
        compare(large.thumbState, "pending")
        tryVerify(() => requests(core).length === 4)
    }

    function test_pending_then_ready() { // spec: APP-038
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 160, scalePct: 150})
        tryVerify(() => requests(core).length === 1)
        compare(requests(core)[0].args.scale, 1.5)
        core.answerThumbs({[cranePath]: {state: "pending", sha256: sha}})
        compare(thumb.thumbState, "pending")
        verify(!thumb.image.visible)
        verify(!thumb.icon.visible)

        // An event of another size, or of another hash, doesn't answer it.
        core.emit("thumbs", "event", {kind: "ready", sha256: sha, renderer: "image@1", px: 160, file: pngFile})
        core.emit("thumbs", "event", {kind: "ready", sha256: "d".repeat(64), renderer: "image@1", px: 240,
                                      file: pngFile})
        compare(thumb.thumbState, "pending")

        // 160 px at 150 % is 240 px.
        core.emit("thumbs", "event", {kind: "ready", sha256: sha, renderer: "image@1", px: 240, file: pngFile})
        compare(thumb.thumbState, "ready")
        compare(thumb.image.source.toString(), pngUrl.toString())
        compare(thumb.image.sourceSize.width, 240)
        tryCompare(thumb.image, "status", Image.Ready)
    }

    function test_icon_shows_kind_icon() { // spec: APP-038
        const core = fakeCore()
        const path = "projects/sketchbook/assets/clip/v1.0.0/clip.mp4"
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: path, tier: 96, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[path]: {state: "icon", sha256: sha, media_kind: "video"}})
        compare(thumb.thumbState, "icon")
        verify(thumb.icon.visible)
        compare(thumb.icon.kind, "video")
        verify(!thumb.image.visible)
        compare(thumb.image.source.toString(), "")
    }

    function test_no_answer_falls_back_to_the_icon() { // spec: APP-038
        // The fallback is 15 s; this test's is shorter.
        Thumbs.fallbackMs = 300
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: "projects/p/assets/a/v1.0.0/never.webp",
                                                                 tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        compare(thumb.thumbState, "pending")
        tryCompare(thumb, "thumbState", "icon", 5000)
        verify(thumb.icon.visible)
        compare(thumb.icon.kind, "image", "the kind by the file's extension")
        // Its answer, late, changes nothing.
        core.answerThumbs({"projects/p/assets/a/v1.0.0/never.webp": {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "icon")
    }

    function test_a11y() { // spec: APP-156
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        let a = LilShim.accessibleOf(thumb)
        compare(a.role, Accessible.Graphic)
        compare(a.name, "Thumbnail of crane_b.png, loading")
        verify(!thumb.activeFocusOnTab, "not a tab stop: its tile or viewer holds the focus")
        compare(walk.report(thumb), [])

        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(LilShim.accessibleOf(thumb).name, "Thumbnail of crane_b.png")

        const clipPath = "projects/sketchbook/assets/clip/v1.0.0/clip.mp4"
        const clip = createTemporaryObject(thumbComponent, win.contentItem, {path: clipPath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 2)
        core.answerThumbs({[clipPath]: {state: "icon", sha256: sha, media_kind: "video"}})
        a = LilShim.accessibleOf(clip)
        compare(a.role, Accessible.Graphic)
        compare(a.name, "clip.mp4, Video")
        compare(walk.report(clip), [])
    }
}
