// Copy, Copy reference and drag-out (APP-068, APP-069, APP-070; P4c-R19, P4c-R35; Appendix J
// "Clipboard and drag-out"): CopyOut over FakeCore's answers in the core's own shapes
// (CoreShapes.js), the real Exports (Lilith.Core) and the real Clipboard (Lilith.Shim). The sealed
// file is a fixture copied into a temporary workspace, the exports folder a temporary folder. The
// tests run on the offscreen platform, whose clipboard stays inside this process: nothing here sets
// or reads the system clipboard, and no drag runs (Clipboard.runDrags is false: the drag is built,
// its actions recorded, and the "left button down" answer is the tests' own).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "Clipboard"
    when: windowShown
    width: 200
    height: 100

    readonly property url pngUrl: Qt.resolvedUrl("../../../crates/lil-spec-tests/fixtures/sample-workspace/projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png")
    readonly property string pngFile: decodeURIComponent(pngUrl.toString().replace(/^file:\/\/\//, ""))
    readonly property string sha: "c".repeat(64)
    readonly property string refFormat: "application/x-lilith-ref"
    readonly property string pngFormat: "application/x-qt-windows-mime;value=\"PNG\""
    readonly property string bitmapFormat: "application/x-qt-image"
    readonly property string urlFormat: "text/uri-list"

    property string root
    property string exportsDir

    Window {
        id: win
        visible: true
        width: 400
        height: 300
    }

    Component {
        id: fakeComponent
        FakeCore {
            project: "p"
        }
    }

    Component {
        id: copyOutComponent
        CopyOut {}
    }

    Component {
        id: menuComponent
        AssetMenu {}
    }

    SignalSpy {
        id: saidSpy
        signalName: "said"
    }

    SignalSpy {
        id: copiedSpy
        target: Clipboard
        signalName: "copied"
    }

    SignalSpy {
        id: dragSpy
        target: Clipboard
        signalName: "dragEnded"
    }

    function init() {
        root = TestFiles.newDir("clipws")
        exportsDir = TestFiles.newDir("exports")
        Exports.dir = exportsDir
        Clipboard.runDrags = false
        Clipboard.testButtonDown = true
        saidSpy.clear()
        copiedSpy.clear()
        dragSpy.clear()
    }

    function cleanup() {
        saidSpy.target = null
        Exports.dir = ""
        Clipboard.testButtonDown = true
        Thumbs.core = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    // A FakeCore over the temporary workspace, Thumbs' core too.
    function makeCore() {
        const core = createTemporaryObject(fakeComponent, tc, {workspace: {id: "ws1", path: root}})
        Thumbs.core = core
        return core
    }

    function makeCopyOut(core) {
        const c = createTemporaryObject(copyOutComponent, tc, {core: core})
        saidSpy.target = c
        return c
    }

    // The sealed file `inside` of asset `id` at version 1.0.0, in the workspace: the PNG fixture,
    // or with `bytes` that many zero bytes.
    function seal(id, inside, bytes) {
        const dir = root + "/projects/p/assets/" + id + "/v1.0.0"
        verify(TestFiles.mkpath(dir))
        const file = dir + "/" + inside
        verify(bytes === undefined ? TestFiles.copy(pngFile, file) : TestFiles.writeSized(file, bytes), file)
        return file
    }

    function item(id, version) {
        return {ref: "lil://0123456789abcdef/p/" + id, project: "p", asset_id: id, type: "image",
                version: version === undefined ? "1.0.0" : version, thumb: "projects/p/assets/" + id + "/" + id + ".png"}
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    // The open `asset.get_version` call, answered with the file `inside` as its primary file.
    function answerVersion(core, id, inside) {
        let c = null
        tryVerify(() => (c = open(core, "asset.get_version")[0] || null) !== null, 3000, "asset.get_version is asked")
        compare(c.args, {project: "p", asset_id: id, version: "1.0.0"})
        core.respond(c.id, Shapes.sealedVersion("p", id, "1.0.0", [Shapes.versionFile("1.0.0", "notes.txt", "d".repeat(64), false),
                                                                     Shapes.versionFile("1.0.0", inside, sha, true)]))
        return c
    }

    function renderPath(id, inside) {
        return "projects/p/assets/" + id + "/v1.0.0/" + inside
    }

    function largeRequests(core) {
        return core.calls.filter(c => c.kind === "appCall" && c.name === "app/thumbs.request" && c.args.large_px === 4096)
    }

    function text(bytes) {
        const a = new Uint8Array(bytes)
        let s = ""
        for (let i = 0; i < a.length; ++i)
            s += String.fromCharCode(a[i])
        return decodeURIComponent(escape(s))
    }

    function said() {
        return saidSpy.signalArguments.map(a => a[0])
    }

    // A whole Copy of `inside`, the render answered with `render` ("ready", "icon") when one is
    // asked for.
    function copyThrough(core, out, id, inside, render) {
        out.copy(item(id))
        answerVersion(core, id, inside)
        if (render) {
            tryVerify(() => largeRequests(core).length > 0, 3000, "the 4096 render is asked for")
            const view = render === "ready" ? {state: "ready", sha256: sha, file: pngFile} : {state: "icon"}
            compare(core.answerThumbs({[renderPath(id, inside)]: view}), 1)
        }
        tryVerify(() => !out.busy, 5000, "the copy is done")
    }

    // ---- the formats --------------------------------------------------------------------------

    function test_formats_follow_the_recipe_data() {
        return [
            {tag: "png", inside: "a.png", render: "ready", formats: [refFormat, pngFormat, bitmapFormat, urlFormat]},
            {tag: "jpeg", inside: "a.jpg", render: "ready", formats: [refFormat, bitmapFormat, urlFormat]},
            {tag: "model", inside: "a.glb", render: "", formats: [refFormat, urlFormat]},
        ]
    }

    function test_formats_follow_the_recipe(data) { // spec: APP-068, APP-070
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", data.inside)
        copyThrough(core, out, "a1", data.inside, data.render)
        compare(said(), ["Copied."])
        compare(saidSpy.signalArguments[0][1], false, "not a warning")
        compare(Clipboard.formats().slice().sort(), data.formats.slice().sort())
        verify(Clipboard.formats().indexOf("text/plain") < 0, "no text")
        if (data.render === "")
            compare(largeRequests(core).length, 0, "no render for a file with no bitmap")

        // The ref payload: UTF-8 JSON, the sealed ref, its type and version, the thumbnail
        // workspace-relative.
        const refs = JSON.parse(text(Clipboard.clipboardBytes(refFormat)))
        compare(refs, {refs: [{ref: "lil://0123456789abcdef/p/a1@1.0.0#sha256=" + "e".repeat(64), type: "image",
                               version: "1.0.0", thumb: "projects/p/assets/a1/a1.png"}]})
    }

    function test_the_png_bytes_are_the_file_s() { // spec: APP-068
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", "a.png")
        copyThrough(core, out, "a1", "a.png", "ready")
        const bytes = new Uint8Array(Clipboard.clipboardBytes(pngFormat))
        compare(bytes.length, TestFiles.size(pngFile))
        compare(Array.from(bytes.slice(0, 8)), [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
    }

    // ---- the URL is made only when it is asked for --------------------------------------------

    function test_the_file_url_is_made_when_asked() { // spec: APP-070
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", "a.png")
        copyThrough(core, out, "a1", "a.png", "ready")
        compare(TestFiles.size(exportsDir + "/" + sha + "/a.png"), 0, "copy made no export")

        const uri = text(Clipboard.clipboardBytes(urlFormat)).trim()
        const exported = exportsDir + "/" + sha + "/a.png"
        compare(TestFiles.size(exported), TestFiles.size(pngFile))
        verify(uri.indexOf("file:///") === 0, uri)
        compare(decodeURIComponent(uri.replace(/^file:\/\/\//, "")).toLowerCase(), exported.toLowerCase())

        // A second ask reuses the entry: a mark put in it (the same length) stays.
        verify(TestFiles.writeSized(exported, TestFiles.size(pngFile)))
        const marked = TestFiles.readBase64(exported)
        const again = text(Clipboard.clipboardBytes(urlFormat)).trim()
        compare(again, uri)
        compare(TestFiles.readBase64(exported), marked, "not copied again")
    }

    // ---- the large render ---------------------------------------------------------------------

    function test_copy_waits_for_the_large_render() { // spec: APP-068, P4c-R35
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", "a.jpg")
        out.copy(item("a1"))
        verify(out.busy)
        answerVersion(core, "a1", "a.jpg")
        tryVerify(() => largeRequests(core).length === 1, 3000, "the 4096 render is asked for")
        compare(largeRequests(core)[0].args.items, [{path: renderPath("a1", "a.jpg")}])
        wait(100)
        compare(copiedSpy.count, 0, "nothing placed while the render is out")
        verify(out.busy)
        compare(core.answerThumbs({[renderPath("a1", "a.jpg")]: {state: "ready", sha256: sha, file: pngFile}}), 1)
        tryVerify(() => !out.busy, 5000)
        compare(copiedSpy.count, 1)
        verify(Clipboard.formats().indexOf(bitmapFormat) >= 0, "the render is the bitmap")
        compare(said(), ["Copied."])
    }

    function test_an_icon_answer_offers_no_bitmap() { // spec: APP-068, P4c-R35
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", "a.jpg")
        copyThrough(core, out, "a1", "a.jpg", "icon")
        compare(said(), ["Copied."])
        compare(Clipboard.formats().slice().sort(), [refFormat, urlFormat].sort())
    }

    // ---- drag ---------------------------------------------------------------------------------

    function test_drag_actions_are_copy_only() { // spec: APP-069, APP-070
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", "a.png")
        out.drag(item("a1"), win.contentItem, pngFile)
        answerVersion(core, "a1", "a.png")
        tryVerify(() => !out.busy, 5000)
        compare(dragSpy.count, 1)
        compare(Clipboard.lastDragActions(), Qt.CopyAction, "the actions offered: Copy only")
        compare(Clipboard.lastDragDefaultAction(), Qt.CopyAction, "the default action: Copy")
        compare(said(), [], "a drag that ends says nothing")
        // A drag doesn't wait for a render: the one not ready at once gives no bitmap.
        verify(Clipboard.formats().indexOf(bitmapFormat) < 0)
        verify(Clipboard.formats().indexOf(pngFormat) >= 0)
    }

    function test_a_large_drag_with_the_button_up_asks_again() { // spec: APP-070, P4c-R19
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("big", "a.glb", 65 * 1024 * 1024)
        Clipboard.testButtonDown = false
        out.drag(item("big"), win.contentItem, "")
        answerVersion(core, "big", "a.glb")
        tryVerify(() => !out.busy, 10000)
        compare(dragSpy.count, 1)
        compare(dragSpy.signalArguments[0][0], 0, "no drag ran")
        compare(Clipboard.lastDragActions(), 0)
        compare(said(), ["The file is ready. Drag it again."])
        compare(TestFiles.size(exportsDir + "/" + sha + "/a.glb"), 65 * 1024 * 1024, "copied at once")

        // A small file with the button up: no drag, nothing said.
        saidSpy.clear()
        seal("a1", "a.png")
        out.drag(item("a1"), win.contentItem, "")
        answerVersion(core, "a1", "a.png")
        tryVerify(() => !out.busy, 5000)
        compare(said(), [])
    }

    // ---- Copy reference -----------------------------------------------------------------------

    function test_copy_reference_is_text() { // spec: APP-069
        const core = makeCore()
        const out = makeCopyOut(core)
        out.copyReference(["lil://0123456789abcdef/p/a1"])
        compare(said(), ["Copied the reference."])
        compare(Clipboard.formats(), ["text/plain"])
        for (const f of [refFormat, pngFormat, bitmapFormat, urlFormat])
            verify(Clipboard.formats().indexOf(f) < 0, f)
        compare(text(Clipboard.clipboardBytes("text/plain")), "lil://0123456789abcdef/p/a1")

        out.copyReference(["lil://0123456789abcdef/p/a1", "lil://0123456789abcdef/p/a2"])
        compare(said()[1], "Copied 2 references.")
        compare(text(Clipboard.clipboardBytes("text/plain")), "lil://0123456789abcdef/p/a1\nlil://0123456789abcdef/p/a2")
        compare(core.calls.length, 0, "no core call")
    }

    // ---- reasons ------------------------------------------------------------------------------

    function test_disabled_with_reasons() { // spec: APP-068
        const core = makeCore()
        const out = makeCopyOut(core)
        // Nothing sealed, and no exports folder: their words, and no core call.
        out.copy(item("a1", ""))
        compare(said(), ["Nothing is signed off yet."])
        compare(saidSpy.signalArguments[0][1], true, "a warning")
        Exports.dir = ""
        out.copy(item("a1"))
        compare(said()[1], "Copy isn't available in this run.")
        compare(core.calls.length, 0)
        verify(!out.busy)

        // The menu: off with the reason under it, as its accessible description.
        const row = (id, approved) => Shapes.listRow(Shapes.assetSummary("p", id, {approved_version: approved}))
        const menu = createTemporaryObject(menuComponent, win.contentItem, {core: core})
        menu.refs = ["r1"]
        menu.rows = [row("a1", null)]
        menu.popup(win.contentItem, 0, 0)
        tryVerify(() => menu.opened, 2000)
        const copy = menu.copyItem
        verify(!copy.enabled)
        compare(copy.reason, "Nothing is signed off yet.")
        compare(copy.Accessible.description, "Nothing is signed off yet.")
        const line = find(copy, "menuItemReason")
        verify(line && line.visible && line.text === "Nothing is signed off yet.", "the reason shows under the text")
        verify(Qt.colorEqual(line.color, Theme.textMuted))
        verify(copy.height > menu.openInReviewItem.height, "the item makes room for it")
        verify(menu.copyReferenceItem.enabled, "Copy reference works with nothing sealed")
        compare(menu.copyReferenceItem.Accessible.description, "")

        menu.refs = ["r1", "r2"]
        menu.rows = [row("a1", "1.0.0"), row("a2", "1.0.0")]
        verify(!copy.enabled)
        compare(copy.reason, "Copy works on one asset at a time.")
        compare(copy.Accessible.description, "Copy works on one asset at a time.")

        menu.refs = ["r1"]
        menu.rows = [row("a1", "1.0.0")]
        verify(copy.enabled)
        compare(copy.Accessible.description, "", "no reason while it is on")
        verify(!find(copy, "menuItemReason").visible)
        menu.close()
    }

    function find(item, name) {
        if (!item)
            return null
        if (item.objectName === name)
            return item
        const kids = item.children || []
        for (let i = 0; i < kids.length; ++i) {
            const f = find(kids[i], name)
            if (f)
                return f
        }
        if (item.contentItem && item.contentItem !== item && kids.indexOf(item.contentItem) < 0)
            return find(item.contentItem, name)
        return null
    }

    function test_a_core_refusal_and_no_primary_file() { // spec: APP-068
        const core = makeCore()
        const out = makeCopyOut(core)
        out.copy(item("a1"))
        tryVerify(() => open(core, "asset.get_version").length === 1, 3000)
        // asset_read_tools.rs get_version's refusal for a version the asset doesn't have.
        const words = "`a1` has no version 1.0.0; asset.get lists its versions."
        core.respond(open(core, "asset.get_version")[0].id, Shapes.refusal("asset.unknown", words))
        compare(said(), [Core.shownText(words, 300)])
        verify(!out.busy)

        out.copy(item("a1"))
        tryVerify(() => open(core, "asset.get_version").length === 1, 3000)
        core.respond(open(core, "asset.get_version")[0].id,
                     Shapes.sealedVersion("p", "a1", "1.0.0", [Shapes.versionFile("1.0.0", "a.png", sha, false)]))
        compare(said()[1], "This version has no file to copy.")

        // A file gone from the workspace: Exports' words.
        out.copy(item("a1"))
        answerVersion(core, "a1", "a.glb")
        tryVerify(() => !out.busy, 5000)
        compare(said()[2], "This file is missing from the workspace.")
        compare(copiedSpy.count, 0)
    }

    // ---- one at a time ------------------------------------------------------------------------

    function test_a_newer_copy_replaces_an_older_one() { // spec: APP-068
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", "a.glb", 10)
        seal("a2", "a.glb", 10)
        out.copy(item("a1"))
        tryVerify(() => open(core, "asset.get_version").length === 1, 3000)
        const first = open(core, "asset.get_version")[0]
        out.copy(item("a2"))
        verify(core.cancelled.indexOf(first.id) >= 0, "the older call is dropped")
        answerVersion(core, "a2", "a.glb")
        tryVerify(() => !out.busy, 5000)
        compare(said(), ["Copied."])
        verify(JSON.parse(text(Clipboard.clipboardBytes(refFormat))).refs[0].ref.indexOf("/p/a2@") > 0, "the newer one's")
    }

    function test_an_answer_after_a_workspace_change_sets_nothing() { // spec: APP-068
        const core = makeCore()
        const out = makeCopyOut(core)
        seal("a1", "a.jpg")
        out.copy(item("a1"))
        answerVersion(core, "a1", "a.jpg")
        tryVerify(() => largeRequests(core).length === 1, 3000)
        const serial = Clipboard.serial
        core.workspace = {id: "ws2", path: root}
        verify(!out.busy, "dropped with the workspace")
        compare(core.answerThumbs({[renderPath("a1", "a.jpg")]: {state: "ready", sha256: sha, file: pngFile}}), 1)
        wait(200)
        compare(Clipboard.serial, serial, "nothing placed")
        compare(copiedSpy.count, 0)
        compare(said(), [])

        // The connection lost while the version is read: the answer sets nothing either.
        core.workspace = {id: "ws1", path: root}
        out.copy(item("a1"))
        tryVerify(() => open(core, "asset.get_version").length === 1, 3000)
        const c = open(core, "asset.get_version")[0]
        core.connection = "connecting"
        verify(!out.busy)
        core.connection = "ready"
        core.respond(c.id, Shapes.sealedVersion("p", "a1", "1.0.0", [Shapes.versionFile("1.0.0", "a.jpg", sha, true)]))
        wait(200)
        compare(largeRequests(core).length, 1, "nothing more asked")
        compare(said(), [])
    }

    function test_bytes_that_aren_t_a_png_are_refused_whole() { // spec: APP-068, P4c-R35
        const core = makeCore()
        const out = makeCopyOut(core)
        const before = Clipboard.formats()
        seal("a1", "a.png", 100)
        copyThrough(core, out, "a1", "a.png", "icon")
        compare(copiedSpy.count, 1)
        compare(copiedSpy.signalArguments[0][0], false, "refused")
        compare(said(), ["The copy didn't work."])
        compare(saidSpy.signalArguments[0][1], true)
        compare(Clipboard.formats(), before, "nothing built")
    }
}
