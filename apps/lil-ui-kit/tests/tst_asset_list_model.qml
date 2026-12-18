// AssetListModel (APP-157): a browser source's rows from `assets.query` (or `inbox.list`), paged
// through the cursor, kept live from `workspace` events by P4c-R15: a trashed asset goes at once,
// a changed one is read again with `asset.get`, a reload (rate-limited) keeps the selected ref
// listed, and `stale` says when the rows shown may be out of date.
import QtQuick
import QtQml.Models
import QtTest
import Lilith.Core
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "AssetListModel"

    Component {
        id: fakeComponent
        FakeCore {}
    }

    Component {
        id: modelComponent
        AssetListModel {}
    }

    // Every role a grid tile or an Inbox row reads, by name.
    Component {
        id: viewComponent
        Instantiator {
            delegate: QtObject {
                required property string ref
                required property string project
                required property string asset_id
                required property string type
                required property string status
                required property string approved_version
                required property real runs_waiting
                required property bool working_doc
                required property bool external
                required property bool needs_repair
                required property string repair_kind
                required property var tags
                required property real rating
                required property string label
                required property real open_notes
                required property bool deprecated
                required property string last_change_by
                required property string display_path
                required property string media_kind
                required property var thumb
                required property bool untrusted
                required property string name
                required property real size
                required property string detected_utc
                required property string inbox_state
                required property string refused
                required property string kept_as
                required property string metadata
                required property bool stale
            }
        }
    }

    Component {
        id: spyComponent
        SignalSpy {}
    }

    // The recipe for keeping a view's place across a reload (one model reset): save `contentY`
    // when the reset is about to happen, and put it back once it has, with `Qt.callLater`. Set
    // in `onModelReset` itself (even after `forceLayout()`), the view's own handling of the reset
    // puts it back to 0.
    Component {
        id: listViewComponent
        ListView {
            id: listView
            width: 200
            height: 400
            property real savedY: 0
            delegate: Item {
                width: 200
                height: 20
            }
            Connections {
                target: listView.model
                function onModelAboutToBeReset() { listView.savedY = listView.contentY }
                function onModelReset() { Qt.callLater(() => listView.contentY = listView.savedY) }
            }
        }
    }

    Component {
        id: gridViewComponent
        GridView {
            id: gridView
            width: 200
            height: 400
            cellWidth: 50
            cellHeight: 20
            property real savedY: 0
            delegate: Item {
                width: 50
                height: 20
            }
            Connections {
                target: gridView.model
                function onModelAboutToBeReset() { gridView.savedY = gridView.contentY }
                function onModelReset() { Qt.callLater(() => gridView.contentY = gridView.savedY) }
            }
        }
    }

    function cleanup() {
        Thumbs.core = null
    }

    function spy(target, signalName) {
        return createTemporaryObject(spyComponent, tc, {target: target, signalName: signalName})
    }

    // `n` assets of project `p`, a0 first, in the order the core lists them.
    function assets(n) {
        const list = []
        for (let i = 0; i < n; ++i)
            list.push(Shapes.assetSummary("p", "a" + i))
        return list
    }

    // The open call `i` answered as the core would over `all`.
    function answer(core, i, all) {
        core.respond(core.calls[i].id, core.assetsQueryAnswer(core.calls[i].args, all))
    }

    // The pages asked of `core` (`assets.query` but the facets' reads, which ask `limit: 1`).
    function pages(core) {
        return core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1)
    }

    // The page `p` (from pages()) answered as the core would over `all`.
    function answerPage(core, p, all) {
        core.respond(p.id, core.assetsQueryAnswer(p.args, all))
    }

    // The `asset.get` calls asked of `core`.
    function gets(core) {
        return core.calls.filter(c => c.name === "asset.get")
    }

    // The display paths `thumbsCore` was asked thumbnails of, sorted.
    function thumbPaths(thumbsCore) {
        const paths = []
        for (const c of thumbsCore.calls) {
            if (c.kind === "appCall" && c.name === "app/thumbs.request")
                for (const item of c.args.items)
                    paths.push(item.path)
        }
        return paths.sort()
    }

    function changed(project, id, change) {
        return {kind: "asset_changed", project: project, asset_id: id, change: change}
    }

    // The fake and a model of `project:p` on it, its first page in.
    function loaded(all) {
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p"})
        tryVerify(() => core.calls.length === 1)
        answer(core, 0, all)
        verify(model.loaded)
        return {core: core, model: model}
    }

    // Each ref listed once.
    function verifyOnce(model) {
        const seen = {}
        for (let i = 0; i < model.rowCount(); ++i) {
            const r = model.get(i).ref
            verify(!(r in seen), "listed twice: " + r)
            seen[r] = true
        }
    }

    function test_roles() {
        const thumbsCore = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = thumbsCore
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p",
                                                                filtersJson: JSON.stringify({status: "approved"})})
        tryVerify(() => core.calls.length === 1)
        compare(core.subscribed, ["workspace"], "the workspace topic, never a project: one (P4c-R15)")
        compare(core.calls[0].name, "assets.query")
        compare(core.calls[0].args, {status: "approved", project: "p", deprecated: "hide", limit: 200, facets: true})
        verify(!model.loaded)

        const full = Shapes.assetSummary("p", "hero", {
            type: "image", status: "approved", approved_version: "1.2.0", runs_waiting: 3, working_doc: true,
            external: true, needs_repair: true, stale: true, repair: {kind: "moved"}, tags: ["cat", "night"],
            rating: 4, label: "red", last_change: {to: "approved", by: "agent", utc: "2026-12-01T00:00:00Z"},
            display: {path: "projects/p/assets/hero/hero.mp4", sha256: "c".repeat(64), media_kind: "video"}})
        const old = Shapes.assetSummary("p", "old", {status: "deprecated", display: null})
        core.respond(core.calls[0].id, core.assetsQueryAnswer({project: "p", facets: true}, [full, old]))
        verify(model.loaded)
        verify(!model.stale)
        compare(model.rowCount(), 2)
        compare(model.total, 2)
        const facets = JSON.parse(model.facetsJson)
        compare(facets.status, [{value: "approved", count: 1}, {value: "deprecated", count: 1}])
        compare(facets.tags_more, false)

        const view = createTemporaryObject(viewComponent, tc, {model: model})
        compare(view.count, 2)
        const t = view.objectAt(0)
        compare(t.ref, "lil://0123456789abcdef/p/hero")
        compare(t.project, "p")
        compare(t.asset_id, "hero")
        compare(t.type, "image")
        compare(t.status, "approved")
        compare(t.approved_version, "1.2.0")
        compare(t.runs_waiting, 3)
        verify(t.working_doc)
        verify(t.external)
        verify(t.needs_repair)
        verify(t.stale, "the index's derived flag (CORE-048)")
        compare(t.repair_kind, "moved")
        compare(t.tags, ["cat", "night"])
        compare(t.rating, 4)
        compare(t.label, "red")
        compare(t.open_notes, 0, "0 until the core gives it")
        verify(!t.deprecated)
        compare(t.last_change_by, "agent")
        compare(t.display_path, "projects/p/assets/hero/hero.mp4")
        compare(t.media_kind, "video")
        verify(!t.untrusted)
        compare(t.name, "")
        compare(t.size, 0)
        compare(t.inbox_state, "")
        // Outside the visible rows no thumbnail is asked: a placeholder of the file's kind.
        compare(t.thumb, {state: "pending", url: "", px: 0, mediaKind: "video", originalWidth: 0, originalHeight: 0, late: false})
        // A row without a display file shows an icon, never a thumbnail.
        const o = view.objectAt(1)
        verify(o.deprecated)
        compare(o.display_path, "")
        compare(o.thumb.state, "icon")
        compare(o.approved_version, "", "null reads as empty")
        compare(o.label, "")
        verify(!o.stale)

        // get() holds the same, but `thumb`; rowOf finds a ref.
        const row = model.get(0)
        compare(row.asset_id, "hero")
        verify(row.stale)
        compare(row.tags, ["cat", "night"])
        verify(!("thumb" in row))
        verify(model.get(2) === null || model.get(2) === undefined, "null past the end")
        compare(model.rowOf("lil://0123456789abcdef/p/old"), 1)
        compare(model.rowOf("lil://0123456789abcdef/p/none"), -1)

        // In the visible rows, the thumbnail is asked for, at the tier given: the client's value.
        const thumbs = spy(model, "dataChanged")
        const hero = "projects/p/assets/hero/hero.mp4"
        model.visibleRange(0, 1, 256, 100)
        tryVerify(() => thumbs.count >= 1)
        tryVerify(() => thumbsCore.calls.some(c => c.kind === "appCall" && c.name === "app/thumbs.request"
                                              && c.args.tier === 256 && c.args.items.some(i => i.path === hero)),
                  2000, "the hero's thumbnail asked at tier 256")
        compare(thumbPaths(thumbsCore), [hero], "a row without a display file asks nothing")
        compare(thumbsCore.answerThumbs({[hero]: {state: "icon", media_kind: "video"}}), 1)
        tryVerify(() => t.thumb.state === "icon", 2000, "the client's value")
        compare(t.thumb.mediaKind, "video")

        // The Inbox: `inbox.list`, its own topic as well, and the same roles.
        const inbox = createTemporaryObject(modelComponent, tc, {core: core, source: "inbox",
                                                                filtersJson: JSON.stringify({state: "new", tags: ["x"]})})
        tryVerify(() => core.calls.length === 2)
        compare(core.calls[1].name, "inbox.list")
        compare(core.calls[1].args, {state: "new", limit: 200})
        compare(core.subscriberCount("inbox"), 1)
        compare(core.subscriberCount("workspace"), 2)
        core.respond(core.calls[1].id, Shapes.inboxPage([
            Shapes.inboxEntry("imp_1", "cat.png"),
            Shapes.inboxEntry("imp_2", "huge.png", {sha256: null, refused: "too_large", media_kind: "image"})]))
        verify(inbox.loaded)
        compare(inbox.total, 2, "the Inbox's total is the rows listed")
        compare(inbox.facetsJson, "")
        const iv = createTemporaryObject(viewComponent, tc, {model: inbox})
        compare(iv.count, 2)
        const e = iv.objectAt(0)
        compare(e.ref, "imp_1")
        compare(e.asset_id, "cat.png")
        compare(e.name, "cat.png")
        compare(e.project, "")
        compare(e.size, 1234)
        compare(e.detected_utc, "2026-12-01T00:00:00Z")
        compare(e.inbox_state, "new")
        compare(e.refused, "")
        compare(e.kept_as, "")
        compare(JSON.parse(e.metadata).prompt, "a cat")
        verify(e.untrusted)
        compare(e.display_path, "inbox/imp_1/cat.png")
        compare(e.media_kind, "image")
        const r = iv.objectAt(1)
        compare(r.refused, "too_large")
        compare(r.display_path, "", "a refused file was never copied")
        compare(r.thumb.state, "icon")

        // An unknown source lists nothing and asks nothing.
        const none = createTemporaryObject(modelComponent, tc, {core: core, source: "elsewhere"})
        wait(50)
        compare(core.calls.length, 2)
        compare(none.rowCount(), 0)
        verify(!none.canFetchMore(none.index(-1, 0)))
    }

    // An answer to a request the model no longer asks (its source changed, the request
    // cancelled, the answer already on its way) is ignored.
    function test_an_answer_no_longer_asked_is_ignored() { // spec: APP-145
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p"})
        tryVerify(() => pages(core).length === 1)
        const old = pages(core)[0]
        model.source = "project:q"
        const out = core.assetsQueryAnswer(old.args, assets(3))
        delete out.status
        core.callFinished(old.id, JSON.stringify(out))
        compare(model.rowCount(), 0, "p's rows aren't listed under q")
        verify(!model.loaded)
        wait(50)
        compare(model.rowCount(), 0, "nor a moment later")
        tryVerify(() => pages(core).some(c => c.args.project === "q"), 2000, "q's first page is asked")
        const q = pages(core).filter(c => c.args.project === "q")[0]
        core.respond(q.id, core.assetsQueryAnswer(q.args, [Shapes.assetSummary("q", "b0")]))
        compare(model.rowCount(), 1)
        compare(model.get(0).project, "q")
    }

    // N-3: a change of source drops the old list's error with its rows, before the restart.
    function test_a_change_of_source_drops_the_error_at_once() { // spec: APP-145
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p"})
        tryVerify(() => pages(core).length === 1)
        core.respond(pages(core)[0].id, Shapes.refusal("core.unreachable", "no core"))
        compare(model.error.code, "core.unreachable")
        model.source = "project:q"
        verify(!model.error, "no error of p's under q")
        tryVerify(() => pages(core).some(c => c.args.project === "q"), 2000, "q's first page is asked")
    }

    function test_fetch_more() {
        const all = assets(250)
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p"})
        tryVerify(() => core.calls.length === 1)
        verify(!model.canFetchMore(model.index(-1, 0)), "one page at a time")
        answer(core, 0, all)
        compare(model.rowCount(), 200)
        compare(model.total, 250)
        compare(model.get(0).asset_id, "a0")
        compare(model.get(199).asset_id, "a199")

        const inserted = spy(model, "rowsInserted")
        const reset = spy(model, "modelReset")
        verify(model.canFetchMore(model.index(-1, 0)))
        model.fetchMore(model.index(-1, 0))
        compare(core.calls.length, 2)
        compare(core.calls[1].args, {project: "p", deprecated: "hide", limit: 200, cursor: "c200"},
                "the next page carries no facets")
        model.fetchMore(model.index(-1, 0))
        compare(core.calls.length, 2, "never two pages at once")
        verify(!model.canFetchMore(model.index(-1, 0)))

        answer(core, 1, all)
        compare(model.rowCount(), 250)
        compare(inserted.count, 1)
        compare(inserted.signalArguments[0][1], 200)
        compare(inserted.signalArguments[0][2], 249)
        compare(reset.count, 0, "an append is no reset")
        compare(model.get(249).asset_id, "a249")
        verify(!model.canFetchMore(model.index(-1, 0)), "next_cursor null: the last page")
        verifyOnce(model)

        // Gone with a page asked for: the request is cancelled, the topic left.
        model.reload()
        compare(core.calls.length, 3)
        compare(model.rowCount(), 250, "the rows stay until the reload lands")
        const open = core.calls[2].id
        model.destroy()
        tryVerify(() => core.cancelled.indexOf(open) >= 0)
        compare(core.subscriberCount("workspace"), 0)
    }

    function test_trashed_removes_the_row() {
        const s = loaded(assets(4))
        const core = s.core, model = s.model
        const removed = spy(model, "rowsRemoved")
        const reset = spy(model, "modelReset")
        const changedRows = spy(model, "dataChanged")

        // Trashed: the row goes at once, alone, and nothing is asked.
        core.emit("workspace", "event", changed("p", "a1", "trashed"))
        tryVerify(() => removed.count === 1, 1000, "removed in the next frame")
        compare(removed.signalArguments[0][1], 1)
        compare(removed.signalArguments[0][2], 1)
        compare(model.rowCount(), 3)
        compare(model.rowOf("lil://0123456789abcdef/p/a1"), -1)
        compare(model.total, 3)
        // Another project's asset of the same name, or one not listed, removes nothing.
        core.emit("workspace", "event", changed("q", "a2", "trashed"))
        core.emit("workspace", "event", changed("p", "zz", "trashed"))
        compare(model.rowCount(), 3)

        // A changed asset is read again, once for two events in a frame, and updated in place.
        core.emit("workspace", "event", changed("p", "a0", "status"))
        core.emit("workspace", "event", changed("p", "a0", "tags"))
        tryVerify(() => gets(core).length === 1)
        wait(50)
        compare(gets(core).length, 1, "one re-read")
        compare(gets(core)[0].args, {project: "p", asset_id: "a0"})
        core.respond(gets(core)[0].id, Shapes.tool(Shapes.assetDetail(
            Shapes.assetSummary("p", "a0", {rating: 5, updated: "2026-12-02T00:00:00Z"}))))
        compare(model.get(0).rating, 5)
        compare(changedRows.count, 1)
        compare(changedRows.signalArguments[0][0].row, 0)
        compare(changedRows.signalArguments[0][1].row, 0, "one row")

        // A re-read that finds the asset trashed removes its row too.
        core.emit("workspace", "event", changed("p", "a3", "status"))
        tryVerify(() => gets(core).some(c => c.args.asset_id === "a3"))
        const a3 = gets(core).find(c => c.args.asset_id === "a3")
        core.respond(a3.id, Shapes.refusal("asset.trashed", "a3 is in the trash"))
        tryVerify(() => model.rowCount() === 2, 1000)
        compare(model.rowOf("lil://0123456789abcdef/p/a3"), -1)
        compare(removed.count, 2)
        compare(reset.count, 0, "never a reset for one row")
        verifyOnce(model)
    }

    function test_error_state() {
        const all = assets(250)
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p"})
        tryVerify(() => core.calls.length === 1)
        verify(!model.error)
        core.respond(core.calls[0].id, Shapes.refusal("core.unreachable", "no core"))
        compare(model.error.code, "core.unreachable")
        verify(!model.loaded)
        verify(!model.stale, "nothing shown, so nothing stale")
        compare(model.rowCount(), 0)
        // Asked again after about a second, with the same arguments.
        wait(500)
        compare(core.calls.length, 1, "not at once")
        tryVerify(() => core.calls.length === 2, 3000)
        compare(core.calls[1].args, core.calls[0].args)
        answer(core, 1, all)
        verify(model.loaded)
        verify(!model.error)
        compare(model.rowCount(), 200)

        // A later page that fails: the rows stay, shown as stale, and it is asked again.
        model.fetchMore(model.index(-1, 0))
        core.respond(core.calls[2].id, Shapes.refusal("core.unreachable", "no core"))
        compare(model.error.code, "core.unreachable")
        verify(model.stale)
        compare(model.rowCount(), 200)
        verify(!model.canFetchMore(model.index(-1, 0)), "the retry asks it, not the view")
        tryVerify(() => core.calls.length === 4, 3000)
        compare(core.calls[3].args.cursor, "c200")
        answer(core, 3, all)
        compare(model.rowCount(), 250)
        verify(!model.error)
        verify(!model.stale)

        // An answer that doesn't parse is a failed page: the rows stay, `error` says so, and the
        // retry asks it again.
        model.reload()
        compare(core.calls.length, 5)
        core.respond(core.calls[4].id, Shapes.tool({assets: "x", next_cursor: null, total: 1}))
        compare(model.rowCount(), 250, "the rows stay")
        compare(model.error.code, "core.bug")
        verify(model.stale)
        verify(model.loaded, "the rows are still the loaded ones")
        tryVerify(() => core.calls.length === 6, 3000)
        compare(core.calls[5].args.cursor, undefined)
        answer(core, 5, all)
        verify(!model.error)
    }

    // Review M-5: a page that failed while the core was away is asked again at once on `ready`,
    // and the backoff starts over.
    function test_a_failed_page_is_asked_again_at_once_when_ready() {
        const all = assets(250)
        const s = loaded(all)
        const core = s.core, model = s.model
        core.connection = "reconnecting"
        model.fetchMore(model.index(-1, 0))
        core.respond(core.calls[1].id, Shapes.refusal("core.unreachable", "away"))
        compare(model.error.code, "core.unreachable")
        // A second failure: the next wait would be 2 s.
        tryVerify(() => core.calls.length === 3, 3000)
        core.respond(core.calls[2].id, Shapes.refusal("core.unreachable", "away"))
        core.connection = "ready"
        compare(core.calls.length, 4, "asked again at once")
        compare(core.calls[3].args.cursor, "c200")
        core.respond(core.calls[3].id, Shapes.refusal("store.io", "busy"))
        // The backoff started over: the next try comes after about a second, not four.
        tryVerify(() => core.calls.length === 5, 3000)
        answer(core, 4, all)
        compare(model.rowCount(), 250)
        verify(!model.error)
    }

    function test_stale_after_disconnect() {
        const s = loaded(assets(3))
        const core = s.core, model = s.model
        verify(!model.stale)
        core.connection = "reconnecting"
        verify(model.stale, "the rows may be out of date while the core is away")
        compare(model.rowCount(), 3, "they stay shown")
        core.connection = "ready"
        verify(!model.stale)
        compare(core.calls.length, 1, "a loaded model doesn't reload on ready")

        // A resync: stale until its reload is in.
        core.emit("workspace", "resync_required", null)
        verify(model.stale)
        tryVerify(() => core.calls.length === 2, 3000)
        compare(core.calls[1].args.cursor, undefined, "from the first page")
        verify(model.stale)
        verify(model.loaded, "a reload that keeps the rows leaves `loaded` true")
        answer(core, 1, assets(3))
        verify(!model.stale)
        // Another topic's resync is not the model's.
        core.emit("inbox", "resync_required", null)
        verify(!model.stale)
    }

    // Review M-1: a load asked before the resync doesn't clear `stale`; the one after it does.
    function test_stale_is_cleared_only_by_a_load_asked_after_the_mark() {
        const s = loaded(assets(3))
        const core = s.core, model = s.model
        model.reload()
        compare(pages(core).length, 2)
        const before = pages(core)[1]
        core.emit("workspace", "resync_required", null)
        verify(model.stale)
        answerPage(core, before, assets(3))
        verify(model.stale, "its answer may be from before the resync")
        tryVerify(() => pages(core).length === 3, 3000)
        answerPage(core, pages(core)[2], assets(3))
        verify(!model.stale)
    }

    // Review I-1: a seal changes an asset's ref; the selection and rowOf follow the asset.
    function test_a_seal_keeps_the_selection() {
        const all = assets(4)
        const s = loaded(all)
        const core = s.core, model = s.model
        const old = model.get(2).ref
        model.anchorRef = old
        core.emit("workspace", "event", changed("p", "a2", "version_sealed"))
        tryVerify(() => core.calls.length === 2)
        compare(core.calls[1].name, "asset.get")
        const sealed = Shapes.assetSummary("p", "a2", {ref: old + "@1.0.0", status: "approved",
                                                       approved_version: "1.0.0", updated: "2026-12-02T00:00:00Z"})
        core.respond(core.calls[1].id, Shapes.tool(Shapes.assetDetail(sealed)))
        compare(model.get(2).ref, sealed.ref)
        compare(model.rowOf(old), 2, "the old ref still finds its asset")
        compare(model.rowOf(sealed.ref), 2)
        compare(model.rowOf("lil://0123456789abcdef/p/a2@2.0.0"), 2, "whatever version it names")
        compare(model.rowOf("not a ref"), -1)
        compare(model.rowOf("p/a2"), -1, "an asset key isn't a ref")
        // The same after a resync's reload.
        all[2] = sealed
        core.emit("workspace", "resync_required", null)
        tryVerify(() => pages(core).length === 2, 3000)
        answerPage(core, pages(core)[1], all)
        compare(model.rowOf(old), 2)
        compare(model.get(model.rowOf(old)).ref, sealed.ref)
    }

    // Review I-2: a reload that keeps the rows walks to the selection aside and swaps it in at
    // once: the selection is listed at every signal the model emits.
    function test_resync_keeps_selection_by_ref() {
        const all = assets(450)
        const s = loaded(all)
        const core = s.core, model = s.model
        model.fetchMore(model.index(-1, 0))
        answer(core, 1, all)
        compare(model.rowCount(), 400)
        const selected = model.get(220).ref
        model.anchorRef = selected

        const seen = []
        const look = () => seen.push(model.rowOf(selected))
        const signals = [model.modelAboutToBeReset, model.modelReset, model.rowsAboutToBeInserted,
                         model.rowsInserted, model.rowsAboutToBeRemoved, model.rowsRemoved,
                         model.dataChanged, model.layoutChanged, model.loadedChanged, model.staleChanged,
                         model.totalChanged]
        for (const sig of signals)
            sig.connect(look)
        const reset = spy(model, "modelReset")

        // A page out when the resync comes is given up: its late answer changes nothing.
        model.fetchMore(model.index(-1, 0))
        compare(core.calls.length, 3)
        const late = core.calls[2].id
        core.emit("workspace", "resync_required", null)
        verify(model.stale)
        verify(!model.canFetchMore(model.index(-1, 0)))
        core.respond(late, core.assetsQueryAnswer(core.calls[2].args, all))
        compare(model.rowCount(), 400, "the old page is nobody's")

        // The reload comes once (at most once a second), from the first page.
        tryVerify(() => core.calls.length === 4, 3000)
        compare(core.calls[3].args, {project: "p", deprecated: "hide", limit: 200, facets: true})
        verify(model.loaded)
        answer(core, 3, all)
        compare(model.rowCount(), 400, "the rows shown stay while the reload walks to the selection")
        compare(reset.count, 0)
        // It goes on until the selected ref is listed again, then swaps the rows in at once.
        compare(core.calls.length, 5)
        compare(core.calls[4].args.cursor, "c200")
        answer(core, 4, all)
        compare(reset.count, 1, "one reset for the reload")
        compare(model.rowCount(), 400)
        compare(model.rowOf(selected), 220)
        verify(!model.stale)
        verify(model.loaded)
        verifyOnce(model)
        for (const sig of signals)
            sig.disconnect(look)
        verify(seen.length > 0)
        compare(seen.filter(r => r < 0), [], "the selection is listed at every signal")
        wait(1200)
        compare(core.calls.length, 5, "no page more is asked")
    }

    // Review N-1: a reload keeps the rows up to the end of the view, and the view, restoring its
    // `contentY` around the reset, stays where it was. The selection (row 50) is far above it.
    function test_a_reload_keeps_the_view_in_place_data() {
        return [{tag: "ListView", component: listViewComponent},
                {tag: "GridView", component: gridViewComponent}]
    }

    function test_a_reload_keeps_the_view_in_place(data) {
        const all = assets(3000)
        const s = loaded(all)
        const core = s.core, model = s.model
        while (model.canFetchMore(model.index(-1, 0))) {
            model.fetchMore(model.index(-1, 0))
            answerPage(core, pages(core)[pages(core).length - 1], all)
        }
        compare(model.rowCount(), 3000)
        model.anchorRef = model.get(50).ref
        const view = createTemporaryObject(data.component, tc, {model: model})
        view.positionViewAtIndex(2000, ListView.Beginning)
        const y = view.contentY
        const first = view.indexAt(1, y + 1)
        const last = view.indexAt(view.width - 1, y + view.height - 1)
        verify(first >= 1990 && first <= 2000, "scrolled to about row 2,000: " + first)
        verify(last > first)
        // The panel tells the model what is in view.
        model.visibleRange(first, last, 0, 100)
        const reset = spy(model, "modelReset")
        model.reload()
        let answered = 0
        while (reset.count === 0) {
            answerPage(core, pages(core)[pages(core).length - 1], all)
            verify(++answered <= 15, "no more pages than the rows shown")
        }
        verify(model.rowCount() > last, model.rowCount() + " rows, the view ends at " + last)
        compare(answered, Math.ceil((last + 1) / 200), "the pages that hold the rows in view")
        compare(model.rowOf(model.anchorRef), 50)
        // The view goes to the top in the reset; the restore, queued, puts it back.
        tryCompare(view, "contentY", y, 1000, "the view goes back where it was")
        wait(50)
        compare(view.contentY, y, "and stays there")
        compare(view.indexAt(1, view.contentY + 1), first)
    }

    // Review M-4: rows entering the visible range are told once, in the next frame, however often
    // the range moves meanwhile.
    function test_visible_range_signals_each_row_once_a_frame() {
        const s = loaded(assets(20))
        const model = s.model
        const changes = spy(model, "dataChanged")
        model.visibleRange(0, 4, 256, 100)
        model.visibleRange(2, 6, 256, 100)
        model.visibleRange(0, 4, 256, 100)
        tryVerify(() => changes.count > 0)
        wait(50)
        const told = {}
        for (const args of changes.signalArguments) {
            for (let r = args[0].row; r <= args[1].row; ++r)
                told[r] = (told[r] || 0) + 1
        }
        compare(Object.keys(told).map(Number).sort((a, b) => a - b), [0, 1, 2, 3, 4, 5, 6])
        for (const r in told)
            compare(told[r], 1, "row " + r + " told once")
    }

    // Review M-13 (QM1): rows outside the visible range ask the thumbnail client for nothing.
    function test_rows_outside_the_visible_range_ask_no_thumbnail() {
        const thumbsCore = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = thumbsCore
        const s = loaded(assets(10))
        s.model.visibleRange(2, 3, 256, 100)
        // A view of every row reads every row's thumb.
        const view = createTemporaryObject(viewComponent, tc, {model: s.model})
        compare(view.count, 10)
        const asked = () => {
            const paths = []
            for (const c of thumbsCore.calls) {
                if (c.kind === "appCall" && c.name === "app/thumbs.request")
                    for (const item of c.args.items)
                        paths.push(item.path)
            }
            return paths.sort()
        }
        tryVerify(() => asked().length > 0, 2000)
        wait(100)
        compare(asked(), ["projects/p/assets/a2/a2.png", "projects/p/assets/a3/a3.png"])
        Thumbs.core = null
    }

    // Review M-13 (QM2): a new `core` leaves the old one's topic and requests.
    function test_changing_core_leaves_the_old_core() {
        const all = assets(250)
        const s = loaded(all)
        const a = s.core, model = s.model
        compare(a.subscriberCount("workspace"), 1)
        model.fetchMore(model.index(-1, 0))
        const open = a.calls[1].id
        const b = createTemporaryObject(fakeComponent, tc)
        model.core = b
        compare(a.subscriberCount("workspace"), 0, "the old core's topic is left")
        verify(a.cancelled.indexOf(open) >= 0, "its page out is cancelled")
        tryVerify(() => b.calls.length === 1)
        compare(b.subscriberCount("workspace"), 1)
        answer(b, 0, assets(3))
        compare(model.rowCount(), 3)
        a.emit("workspace", "event", changed("p", "a0", "trashed"))
        wait(50)
        compare(model.rowCount(), 3, "the old core's events are not the model's")
        model.core = null
        compare(b.subscriberCount("workspace"), 0)
        compare(a.subscriberCount("workspace"), 0)
    }
    // Round 3, M-1: inside a removal batch, rowOf answers the row the asset has as the rows stand
    // at each signal (the runs before already removed), so get(rowOf(x)) is x in the handlers.
    function test_row_of_is_right_inside_a_removal_batch() {
        const s = loaded(assets(6))
        const core = s.core, model = s.model
        const ids = ["a2", "a3", "a4", "a5"]
        const seen = []
        const look = when => () => {
            const at = {when: when, count: model.rowCount(), row: {}, is: {}}
            for (const id of ids) {
                const r = model.rowOf("lil://0123456789abcdef/p/" + id)
                at.row[id] = r
                const row = r < 0 ? null : model.get(r)
                at.is[id] = row ? row.asset_id : "no row " + r
            }
            seen.push(at)
        }
        const about = look("about"), removed = look("removed")
        model.rowsAboutToBeRemoved.connect(about)
        model.rowsRemoved.connect(removed)
        // a1 and a3, in one frame: two runs.
        core.emit("workspace", "event", changed("p", "a1", "trashed"))
        core.emit("workspace", "event", changed("p", "a3", "trashed"))
        tryVerify(() => model.rowCount() === 4, 1000)
        model.rowsAboutToBeRemoved.disconnect(about)
        model.rowsRemoved.disconnect(removed)
        compare(seen.map(x => x.when + " " + x.count),
                ["about 6", "removed 5", "about 5", "removed 4"], "two runs")
        for (const x of seen) {
            for (const id of ids) {
                if (id === "a3" && x === seen[3])
                    compare(x.row[id], -1, "a3 is gone once its run is removed")
                else
                    compare(x.is[id], id, x.when + " (" + x.count + " rows): get(rowOf(" + id + "))")
            }
        }
        compare(seen[2].row.a3, 2, "the second run, about to go: a3 at row 2 of 5")
        compare(seen[1].row, {a2: 1, a3: 2, a4: 3, a5: 4})
        compare(seen[3].row, {a2: 1, a3: -1, a4: 2, a5: 3})
    }

    // Round 3, L-2 (round 4): a huge range is no hang: only the rows held are told and ask.
    function test_a_huge_visible_range_asks_only_for_rows_held() {
        const thumbsCore = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = thumbsCore
        const s = loaded(assets(250))
        const model = s.model
        const changes = spy(model, "dataChanged")
        model.visibleRange(0, 2147483647, 256, 100)
        tryVerify(() => changes.count > 0)
        wait(50)
        let last = -1
        for (const args of changes.signalArguments)
            last = Math.max(last, args[1].row)
        compare(last, 199, "the rows held are told, no more")
        const view = createTemporaryObject(viewComponent, tc, {model: model})
        compare(view.count, 200)
        tryVerify(() => thumbPaths(thumbsCore).length === 200, 2000)
        compare(thumbPaths(thumbsCore), shownPaths(0, 199))
    }

    // The display paths of a`first`..a`last`, sorted as thumbPaths() sorts.
    function shownPaths(first, last) {
        const paths = []
        for (let i = first; i <= last; ++i)
            paths.push("projects/p/assets/a" + i + "/a" + i + ".png")
        return paths.sort()
    }

    // Round 4: the range is kept as given: the rows of a first page that lands after the call ask
    // their thumbnails, with no second call.
    function test_rows_that_land_after_visible_range_ask_their_thumbnails() {
        const thumbsCore = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = thumbsCore
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p"})
        model.visibleRange(0, 19, 256, 100)
        const view = createTemporaryObject(viewComponent, tc, {model: model})
        tryVerify(() => core.calls.length === 1)
        answer(core, 0, assets(250))
        compare(view.count, 200)
        tryVerify(() => thumbPaths(thumbsCore).length === 20, 2000, "the rows in the range given ask")
        wait(100)
        compare(thumbPaths(thumbsCore), shownPaths(0, 19))
    }

    // Round 4: the same for rows appended by fetchMore inside the range given.
    function test_a_row_appended_inside_the_range_asks_its_thumbnail() {
        const thumbsCore = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = thumbsCore
        const all = assets(250)
        const s = loaded(all)
        const core = s.core, model = s.model
        model.visibleRange(195, 204, 256, 100)
        const view = createTemporaryObject(viewComponent, tc, {model: model})
        tryVerify(() => thumbPaths(thumbsCore).length === 5, 2000)
        model.fetchMore(model.index(-1, 0))
        answer(core, 1, all)
        compare(view.count, 250)
        tryVerify(() => thumbPaths(thumbsCore).length === 10, 2000, "a200 to a204 ask theirs")
        wait(100)
        compare(thumbPaths(thumbsCore), shownPaths(195, 204))
    }

    // Round 3, L-3: a page refused with `retry: never` isn't asked again by the timer; `ready`
    // and `reload()` ask again.
    function test_a_page_refused_for_good_is_not_asked_again_by_the_timer() {
        const all = assets(250)
        const s = loaded(all)
        const core = s.core, model = s.model
        model.fetchMore(model.index(-1, 0))
        compare(pages(core).length, 2)
        core.respond(pages(core)[1].id, Shapes.refusal("caller.not_allowed", "no"))
        compare(model.error.code, "caller.not_allowed")
        verify(model.stale)
        wait(1500)
        compare(pages(core).length, 2, "not asked again by the timer")
        // Becoming ready asks it again, once.
        core.connection = "reconnecting"
        core.connection = "ready"
        compare(pages(core).length, 3, "ready asks it again")
        compare(pages(core)[2].args.cursor, "c200")
        core.respond(pages(core)[2].id, Shapes.refusal("caller.not_allowed", "no"))
        wait(1500)
        compare(pages(core).length, 3)
        // reload() asks again.
        model.reload()
        compare(pages(core).length, 4, "reload() asks")
        compare(pages(core)[3].args.cursor, undefined)
        answerPage(core, pages(core)[3], all)
        verify(!model.error)
        verify(!model.stale)
    }

    // Round 3, L-5 (B5): reload() during a load is remembered: the load goes on, and one more
    // starts once it has swapped in.
    function test_a_reload_during_a_load_starts_after_it() {
        const s = loaded(assets(3))
        const core = s.core, model = s.model
        model.reload()
        compare(pages(core).length, 2)
        const first = pages(core)[1].id
        model.reload()
        compare(pages(core).length, 2, "the load under way goes on")
        verify(core.cancelled.indexOf(first) < 0, "and isn't cancelled")
        const reset = spy(model, "modelReset")
        answerPage(core, pages(core)[1], assets(3))
        compare(reset.count, 1, "the first load swaps in")
        tryVerify(() => pages(core).length === 3, 3000, "then the second starts")
        compare(pages(core)[2].args.cursor, undefined)
        answerPage(core, pages(core)[2], assets(3))
        compare(reset.count, 2)
        wait(1200)
        compare(pages(core).length, 3, "one load more, no more")
    }

    // Round 3, L-5 (B6): two range moves a frame apart tell only the rows that came into view.
    function test_rows_still_in_view_are_not_told_again() {
        const s = loaded(assets(20))
        const model = s.model
        const changes = spy(model, "dataChanged")
        model.visibleRange(0, 4, 256, 100)
        tryVerify(() => changes.count > 0)
        wait(50)
        changes.clear()
        model.visibleRange(2, 6, 256, 100)
        tryVerify(() => changes.count > 0)
        wait(50)
        const told = []
        for (const args of changes.signalArguments) {
            for (let r = args[0].row; r <= args[1].row; ++r)
                told.push(r)
        }
        compare(told.sort((a, b) => a - b), [5, 6], "rows 2 to 4 were in view already")
    }

    // Round 3, N-2: filtersJson or sortJson that is non-empty and not a JSON object is the error
    // state: `error` says which, and nothing is asked.
    function test_filters_or_sort_that_isnt_an_object_is_an_error() {
        const core = createTemporaryObject(fakeComponent, tc)
        const model = createTemporaryObject(modelComponent, tc, {core: core, source: "project:p",
                                                                filtersJson: "[1]"})
        wait(50)
        compare(core.calls.length, 0, "nothing asked")
        verify(model.error)
        compare(model.error.code, "params.invalid")
        compare(model.error.category, "user_fixable")
        compare(model.error.retry, "after_resolve")
        verify(model.error.message.indexOf("filtersJson") >= 0, model.error.message)
        verify(model.error.trace_id.startsWith("tr_"), model.error.trace_id)
        verify(!model.loaded)
        compare(model.rowCount(), 0)
        model.filtersJson = "{}"
        model.sortJson = "x"
        wait(50)
        compare(core.calls.length, 0)
        verify(model.error.message.indexOf("sortJson") >= 0, model.error.message)
        model.sortJson = ""
        tryVerify(() => core.calls.length === 1)
        verify(!model.error)
        compare(core.calls[0].args, {project: "p", deprecated: "hide", limit: 200, facets: true})
        answer(core, 0, assets(3))
        compare(model.rowCount(), 3)
    }
}
