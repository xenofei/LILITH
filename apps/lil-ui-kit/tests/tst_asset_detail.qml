// AssetDetail (APP-145, APP-161; spec Appendix J "Inspector", "Review"): one asset's `asset.get`,
// kept current from its `asset:` topic, as properties and seven list models. FakeCore answers
// with the real core's shapes (CoreShapes.js): a read is asked 100 ms after `assetRef` settles,
// an event re-reads at most once a frame, `trashed` and `moved` make the asset gone with no read,
// and nothing of a previous `assetRef` changes what is shown. While `active` is false it follows
// no topic and asks nothing. The takes' thumbnails are asked for only in view, through Thumbs.
import QtQuick
import QtTest
import Lilith.Core
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "AssetDetail"

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string dockRef: ws + "sketchbook/img_dock"
    readonly property string dockTopic: "asset:" + dockRef
    readonly property string base: "projects/sketchbook/assets/img_dock/candidates/"

    Component {
        id: fakeComponent
        FakeCore {}
    }

    Component {
        id: detailComponent
        AssetDetail {}
    }

    Component {
        id: spyComponent
        SignalSpy {}
    }

    Component {
        id: takesView
        Instantiator {
            delegate: QtObject {
                required property string run_id
                required property int round
                required property bool open
                required property int take
                required property string file
                required property string media_kind
                required property string flag
                required property int rating
                required property var thumb
                required property var qa
            }
        }
    }

    function cleanup() {
        Thumbs.core = null
    }

    function spy(target, signalName) {
        return createTemporaryObject(spyComponent, tc, {target: target, signalName: signalName})
    }

    function gets(core) {
        return core.calls.filter(c => c.name === "asset.get")
    }

    // A FakeCore and an AssetDetail on it, `props` set at creation.
    function make(props) {
        const core = createTemporaryObject(fakeComponent, tc)
        const detail = createTemporaryObject(detailComponent, tc, Object.assign({core: core}, props || {}))
        return [core, detail]
    }

    // The dock asset, read once and answered with `result` (the fixture by default).
    function loaded(over) {
        const [core, detail] = make({assetRef: dockRef})
        tryVerify(() => gets(core).length === 1)
        core.respond(gets(core)[0].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock", over)))
        verify(detail.loaded)
        return [core, detail]
    }

    function rows(model) {
        const out = []
        for (let i = 0; i < model.rowCount(); i++)
            out.push(model.get(i))
        return out
    }

    function test_model_roles() { // spec: APP-145, APP-161
        const [core, detail] = loaded()
        compare(core.subscribed, [dockTopic])
        compare(gets(core)[0].args, {project: "sketchbook", asset_id: "img_dock"})
        verify(!detail.gone)
        compare(detail.goneReason, "")
        compare(detail.summary.asset_id, "img_dock")
        compare(detail.summary.status, "approved")
        compare(detail.nextVersions.minor, "1.2.0")
        compare(detail.proposedBump, "minor")
        compare(detail.autoPick.reason, "lowest_seed")
        compare(detail.autoPick.version, "1.1.0")

        // Every model's roles, by the keys of get(row).
        const keys = m => Object.keys(m.get(0)).sort()
        compare(keys(detail.versions), ["cloud_only", "date", "display_path", "legacy", "ref", "restored_from",
                                        "signed_off_by", "version"])
        compare(keys(detail.takes), ["file", "flag", "media_kind", "open", "qa", "rating", "round", "run_id", "take",
                                     "thumb"])
        compare(keys(detail.timeline), ["by", "from", "to", "utc"])
        compare(keys(detail.uses), ["ref", "role", "state"])
        compare(keys(detail.usedBy), ["kind", "ref"])
        compare(keys(detail.files), ["path", "state"])

        // Versions, newest first.
        const versions = rows(detail.versions)
        compare(versions.map(v => v.version), ["1.1.0", "1.0.0"])
        compare(versions[0].signed_off_by, "auto")
        compare(versions[0].date, "2026-11-15")
        compare(versions[0].restored_from, "1.0.0")
        compare(versions[0].display_path, "projects/sketchbook/assets/img_dock/v1.1.0/b.png")
        compare(versions[1].restored_from, "")

        // Takes, by round oldest first; the EXR's QA is none, the PNG's its run's.
        const takes = rows(detail.takes)
        compare(takes.map(t => [t.run_id, t.round, t.take, t.file]),
                [["r_20261101_0900", 1, 1, "a.png"], ["r_20261115_0900", 2, 1, "b.png"],
                 ["r_20261201_0900", 3, 1, "x.exr"], ["r_20261201_0900", 3, 2, "y.png"]])
        compare([takes[2].open, takes[2].flag, takes[2].rating], [true, "pick", 4])
        compare(takes[2].qa, {})
        compare(takes[3].qa, {size: "pass", vision_score: 0.8})
        // Out of view, a take asks for nothing: its thumbnail is pending.
        compare(takes[3].thumb.state, "pending")

        compare(rows(detail.timeline).map(t => t.to), ["approved", "draft"])
        compare(rows(detail.uses).map(u => [u.ref, u.role, u.state]),
                [["sketchbook/img_sea@1.0.0", "reference", "broken"]])
        compare(rows(detail.usedBy).map(u => [u.ref, u.kind]), [["sketchbook/img_port", "input"]])
        compare(rows(detail.files).map(f => f.state), ["ok", "ok"])
        compare(detail.notes.rowCount(), 0)

        // A delegate reads the same roles by name.
        const view = createTemporaryObject(takesView, tc, {model: detail.takes})
        compare(view.count, 4)
        compare(view.objectAt(3).file, "y.png")
        compare(view.objectAt(3).thumb.state, "pending")
        compare(view.objectAt(2).media_kind, "image")
    }

    function test_version_reads_on_demand() { // spec: APP-141
        const [core, detail] = loaded()
        const read = spy(detail, "versionRead")
        const asks = () => core.calls.filter(c => c.name === "asset.get_version")
        compare(asks().length, 0, "nothing is read before it is asked for")
        verify(!detail.version("1.0.0"))
        verify(!detail.version("1.0.0"))
        compare(asks().length, 1)
        compare(asks()[0].args, {project: "sketchbook", asset_id: "img_dock", version: "1.0.0"})
        core.respond(asks()[0].id, Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", "1.0.0")))
        compare(read.count, 1)
        compare(read.signalArguments[0][0], "1.0.0")
        compare(detail.version("1.0.0").signed_off.by, "user")
        compare(asks().length, 1, "kept: asked once")
    }

    function test_untrashed_brings_a_gone_asset_back() { // spec: APP-145
        const [core, detail] = loaded()
        core.emit(dockTopic, "event", {kind: "trashed", entry_id: "t_0001"})
        verify(detail.gone)
        compare(detail.goneReason, "trashed")
        verify(detail.loaded)
        compare(detail.takes.rowCount(), 0)
        wait(50)
        compare(gets(core).length, 1, "a trashed asset isn't read")

        core.emit(dockTopic, "event", {kind: "untrashed", entry_id: "t_0001"})
        tryVerify(() => gets(core).length === 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        verify(!detail.gone)
        compare(detail.goneReason, "")
        compare(detail.takes.rowCount(), 4)
    }

    function test_moved_and_unknown_are_gone() { // spec: APP-145
        const [core, detail] = loaded()
        // `moved` to this name (its new place's topic) is a re-read; away from it, gone.
        core.emit(dockTopic, "event", {kind: "moved", from: "sketchbook/img_old", to: "sketchbook/img_dock"})
        verify(!detail.gone)
        tryVerify(() => gets(core).length === 2)
        core.respond(gets(core)[1].id, Shapes.refusal("asset.unknown", "No such asset."))
        verify(detail.gone)
        compare(detail.goneReason, "unknown")

        const [core2, moved] = loaded()
        core2.emit(dockTopic, "event", {kind: "moved", from: "sketchbook/img_dock", to: "other/img_dock"})
        verify(moved.gone)
        compare(moved.goneReason, "moved")
        wait(50)
        compare(gets(core2).length, 1)
    }

    function test_notes_for_target() { // spec: APP-163, APP-165
        const note = (id, target, state, extra) => Object.assign({id: id, target: target, text: "note " + id,
                                                                  state: state, by: {kind: "owner"},
                                                                  utc: "2026-12-01T00:00:00Z"}, extra || {})
        const [core, detail] = loaded({notes: [
            note("n_00000001", {run_id: "r_20261201_0900", file: "y.png"}, "open",
                 {region: {kind: "point", x: 0.25, y: 0.5}, by: {kind: "claude_code"}}),
            note("n_00000002", {version: "1.0.0"}, "open"),
            note("n_00000003", {version: "1.0.0"}, "resolved"),
        ]})
        compare(detail.notes.rowCount(), 3)

        // File names compare without regard to case.
        const onFile = detail.notesFor(JSON.stringify({run_id: "r_20261201_0900", file: "Y.PNG"}))
        compare(onFile.length, 1)
        compare(onFile[0].id, "n_00000001")
        compare(onFile[0].region, {kind: "point", x: 0.25, y: 0.5})
        compare([onFile[0].by_kind, onFile[0].untrusted, onFile[0].counted], ["claude_code", true, true])

        // On 1.1.0: 1.0.0's open note, carried forward; its resolved one stays behind.
        const carried = detail.notesFor(JSON.stringify({version: "1.1.0"}))
        compare(carried.map(n => [n.id, n.from_version]), [["n_00000002", "1.0.0"]])
        const own = detail.notesFor(JSON.stringify({version: "1.0.0"}))
        compare(own.map(n => n.id), ["n_00000002", "n_00000003"])

        compare(detail.notesFor("not json"), [])
        compare(detail.notesFor(JSON.stringify({file: "y.png"})), [])
    }

    function test_an_event_rereads_asset_get_once_a_frame() { // spec: APP-145
        const [core, detail] = loaded()
        const reset = spy(detail.takes, "modelReset")
        for (const kind of ["status", "mark", "notes_changed"])
            core.emit(dockTopic, "event", {kind: kind})
        compare(gets(core).length, 1, "no read before the frame")
        tryVerify(() => gets(core).length === 2)
        // Events while the read is out: one more read after it, never two at once.
        core.emit(dockTopic, "event", {kind: "status"})
        core.emit(dockTopic, "resync_required", null)
        wait(50)
        compare(gets(core).length, 2)
        // The same rows: nothing resets.
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        compare(reset.count, 0)
        tryVerify(() => gets(core).length === 3)
        wait(50)
        compare(gets(core).length, 3)

        // A re-read that changes one take tells that row alone.
        const changed = spy(detail.takes, "dataChanged")
        const result = Shapes.assetGetResult("sketchbook", "img_dock")
        result.candidate_runs[2].files[2].flag = "reject"
        core.respond(gets(core)[2].id, Shapes.tool(result))
        compare(reset.count, 0)
        compare(changed.count, 1)
        compare(changed.signalArguments[0][0].row, 3)
        compare(detail.takes.get(3).flag, "reject")

        // A snapshot is a read.
        core.emit(dockTopic, "snapshot", Shapes.assetGetResult("sketchbook", "img_dock", {proposed_bump: "patch"}))
        compare(detail.proposedBump, "patch")
        compare(gets(core).length, 3)
    }

    function test_fast_ref_changes_subscribe_once() { // spec: APP-145
        const [core, detail] = make()
        for (const id of ["img_one", "img_two", "img_three"]) {
            detail.assetRef = ws + "sketchbook/" + id
            wait(20)
        }
        compare(core.subscribed, [], "nothing is followed within 100 ms of a change")
        compare(core.calls.length, 0)
        tryVerify(() => gets(core).length === 1)
        compare(core.subscribed, ["asset:" + ws + "sketchbook/img_three"])
        compare(core.subscriberCount("asset:" + ws + "sketchbook/img_three"), 1)
        compare(gets(core)[0].args.asset_id, "img_three")
        wait(150)
        compare(core.calls.length, 1)
    }

    function test_active_false_follows_nothing() { // spec: APP-145
        const [core, detail] = make({assetRef: dockRef, active: false})
        wait(150)
        compare(core.subscribed, [])
        compare(core.calls.length, 0)
        verify(!detail.loaded)

        // Shown: followed and read at once, with no wait.
        detail.active = true
        compare(core.subscribed, [dockTopic])
        compare(gets(core).length, 1)
        core.respond(gets(core)[0].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        verify(detail.loaded)

        // Hidden: the topic is left, what is shown is kept, and events ask nothing.
        detail.active = false
        compare(core.subscribed, [])
        compare(detail.takes.rowCount(), 4)
        core.emit(dockTopic, "event", {kind: "status"})
        wait(50)
        compare(gets(core).length, 1)

        // A new asset, and a new core, while hidden: read only once shown again.
        detail.assetRef = ws + "sketchbook/img_two"
        const core2 = createTemporaryObject(fakeComponent, tc)
        detail.core = core2
        wait(150)
        compare(core.calls.length, 1)
        compare(core2.subscribed, [])
        compare(core2.calls.length, 0)
        detail.active = true
        compare(core2.subscribed, ["asset:" + ws + "sketchbook/img_two"])
        compare(gets(core2).length, 1)
        compare(gets(core2)[0].args.asset_id, "img_two")
    }

    function test_a_previous_ref_changes_nothing() { // spec: APP-145
        const [core, detail] = make({assetRef: dockRef})
        tryVerify(() => gets(core).length === 1)
        const old = gets(core)[0].id
        detail.assetRef = ws + "sketchbook/img_two"
        verify(core.cancelled.indexOf(old) >= 0, "the old read is given up")
        compare(core.subscribed, [])

        // A late answer to it, and the old topic's events, change nothing.
        core.callFinished(old, JSON.stringify({structured: Shapes.assetGetResult("sketchbook", "img_dock"),
                                               artifacts: [], summary_text: ""}))
        core.emit(dockTopic, "event", {kind: "trashed", entry_id: "t_0001"})
        core.emit(dockTopic, "snapshot", Shapes.assetGetResult("sketchbook", "img_dock"))
        verify(!detail.loaded)
        verify(!detail.gone)
        compare(detail.takes.rowCount(), 0)

        tryVerify(() => gets(core).length === 2)
        compare(core.subscribed, ["asset:" + ws + "sketchbook/img_two"])
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_two")))
        verify(detail.loaded)
        compare(detail.summary.asset_id, "img_two")
    }

    function test_takes_thumbnails_in_view() { // spec: APP-038, APP-161
        const [core, detail] = loaded()
        Thumbs.core = core
        const thumbAsks = () => core.calls.filter(c => c.kind === "appCall" && c.name === "app/thumbs.request")
        // (QML connects to dataChanged's two-argument form: the roles told aren't seen here.)
        let changed = []
        detail.takes.dataChanged.connect((from, to) => changed.push([from.row, to.row]))
        // A row asks when it is read (as a view reads it), and only while in view.
        detail.takes.visibleRange(2, 3, 160, 100)
        for (const row of [0, 1, 2, 3])
            compare(detail.takes.get(row).thumb.state, "pending")
        tryVerify(() => thumbAsks().length === 1)
        // Only the rows in view ask; the EXR's take asks for its preview.
        compare(thumbAsks()[0].args.items.map(i => i.path).sort(),
                [base + "r_20261201_0900/x_prev.png", base + "r_20261201_0900/y.png"])
        changed = []
        compare(core.answerThumbs({[base + "r_20261201_0900/x_prev.png"]: {state: "icon", media_kind: "image"},
                                   [base + "r_20261201_0900/y.png"]: {state: "icon", media_kind: "image"}}), 1)
        // Heard through the listener, queued onto the object's thread: each row in view that
        // shows one of the paths is told changed, once.
        tryVerify(() => changed.length === 2)
        wait(50)
        compare(changed.sort(), [[2, 2], [3, 3]])
        compare(detail.takes.get(3).thumb.state, "icon")

        // Destroyed with a batch out and its answer coming as it goes: whether the listener's
        // call is queued before or after the object is gone, nothing breaks; the topic is left.
        detail.takes.visibleRange(0, 3, 160, 100)
        compare(detail.takes.get(0).thumb.state, "pending")
        compare(detail.takes.get(1).thumb.state, "pending")
        tryVerify(() => thumbAsks().length === 2)
        detail.destroy()
        compare(core.answerThumbs({[base + "r_20261101_0900/a.png"]: {state: "icon", media_kind: "image"},
                                   [base + "r_20261115_0900/b.png"]: {state: "icon", media_kind: "image"}}), 1)
        tryVerify(() => core.subscriberCount(dockTopic) === 0)
        // The client goes on for others: a path forgotten is asked again by its next reader.
        Thumbs.forget(base + "r_20261101_0900/a.png")
        wait(50)
    }
}
