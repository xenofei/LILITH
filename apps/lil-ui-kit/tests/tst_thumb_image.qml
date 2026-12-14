// ThumbImage and the Thumbs singleton (APP-038; spec Appendix J "Thumbnails in the panels"): every
// picture is the PNG the core's thumbnail service names, asked for with `app/thumbs.request` in a
// frame's batch and, when the answer was pending, announced on the `thumbs` topic at its size; a
// file with no picture shows its media kind's icon, and one whose answer never comes falls back
// to the icon. An event heard before its `pending` answer still answers it; a ThumbImage fed its
// `thumb` (a grid's tile) asks for nothing; the shell forgets every thumbnail on a new workspace.
// FakeCore answers the requests (answerThumbs); the PNG is one of the spec tests' fixtures, so the
// image really loads.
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

    Component {
        id: shellComponent
        ShellWindow { core: FakeCore {} }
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

    function test_an_event_before_its_pending_answer_answers_it() { // spec: APP-038
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        // The core published the job's event before the request answered `pending` (a stale hash).
        core.emit("thumbs", "event", {kind: "ready", sha256: sha, renderer: "image@1", px: 256, file: pngFile})
        compare(thumb.thumbState, "pending")
        core.answerThumbs({[cranePath]: {state: "pending", sha256: sha}})
        compare(thumb.thumbState, "ready")
        compare(thumb.image.source.toString(), pngUrl.toString())
        tryCompare(thumb.image, "status", Image.Ready)
    }

    // ThumbImage's Connections to Thumbs.
    function thumbsLink(thumb) {
        for (let i = 0; i < thumb.resources.length; ++i) {
            if (thumb.resources[i].target === Thumbs)
                return thumb.resources[i]
        }
        return null
    }

    function test_a_fed_thumb_shows_its_thumb_and_asks_for_nothing() { // spec: APP-038
        // A grid's tile: the model's `thumb` role says what to show.
        const core = fakeCore()
        const fed = createTemporaryObject(thumbComponent, win.contentItem,
                                          {path: cranePath, tier: 256, scalePct: 100,
                                           thumb: {state: "pending", url: "", px: 0, mediaKind: "image"}})
        compare(fed.thumbState, "pending")
        verify(!fed.image.visible)
        verify(!fed.icon.visible)
        verify(!thumbsLink(fed).enabled, "it doesn't follow Thumbs.changed")
        wait(100)
        compare(requests(core).length, 0, "it asks Thumbs for nothing")

        // A single picture of the same path asks, and is answered; the tile shows its own state.
        const single = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        verify(thumbsLink(single).enabled)
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(single.thumbState, "ready")
        compare(fed.thumbState, "pending")

        fed.thumb = {state: "ready", url: pngUrl.toString(), px: 256, mediaKind: "image"}
        compare(fed.thumbState, "ready")
        compare(fed.image.source.toString(), pngUrl.toString())
        compare(fed.image.sourceSize.width, 256)
        tryCompare(fed.image, "status", Image.Ready)
        verify(fed.image.visible)
        verify(!fed.icon.visible)

        fed.thumb = {state: "icon", url: "", px: 0, mediaKind: "video"}
        compare(fed.thumbState, "icon")
        verify(fed.icon.visible)
        compare(fed.icon.kind, "video")
        verify(!fed.image.visible)
        wait(100)
        compare(requests(core).length, 1, "still nothing asked for the tile")

        // Unfed, it asks for itself again.
        fed.thumb = undefined
        verify(thumbsLink(fed).enabled)
        compare(fed.thumbState, "ready")
    }

    function test_a_null_thumb_asks_for_itself() { // spec: APP-038
        // A JSON-backed role gives null for a missing field: the item is then unfed.
        failOnWarning(/TypeError|ThumbImage/)
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem,
                                            {path: cranePath, tier: 256, scalePct: 100, thumb: null})
        compare(thumb.thumbState, "pending")
        verify(!thumb.image.visible)
        verify(!thumb.icon.visible)
        verify(thumbsLink(thumb).enabled)
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "ready")
        tryCompare(thumb.image, "status", Image.Ready)
    }

    function test_a_new_workspace_forgets_every_thumbnail() { // spec: APP-038
        // P4c-R31, in the shell: a new session workspace, and a new default workspace.
        const shell = createTemporaryObject(shellComponent, tc)
        const core = shell.core
        verify(Thumbs.core === core, "the shell sets Thumbs.core")
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "ready")

        core.workspace = {id: "ws2", path: "D:/art/quay"}
        compare(thumb.thumbState, "pending")
        tryVerify(() => requests(core).length === 2)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "ready")

        // Another client moved the default: the core serves it from now on.
        core.emit("workspace", "event", {kind: "default_changed", id: "ws3", path: "D:/art/harbour"})
        compare(thumb.thumbState, "pending")
        tryVerify(() => requests(core).length === 3)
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
        // The icon is provisional: its answer, late, still shows the picture.
        core.answerThumbs({"projects/p/assets/a/v1.0.0/never.webp": {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "ready")
    }

    function test_the_fallback_icon_is_provisional() { // spec: APP-038
        Thumbs.fallbackMs = 300
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "pending", sha256: sha}})
        tryCompare(thumb, "thumbState", "icon", 5000)
        // The render ends after the fallback (a long queue of jobs in the core).
        core.emit("thumbs", "event", {kind: "ready", sha256: sha, renderer: "image@1", px: 256, file: pngFile})
        compare(thumb.thumbState, "ready")
        tryCompare(thumb.image, "status", Image.Ready)

        // A thumbnail never answered falls back too, and a resync asks for it again; it keeps its
        // icon meanwhile.
        const path = "projects/p/assets/a/v1.0.0/never.webp"
        const other = createTemporaryObject(thumbComponent, win.contentItem, {path: path, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 2)
        tryCompare(other, "thumbState", "icon", 5000)
        core.emit("thumbs", "resync_required", null)
        tryVerify(() => requests(core).length === 3)
        compare(requests(core)[2].args.items, [{path: path}])
        compare(other.thumbState, "icon")
    }

    // ---- the map: seven keys in every state (Task 32) --------------------------------------------

    readonly property var mapKeys: ["late", "mediaKind", "originalHeight", "originalWidth", "px", "state", "url"]

    function keysOf(m) {
        return Object.keys(m).sort()
    }

    function test_the_map_has_seven_keys_in_every_state() { // spec: APP-038
        Thumbs.fallbackMs = 300
        const core = fakeCore()
        const big = "projects/p/assets/a/v1.0.0/big.png"
        const clip = "projects/p/assets/a/v1.0.0/clip.mp4"
        const never = "projects/p/assets/a/v1.0.0/never.png"
        // Pending.
        const pending = Thumbs.requestLarge(big, 1024)
        compare(keysOf(pending), mapKeys)
        compare([pending.state, pending.originalWidth, pending.originalHeight, pending.late], ["pending", 0, 0, false])
        Thumbs.request(clip, 96, 100)
        Thumbs.requestLarge(never, 2048)
        tryVerify(() => requests(core).length === 3, 2000, "three sizes, three requests")
        // Ready, a large answer naming the original; a tier answer of the same file names none.
        core.answerThumbs({[big]: {state: "ready", sha256: sha, file: pngFile, original: {w: 3000, h: 1500}}})
        const ready = Thumbs.requestLarge(big, 1024)
        compare(keysOf(ready), mapKeys)
        compare([ready.state, ready.url, ready.px, ready.mediaKind, ready.originalWidth, ready.originalHeight, ready.late],
                ["ready", pngUrl.toString(), 1024, "image", 3000, 1500, false])
        // A real icon: not late.
        core.answerThumbs({[clip]: {state: "icon", sha256: sha, media_kind: "video"}})
        const icon = Thumbs.request(clip, 96, 100)
        compare(keysOf(icon), mapKeys)
        compare([icon.state, icon.mediaKind, icon.originalWidth, icon.late], ["icon", "video", 0, false])
        // Late: the fallback icon, until an answer settles it.
        tryVerify(() => Thumbs.heldLarge(never, 2048).late === true, 5000, "late at the fallback")
        const late = Thumbs.heldLarge(never, 2048)
        compare(keysOf(late), mapKeys)
        compare([late.state, late.mediaKind, late.originalWidth, late.late], ["icon", "image", 0, true])
        core.answerThumbs({[never]: {state: "ready", sha256: sha, file: pngFile, original: {w: 4000, h: 2000}}})
        const settled = Thumbs.heldLarge(never, 2048)
        compare([settled.state, settled.originalWidth, settled.originalHeight, settled.late], ["ready", 4000, 2000, false])
        // A ThumbImage's own default map has the seven keys too.
        const empty = createTemporaryObject(thumbComponent, win.contentItem, {path: "", tier: 96, scalePct: 100})
        compare(keysOf(empty._thumb), mapKeys)
    }

    function test_a_look_up_asks_nothing() { // spec: APP-038
        const core = fakeCore()
        const path = "projects/p/assets/a/v1.0.0/unseen.png"
        for (const held of [Thumbs.held(path, 256, 100), Thumbs.heldLarge(path, 1024), Thumbs.heldLarge(path, 4096)]) {
            compare(keysOf(held), mapKeys)
            compare([held.state, held.url, held.px, held.mediaKind, held.originalWidth, held.originalHeight, held.late],
                    ["none", "", 0, "", 0, 0, false])
        }
        wait(100)
        compare(requests(core).length, 0, "a look-up never reaches the core")
        // And it doesn't make the key: it is still asked once, when it is wanted.
        compare(Thumbs.request(path, 256, 100).state, "pending")
        tryVerify(() => requests(core).length === 1)
        compare(Thumbs.held(path, 256, 100).state, "pending", "a look-up of a key out")
        wait(100)
        compare(requests(core).length, 1, "nothing more asked")
    }

    function test_a_key_queued_while_disconnected_waits_for_the_connection() { // spec: APP-038
        Thumbs.fallbackMs = 300
        const core = fakeCore()
        core.connection = "connecting"
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        wait(600)
        compare(requests(core).length, 0)
        compare(thumb.thumbState, "pending", "never asked, so it doesn't fall back")
        core.connection = "ready"
        tryVerify(() => requests(core).length === 1)
        compare(thumb.thumbState, "pending")
        // The fallback counts from the send.
        tryCompare(thumb, "thumbState", "icon", 5000)
    }

    function test_a_resync_asks_again_for_what_is_pending() { // spec: APP-038
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "pending", sha256: sha}})
        core.emit("thumbs", "resync_required", null)
        tryVerify(() => requests(core).length === 2)
        compare(requests(core)[1].args.items, [{path: cranePath}])
        core.emit("thumbs", "snapshot", {})
        tryVerify(() => requests(core).length === 3)
        // A reconnect asks again too.
        core.connection = "connecting"
        core.connection = "ready"
        tryVerify(() => requests(core).length === 4)
        compare(thumb.thumbState, "pending")
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "ready")
    }

    function test_a_live_thumb_image_asks_again_when_its_key_changes() { // spec: APP-038
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "ready")

        thumb.tier = 160
        compare(thumb.thumbState, "pending")
        tryVerify(() => requests(core).length === 2)
        compare(requests(core)[1].args.tier, 160)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.image.sourceSize.width, 160)

        thumb.scalePct = 200
        tryVerify(() => requests(core).length === 3)
        compare(requests(core)[2].args.scale, 2)

        thumb.largePx = 1024
        tryVerify(() => requests(core).length === 4)
        compare(requests(core)[3].args.large_px, 1024)

        const other = "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_a.png"
        thumb.path = other
        tryVerify(() => requests(core).length === 5)
        compare(requests(core)[4].args.items, [{path: other}])
        compare(thumb.thumbState, "pending")
    }

    function test_forget_asks_again() { // spec: APP-038
        // The file was rewritten in place: its owner forgets the thumbnails of its path.
        const core = fakeCore()
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: pngFile}})
        compare(thumb.thumbState, "ready")
        Thumbs.forget(cranePath)
        compare(thumb.thumbState, "pending")
        tryVerify(() => requests(core).length === 2)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: "d".repeat(64), file: pngFile}})
        compare(thumb.thumbState, "ready")
    }

    // Branch audit N-1: a ready thumbnail whose cached PNG has gone (the cache's clean-up removed
    // it) is forgotten and asked for again, once; a second failure for the same path shows the icon.
    function test_a_gone_cached_file_is_asked_for_again_once() { // spec: APP-038
        const core = fakeCore()
        const goneFile = pngFile.replace(/crane_b\.png$/, "crane_gone.png")
        const goneUrl = pngUrl.toString().replace(/crane_b\.png$/, "crane_gone.png")
        const thumb = createTemporaryObject(thumbComponent, win.contentItem, {path: cranePath, tier: 256, scalePct: 100})
        tryVerify(() => requests(core).length === 1)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: goneFile}})
        tryVerify(() => requests(core).length === 2, 5000, "asked again after the first failure")
        compare(thumb.thumbState, "pending")
        verify(!thumb.icon.visible)
        core.answerThumbs({[cranePath]: {state: "ready", sha256: sha, file: goneFile}})
        compare(thumb.thumbState, "ready")
        tryCompare(thumb.image, "status", Image.Error)
        verify(thumb.icon.visible, "the icon after the second failure")
        wait(200)
        compare(requests(core).length, 2, "not asked a third time")

        // Healed, a later loss of the same path is asked again once more (the review's L-1).
        const again = "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_c.png"
        const asks = () => requests(core).filter(c => c.args.items.some(i => i.path === again)).length
        const healed = createTemporaryObject(thumbComponent, win.contentItem, {path: again, tier: 256, scalePct: 100})
        tryVerify(() => asks() === 1)
        core.answerThumbs({[again]: {state: "ready", sha256: sha, file: goneFile}})
        tryVerify(() => asks() === 2, 5000, "asked again after the first loss")
        core.answerThumbs({[again]: {state: "ready", sha256: sha, file: pngFile}})
        tryCompare(healed.image, "status", Image.Ready, 5000)
        Thumbs.forget(again)
        tryVerify(() => asks() === 3, 2000, "asked for the changed file")
        core.answerThumbs({[again]: {state: "ready", sha256: sha, file: goneFile}})
        tryVerify(() => asks() === 4, 5000, "a second loss is asked again once")
        verify(!healed.icon.visible)

        // A grid's tile (fed its thumb) forgets its path the same way: its model asks again.
        const other = "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_a.png"
        compare(Thumbs.request(other, 256, 100).state, "pending")
        const fed = createTemporaryObject(thumbComponent, win.contentItem,
                                          {path: other, tier: 256, scalePct: 100,
                                           thumb: {state: "ready", url: goneUrl, px: 256, mediaKind: "image"}})
        tryCompare(fed.image, "status", Image.Error)
        tryVerify(() => Thumbs.held(other, 256, 100).state === "none", 2000, "the path is forgotten")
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
