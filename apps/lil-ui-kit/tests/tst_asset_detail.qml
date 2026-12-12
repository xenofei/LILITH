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

    // dataChanged with its roles: a Connections handler sees all three arguments (SignalSpy and
    // connect() see the two-argument form).
    Component {
        id: changesComponent
        Connections {
            property var seen: []
            function onDataChanged(from, to, roles) {
                seen = seen.concat([[from.row, to.row, Array.from(roles)]])
            }
        }
    }

    // A list's handler (fix round 3, H1): `seen` holds what `look(kind)` returned at each
    // `dataChanged` and `modelReset`.
    Component {
        id: listProbe
        Connections {
            property var look: kind => kind
            property var seen: []
            function onDataChanged() {
                seen = seen.concat([look("dataChanged")])
            }
            function onModelReset() {
                seen = seen.concat([look("modelReset")])
            }
        }
    }

    // A panel that reads more than one thing (fix round 4): `seen` holds what `look()` returned
    // at each `updated()`.
    Component {
        id: updatedProbe
        Connections {
            property var look: () => null
            property var seen: []
            function onUpdated() {
                seen = seen.concat([look()])
            }
        }
    }

    // The object's own signals in order (fix round 5): each property's change, `updated()` and
    // `versionRead(v)`.
    Component {
        id: signalLog
        Connections {
            property var log: []
            function add(name) {
                log = log.concat([name])
            }
            function onSummaryChanged() { add("summaryChanged") }
            function onNextVersionsChanged() { add("nextVersionsChanged") }
            function onProposedBumpChanged() { add("proposedBumpChanged") }
            function onAutoPickChanged() { add("autoPickChanged") }
            function onGoneReasonChanged() { add("goneReasonChanged") }
            function onGoneChanged() { add("goneChanged") }
            function onLoadedChanged() { add("loadedChanged") }
            function onErrorChanged() { add("errorChanged") }
            function onUpdated() { add("updated") }
            function onVersionRead(version) { add("versionRead:" + version) }
        }
    }

    // `hook(v)` at each `versionRead(v)` (fix round 5).
    Component {
        id: versionHook
        Connections {
            property var hook: version => {}
            function onVersionRead(version) {
                hook(version)
            }
        }
    }

    // A panel that asks `version(v)` again, `times` times, each time `versionRead(v)` comes
    // (for every version, or `only` that one).
    Component {
        id: versionAsker
        Connections {
            property int times: 1
            property string only: ""
            function onVersionRead(version) {
                if (only !== "" && version !== only)
                    return
                for (let i = 0; i < times; i++)
                    target.version(version)
            }
        }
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
        compare(detail.autoPick.run_id, "r_20261115_0900")

        // Every model's roles, by the keys of get(row).
        const keys = m => Object.keys(m.get(0)).sort()
        compare(keys(detail.versions), ["cloud_only", "date", "display_path", "legacy", "ref", "restored_from",
                                        "signed_off_by", "version"])
        compare(keys(detail.takes), ["display_path", "file", "flag", "media_kind", "open", "qa", "rating", "round",
                                     "run_id", "take", "thumb"])
        compare(keys(detail.timeline), ["by", "from", "to", "utc"])
        compare(keys(detail.uses), ["ref", "resolved_ref", "role", "state"])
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

    // An event re-reads later, not at once; never two reads out; events during a read give one
    // read after it (L4, B10). The frame's length itself (`FRAME_MS`) is a constant no test pins.
    function test_events_reread_later_one_read_at_a_time() { // spec: APP-145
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

    // Each change restarts the 100 ms wait. The strict check needs the changes, and the check,
    // within 100 ms of the change before: a try whose `wait(20)` overran (a stalled machine) is
    // made again, at most three times (fix round 3, N1).
    function test_fast_ref_changes_subscribe_once() { // spec: APP-145
        const tries = []
        let core, detail
        for (let attempt = 0; attempt < 3 && !core; attempt++) {
            const [c, d] = make()
            const times = []
            for (const id of ["img_one", "img_two", "img_three"]) {
                d.assetRef = ws + "sketchbook/" + id
                times.push(Date.now())
                wait(20)
            }
            const subscribed = c.subscribed.slice()
            const calls = c.calls.length
            times.push(Date.now())
            const gaps = times.slice(1).map((t, i) => t - times[i])
            tries.push(gaps)
            if (gaps.every(g => g < 90)) {
                compare(subscribed, [], "nothing is followed within 100 ms of a change")
                compare(calls, 0)
                core = c
                detail = d
            }
        }
        verify(core, "every try overran: gaps " + JSON.stringify(tries))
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
    // Answers that are not this object's, or not an asset's detail (fix round 1, I1).
    function test_unrelated_and_non_object_answers() { // spec: APP-145
        const [core, detail] = loaded()
        // Another request's answer, of any shape, is left alone.
        core.callFinished("rq_someone_else", "[1, 2]")
        core.callFailed("rq_someone_else", "\"x\"")
        verify(detail.loaded)
        compare(detail.takes.rowCount(), 4)
        verify(detail.error === undefined)

        // Its own read answered with anything but a detail: a failed read, what is shown kept.
        const answers = ["[1, 2]", "null", "\"x\"", "{}", JSON.stringify(Shapes.tool({})),
                         JSON.stringify({structured: [1, 2]})]
        for (let i = 0; i < answers.length; i++) {
            core.emit(dockTopic, "event", {kind: "status"})
            tryVerify(() => gets(core).length === i + 2)
            core.callFinished(gets(core)[i + 1].id, answers[i])
            compare(detail.error.code, "core.bug", answers[i])
            verify(detail.loaded)
            compare(detail.takes.rowCount(), 4)
        }
        // A snapshot or a failure that is no detail, the same.
        core.emit(dockTopic, "snapshot", [1, 2])
        compare(detail.error.code, "core.bug")
        core.emit(dockTopic, "event", {kind: "status"})
        tryVerify(() => gets(core).length === answers.length + 2)
        core.callFailed(gets(core)[answers.length + 1].id, "[1, 2]")
        compare(detail.error.code, "core.bug")
        compare(detail.takes.rowCount(), 4)
    }

    // A thumbnail change tells the `thumb` role alone (I4).
    function test_a_thumbnail_change_tells_thumb_only() { // spec: APP-038
        const [core, detail] = loaded()
        Thumbs.core = core
        const watch = createTemporaryObject(changesComponent, tc, {target: detail.takes})
        const thumbAsks = () => core.calls.filter(c => c.kind === "appCall" && c.name === "app/thumbs.request")
        // Rows 1 to 3 in view; only row 3 is read, so only its path is asked and answered (B8).
        detail.takes.visibleRange(1, 3, 160, 100)
        compare(detail.takes.get(3).thumb.state, "pending")
        tryVerify(() => thumbAsks().length === 1)
        compare(thumbAsks()[0].args.items, [{path: base + "r_20261201_0900/y.png"}])
        watch.seen = []
        core.answerThumbs({[base + "r_20261201_0900/y.png"]: {state: "icon", media_kind: "image"}})
        tryVerify(() => watch.seen.length === 1)
        wait(50)
        compare(watch.seen, [[3, 3, [Qt.UserRole + 8]]], "the rows in view that show it, alone")
    }

    // A take that keeps its path and changes its hash is forgotten in the client and asked
    // again; an unchanged one is not (I4).
    function test_a_changed_file_is_asked_again() { // spec: APP-038
        const [core, detail] = loaded()
        Thumbs.core = core
        const yPath = base + "r_20261201_0900/y.png"
        const thumbAsks = () => core.calls.filter(c => c.kind === "appCall" && c.name === "app/thumbs.request")
        detail.takes.visibleRange(3, 3, 160, 100)
        detail.takes.get(3)
        tryVerify(() => thumbAsks().length === 1)
        core.answerThumbs({[yPath]: {state: "icon", media_kind: "image"}})
        compare(detail.takes.get(3).thumb.state, "icon")

        // The same file again: nothing is forgotten, nothing asked.
        core.emit(dockTopic, "event", {kind: "status"})
        tryVerify(() => gets(core).length === 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        wait(50)
        compare(detail.takes.get(3).thumb.state, "icon")
        compare(thumbAsks().length, 1)

        // Rewritten in place: forgotten, and asked again when read.
        const result = Shapes.assetGetResult("sketchbook", "img_dock")
        result.candidate_runs[2].files[2].sha256 = "c".repeat(64)
        core.emit(dockTopic, "event", {kind: "status"})
        tryVerify(() => gets(core).length === 3)
        core.respond(gets(core)[2].id, Shapes.tool(result))
        tryVerify(() => detail.takes.get(3).thumb.state === "pending")
        tryVerify(() => thumbAsks().length === 2)
        compare(thumbAsks()[1].args.items, [{path: yPath}])
    }

    // `trashed` gives up the read that is out; its late answer changes nothing (I4).
    function test_trashed_cancels_the_read_out() { // spec: APP-145
        const [core, detail] = loaded()
        core.emit(dockTopic, "event", {kind: "status"})
        tryVerify(() => gets(core).length === 2)
        const out = gets(core)[1].id
        core.emit(dockTopic, "event", {kind: "trashed", entry_id: "t_0001"})
        verify(core.cancelled.indexOf(out) >= 0, "the read out is cancelled")
        verify(detail.gone)
        core.callFinished(out, JSON.stringify({structured: Shapes.assetGetResult("sketchbook", "img_dock"),
                                               artifacts: [], summary_text: ""}))
        verify(detail.gone)
        compare(detail.takes.rowCount(), 0)
    }

    // A connection that becomes ready reads again while nothing is loaded (I4).
    function test_ready_reads_again() { // spec: APP-145
        const [core, detail] = make({assetRef: dockRef})
        tryVerify(() => gets(core).length === 1)
        core.respond(gets(core)[0].id, Shapes.refusal("core.unreachable", "The core is not running."))
        verify(!detail.loaded)
        compare(detail.error.code, "core.unreachable")
        core.applyState({connection: "connecting"})
        compare(gets(core).length, 1)
        core.applyState({connection: "ready"})
        compare(gets(core).length, 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        verify(detail.loaded)
        verify(detail.error === undefined)
        // Loaded: a reconnect reads nothing more (the topic's events keep it current).
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready"})
        compare(gets(core).length, 2)
    }

    // Another asset: the rows go at once (I4); the same asset under another ref keeps
    // everything (m2).
    function test_another_asset_clears_at_once_the_same_one_keeps() { // spec: APP-145
        const [core, detail] = loaded()
        const calls = core.calls.length
        for (const same of [dockRef + "@1.1.0", dockRef + "@1.0.0#sha256=" + "a".repeat(64), dockRef]) {
            detail.assetRef = same
            verify(detail.loaded, same)
            compare(detail.takes.rowCount(), 4)
            compare(core.subscribed, [dockTopic])
        }
        wait(150)
        compare(core.calls.length, calls, "nothing read again")
        compare(core.subscriberCount(dockTopic), 1)

        detail.assetRef = ws + "sketchbook/img_two"
        verify(!detail.loaded)
        compare(detail.takes.rowCount(), 0)
        compare(detail.versions.rowCount(), 0)
        compare(core.subscribed, [])
    }

    // `version(v)` asks nothing while hidden; a failed read is kept, as {error}, until a reset
    // (m3, N1).
    function test_version_while_hidden_and_after_a_failure() { // spec: APP-141
        const [core, detail] = loaded()
        const asks = () => core.calls.filter(c => c.name === "asset.get_version")
        detail.active = false
        verify(!detail.version("1.0.0"))
        compare(asks().length, 0, "no call while hidden")
        detail.active = true
        verify(!detail.version("1.0.0"))
        compare(asks().length, 1)

        // Failed: kept, as {error}, however often it is asked for.
        const read = spy(detail, "versionRead")
        core.respond(asks()[0].id, Shapes.refusal("core.unreachable", "The core is not running."))
        compare(read.count, 1)
        for (let i = 0; i < 3; i++)
            compare(detail.version("1.0.0").error.code, "core.unreachable")
        compare(asks().length, 1, "a failure is kept: no read again")
        // A reset (the connection ready again) drops it: the next ask reads.
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready"})
        compare(read.count, 2, "the dropped failure is told")
        verify(!detail.version("1.0.0"))
        verify(!detail.version("1.0.0"))
        compare(asks().length, 2, "one read out per version")
        // An answer that is no version is a failure too, and kept.
        core.callFinished(asks()[1].id, "[1, 2]")
        compare(detail.version("1.0.0").error.code, "core.bug")
        compare(detail.version("1.0.0").error.code, "core.bug")
        compare(asks().length, 2)
    }

    // The reviewer's loop (N1): panels that ask again on every `versionRead`, against a version
    // the core always refuses. Exactly one read, then exactly one more after each reset.
    function test_a_refused_version_is_read_once_until_a_reset() { // spec: APP-141
        const [core, detail] = loaded()
        const asks = () => core.calls.filter(c => c.name === "asset.get_version")
        const refused = new Set()
        const refuseAll = () => {
            for (const c of asks()) {
                if (!refused.has(c.id)) {
                    refused.add(c.id)
                    core.respond(c.id, Shapes.refusal("params.invalid", "No such version."))
                }
            }
        }
        createTemporaryObject(versionAsker, tc, {target: detail})
        createTemporaryObject(versionAsker, tc, {target: detail})
        createTemporaryObject(versionAsker, tc, {target: detail, times: 2})
        const settle = n => {
            for (let i = 0; i < 4; i++)
                refuseAll()
            compare(asks().length, n)
            compare(detail.version("9.9.9").error.code, "params.invalid")
            compare(asks().length, n)
        }

        verify(!detail.version("9.9.9"))
        compare(asks().length, 1)
        settle(1)

        // 1. A re-read lands (not the event itself).
        core.emit(dockTopic, "event", {kind: "status"})
        tryVerify(() => gets(core).length === 2)
        compare(asks().length, 1, "not at the event")
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        compare(asks().length, 2)
        settle(2)
        // ... or a snapshot.
        core.emit(dockTopic, "snapshot", Shapes.assetGetResult("sketchbook", "img_dock"))
        compare(asks().length, 3)
        settle(3)

        // 2. The connection becomes ready again.
        core.applyState({connection: "connecting"})
        compare(asks().length, 3)
        core.applyState({connection: "ready"})
        compare(asks().length, 4)
        settle(4)

        // 3. `active` turns on: one read, and the asset read it starts doesn't reset again.
        detail.active = false
        compare(detail.version("9.9.9").error.code, "params.invalid")
        detail.active = true
        compare(asks().length, 5)
        refuseAll()
        tryVerify(() => gets(core).length === 3)
        core.respond(gets(core)[2].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        settle(5)

        // 4. `assetRef` names another asset: its version is read when asked.
        detail.assetRef = ws + "sketchbook/img_two"
        compare(asks().length, 5)
        verify(!detail.version("9.9.9"))
        compare(asks().length, 6)
        compare(asks()[5].args.asset_id, "img_two")
        settle(6)
    }

    // The versions read follow the asset (N6): a re-read that lands drops them and tells each,
    // so a panel that still shows one reads it again, and one nobody asks for costs nothing.
    function test_versions_follow_the_asset() { // spec: APP-141
        const [core, detail] = loaded()
        const asks = () => core.calls.filter(c => c.name === "asset.get_version")
        const read = spy(detail, "versionRead")
        createTemporaryObject(versionAsker, tc, {target: detail, only: "1.1.0"})
        verify(!detail.version("1.0.0"))
        verify(!detail.version("1.1.0"))
        compare(asks().length, 2)
        core.respond(asks()[0].id, Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", "1.0.0")))
        core.respond(asks()[1].id, Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", "1.1.0")))
        compare(read.count, 2)
        compare(asks().length, 2, "cached")
        compare(detail.version("1.1.0").trust, {})

        // "Mark as trusted": the asset's event, then its re-read.
        core.emit(dockTopic, "event", {kind: "trust"})
        tryVerify(() => gets(core).length === 2)
        compare(read.count, 2, "nothing dropped at the event itself")
        compare(detail.version("1.0.0").version, "1.0.0")
        compare(asks().length, 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        compare(read.count, 4, "each dropped version told once")
        compare(read.signalArguments.slice(2).map(a => a[0]).sort(), ["1.0.0", "1.1.0"])
        compare(asks().length, 3, "read again: the version still asked for, alone")
        compare(asks()[2].args.version, "1.1.0")
        const trusted = Shapes.versionDetail("sketchbook", "img_dock", "1.1.0")
        trusted.trust = {"a.png": {by: "user"}}
        core.respond(asks()[2].id, Shapes.tool(trusted))
        compare(detail.version("1.1.0").trust, {"a.png": {by: "user"}})

        // Another event: 1.0.0, which nobody asked for again, is neither told nor read.
        core.emit(dockTopic, "event", {kind: "status"})
        tryVerify(() => gets(core).length === 3)
        core.respond(gets(core)[2].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        compare(read.signalArguments.slice(5).map(a => a[0]), ["1.1.0"])
        compare(asks().length, 4)
        compare(asks()[3].args.version, "1.1.0")
    }

    // A list's handler reads the new read everywhere but in the lists replaced after its own
    // (fix round 3, H1): `notesFor` from a `notes` change has the new text.
    function test_a_list_handler_reads_the_new_detail() { // spec: APP-145, APP-165
        const note = text => ({id: "n_00000001", target: {version: "1.1.0"}, text: text, state: "open",
                               by: {kind: "owner"}, utc: "2026-12-01T00:00:01Z"})
        const [core, detail] = loaded({notes: [note("old")]})
        const probe = createTemporaryObject(listProbe, tc, {
            target: detail.notes,
            look: kind => [kind, detail.notesFor(JSON.stringify({version: "1.1.0"}))[0].text,
                           detail.notes.get(0).text]
        })
        core.emit(dockTopic, "event", {kind: "notes_changed"})
        tryVerify(() => gets(core).length === 2)
        core.respond(gets(core)[1].id,
                     Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock", {notes: [note("new")]})))
        compare(probe.seen, [["dataChanged", "new", "new"]])
    }

    // Another asset: a `notes` reset sees the new asset's (empty) detail, no old notes (H1).
    function test_a_reset_handler_sees_the_new_asset() { // spec: APP-145, APP-165
        const [core, detail] = loaded({notes: [{id: "n_00000001", target: {version: "1.1.0"}, text: "t",
                                                state: "open", by: {kind: "owner"}, utc: "2026-12-01T00:00:01Z"}]})
        const probe = createTemporaryObject(listProbe, tc, {
            target: detail.notes,
            look: kind => [kind, detail.notes.rowCount(), detail.notesFor(JSON.stringify({version: "1.1.0"})).length,
                           detail.summary ? detail.summary.asset_id : undefined, detail.loaded]
        })
        detail.assetRef = ws + "sketchbook/img_two"
        compare(probe.seen, [["modelReset", 0, 0, undefined, false]])
    }

    // A handler that changes `assetRef` from inside a list's signal (N5): the outer read stops
    // replacing lists, so it ends on the new asset.
    function test_a_handler_that_changes_the_asset_ends_on_it() { // spec: APP-145
        const [core, detail] = loaded()
        let fired = false
        createTemporaryObject(listProbe, tc, {
            target: detail.versions,
            look: kind => {
                if (!fired) {
                    fired = true
                    detail.assetRef = ws + "sketchbook/img_two"
                }
                return kind
            }
        })
        // A snapshot whose versions change: `versions` is reset first.
        core.emit(dockTopic, "snapshot", Shapes.assetGetResult("sketchbook", "img_dock", {versions: []}))
        verify(fired)
        compare(detail.assetRef, ws + "sketchbook/img_two")
        verify(!detail.loaded)
        for (const list of [detail.versions, detail.takes, detail.notes, detail.timeline, detail.uses,
                            detail.usedBy, detail.files])
            compare(list.rowCount(), 0)
        verify(!detail.summary || detail.summary.asset_id === undefined)
        tryVerify(() => gets(core).length === 2)
        compare(gets(core)[1].args.asset_id, "img_two")
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_two")))
        verify(detail.loaded)
        compare(detail.summary.asset_id, "img_two")
        compare(detail.takes.rowCount(), 4)
    }

    // A version read given up when the panel is hidden is told once when it is shown again; its
    // late answer is ignored and the next ask reads again (fix round 3, M1).
    function test_a_version_read_given_up_is_told_once() { // spec: APP-141
        const [core, detail] = loaded()
        const asks = () => core.calls.filter(c => c.name === "asset.get_version")
        const read = spy(detail, "versionRead")
        verify(!detail.version("1.0.0"))
        const first = asks()[0].id
        detail.active = false
        verify(core.cancelled.indexOf(first) >= 0)
        detail.active = true
        compare(gets(core).length, 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        compare(read.count, 1)
        compare(read.signalArguments[0][0], "1.0.0")
        core.callFinished(first, JSON.stringify(Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", "1.0.0"))))
        compare(read.count, 1, "the late answer is ignored")
        verify(!detail.version("1.0.0"))
        compare(asks().length, 2, "asked again")
    }

    // A version read out when a re-read lands is given up and told once; its late answer, after,
    // is not kept (M1).
    function test_a_version_read_out_across_a_reread_is_told_once() { // spec: APP-141
        const [core, detail] = loaded()
        const asks = () => core.calls.filter(c => c.name === "asset.get_version")
        const read = spy(detail, "versionRead")
        verify(!detail.version("1.0.0"))
        const first = asks()[0].id
        core.emit(dockTopic, "event", {kind: "trust"})
        tryVerify(() => gets(core).length === 2)
        compare(read.count, 0, "not at the event")
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        compare(read.count, 1)
        verify(core.cancelled.indexOf(first) >= 0)
        core.callFinished(first, JSON.stringify(Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", "1.0.0"))))
        compare(read.count, 1, "the late answer is ignored")
        verify(!detail.version("1.0.0"), "not kept")
        compare(asks().length, 2)
        core.respond(asks()[1].id, Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", "1.0.0")))
        compare(read.count, 2)
        compare(detail.version("1.0.0").version, "1.0.0")
    }

    // `reload()`: a way to try again (fix round 3, L1).
    function test_reload_reads_again() { // spec: APP-145
        const [core, detail] = make({assetRef: dockRef})
        tryVerify(() => gets(core).length === 1)
        core.respond(gets(core)[0].id, Shapes.refusal("store.io", "The file is busy."))
        verify(!detail.loaded)
        compare(detail.error.code, "store.io")
        detail.reload()
        compare(gets(core).length, 2)
        detail.reload()
        compare(gets(core).length, 2, "a read out: no second one")
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        verify(detail.loaded)
        verify(detail.error === undefined)
        wait(50)
        compare(gets(core).length, 2, "and none after it")
        // Hidden, or with no asset: nothing.
        detail.active = false
        detail.reload()
        compare(gets(core).length, 2)
        detail.active = true
        compare(gets(core).length, 3)
        core.respond(gets(core)[2].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        detail.assetRef = ""
        detail.reload()
        compare(gets(core).length, 3)
    }

    // A snapshot replaces every list and property, with no read (L4).
    function test_a_snapshot_replaces_the_lists_and_properties() { // spec: APP-145
        const [core, detail] = loaded()
        const result = Shapes.assetGetResult("sketchbook", "img_dock", {
            status: "draft", proposed_bump: "patch",
            next_versions: {major: "2.0.0", minor: "1.2.0", patch: "1.1.2"},
            versions: [{version: "1.0.0", ref: dockRef + "@1.0.0", legacy: false}],
            status_log: [{from: "planned", to: "draft", by: "core", utc: "2026-11-01T09:00:00Z"}],
            uses: [], used_by: [], files: [{path: "v1.0.0/a.png", state: "ok"}],
            notes: [{id: "n_00000001", target: {version: "1.0.0"}, text: "t", state: "open",
                     by: {kind: "owner"}, utc: "2026-12-01T00:00:01Z"}]
        })
        result.candidate_runs[2].files[2].flag = "reject"
        const summaryChanged = spy(detail, "summaryChanged")
        core.emit(dockTopic, "snapshot", result)
        compare(summaryChanged.count, 1, "a binding to summary is told")
        compare(detail.summary.status, "draft")
        compare(detail.proposedBump, "patch")
        compare(detail.nextVersions.patch, "1.1.2")
        compare(detail.versions.rowCount(), 1)
        compare(detail.timeline.rowCount(), 1)
        compare(detail.uses.rowCount(), 0)
        compare(detail.usedBy.rowCount(), 0)
        compare(detail.files.rowCount(), 1)
        compare(detail.notes.rowCount(), 1)
        compare(detail.takes.get(3).flag, "reject")
        verify(detail.loaded)
        compare(gets(core).length, 1, "no read")
    }

    // `updated()` comes once a read, after everything is that read: a read that changes several
    // lists, one that changes only a note's text, a snapshot, and a failed read (fix round 4).
    function test_updated_once_everything_is_the_new_read() { // spec: APP-145, APP-165
        const [core, detail] = loaded()
        const lists = [detail.versions, detail.takes, detail.timeline, detail.uses, detail.usedBy,
                       detail.files, detail.notes]
        const look = () => ({
            status: detail.summary.status,
            note: detail.notesFor(JSON.stringify({version: "1.0.0"})).map(n => n.text),
            counts: lists.map(l => l.rowCount()),
            error: detail.error === undefined ? "" : detail.error.code
        })
        const before = look()
        const probe = createTemporaryObject(updatedProbe, tc, {target: detail, look: look})
        const result = text => Shapes.assetGetResult("sketchbook", "img_dock", {
            status: "draft",
            versions: [{version: "1.0.0", ref: dockRef + "@1.0.0", legacy: false}],
            status_log: [{from: "planned", to: "draft", by: "core", utc: "2026-11-01T09:00:00Z"}],
            uses: [], used_by: [], files: [{path: "v1.0.0/a.png", state: "ok"}],
            notes: [{id: "n_00000001", target: {version: "1.0.0"}, text: text, state: "open",
                     by: {kind: "owner"}, utc: "2026-12-01T00:00:01Z"}]
        })
        let n = 1
        const reread = (answer) => {
            core.emit(dockTopic, "event", {kind: "notes_changed"})
            tryVerify(() => gets(core).length === n + 1)
            core.respond(gets(core)[n].id, answer)
            n++
        }

        // Several lists change.
        reread(Shapes.tool(result("a")))
        const counts = [1, 4, 1, 0, 0, 1, 1]
        verify(before.counts.filter((c, i) => c !== counts[i]).length >= 3, "several lists change")
        compare(probe.seen, [{status: "draft", note: ["a"], counts: counts, error: ""}])

        // Only a note's text.
        reread(Shapes.tool(result("b")))
        compare(probe.seen.length, 2)
        compare(probe.seen[1], {status: "draft", note: ["b"], counts: counts, error: ""})

        // A snapshot.
        const snap = result("c")
        snap.status = "review"
        core.emit(dockTopic, "snapshot", snap)
        compare(probe.seen.length, 3)
        compare(probe.seen[2], {status: "review", note: ["c"], counts: counts, error: ""})

        // A failed read: `error` is set, what is shown kept.
        reread(Shapes.refusal("store.io", "The file is busy."))
        compare(probe.seen.length, 4)
        compare(probe.seen[3], {status: "review", note: ["c"], counts: counts, error: "store.io"})
    }

    // A handler that changes `assetRef` from a list's `modelReset`: one `updated()`, for the asset
    // it ended on; none for the read it overtook (fix round 4).
    function test_a_nested_asset_change_says_updated_once() { // spec: APP-145
        const [core, detail] = loaded()
        const probe = createTemporaryObject(updatedProbe, tc, {
            target: detail,
            look: () => [detail.assetRef.split("/").pop(), detail.loaded,
                         detail.summary ? detail.summary.asset_id : undefined, detail.versions.rowCount()]
        })
        const signals = createTemporaryObject(signalLog, tc, {target: detail})
        let fired = false
        createTemporaryObject(listProbe, tc, {
            target: detail.versions,
            look: kind => {
                if (!fired) {
                    fired = true
                    detail.assetRef = ws + "sketchbook/img_two"
                }
                return kind
            }
        })
        core.emit(dockTopic, "snapshot", Shapes.assetGetResult("sketchbook", "img_dock", {versions: []}))
        verify(fired)
        compare(probe.seen, [["img_two", false, undefined, 0]])
        // Each property that changed is told once, the overtaken read's and the clearing's
        // merged (fix round 5, C6).
        compare(signals.log, ["summaryChanged", "nextVersionsChanged", "proposedBumpChanged", "autoPickChanged",
                              "loadedChanged", "updated"])
        tryVerify(() => gets(core).length === 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_two")))
        compare(probe.seen.length, 2)
        compare(probe.seen[1].slice(0, 3), ["img_two", true, "img_two"])
    }

    // A new `core`: the versions read of the old one, and its failures, are dropped and told once
    // each, and asked of the new one (fix round 4).
    function test_a_new_core_drops_the_versions_read() { // spec: APP-141
        const [core, detail] = loaded()
        const asks = c => c.calls.filter(x => x.name === "asset.get_version")
        verify(!detail.version("1.0.0"))
        verify(!detail.version("1.1.0"))
        core.respond(asks(core)[0].id, Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", "1.0.0")))
        core.respond(asks(core)[1].id, Shapes.refusal("store.io", "The file is busy."))
        compare(detail.version("1.0.0").version, "1.0.0")
        compare(detail.version("1.1.0").error.code, "store.io")
        const read = spy(detail, "versionRead")
        const other = createTemporaryObject(fakeComponent, tc)
        detail.core = other
        compare(read.signalArguments.map(a => a[0]).sort(), ["1.0.0", "1.1.0"])
        verify(!detail.version("1.0.0"))
        verify(!detail.version("1.1.0"))
        compare(asks(other).map(x => x.args.version).sort(), ["1.0.0", "1.1.0"])
        compare(asks(core).length, 2, "nothing more of the old core")
    }

    // A versions cache of `versions` on `detail`, read from `core`.
    function cacheVersions(core, detail, versions) {
        const asks = () => core.calls.filter(c => c.name === "asset.get_version")
        for (const v of versions) {
            verify(!detail.version(v))
            core.respond(asks()[asks().length - 1].id, Shapes.tool(Shapes.versionDetail("sketchbook", "img_dock", v)))
            compare(detail.version(v).version, v)
        }
    }

    // A snapshot whose takes x.exr and y.png both change (rows 2 and 3).
    function twoTakesChanged() {
        const result = Shapes.assetGetResult("sketchbook", "img_dock")
        result.candidate_runs[2].files[0].flag = "reject"
        result.candidate_runs[2].files[2].flag = "reject"
        return result
    }

    // A `core` change from inside a show's signals: `versionRead` waits until the show has said
    // `updated()`, and the version is told once (fix round 5, L5).
    function test_a_core_change_inside_a_show_tells_after_updated() { // spec: APP-141
        const [core, detail] = loaded()
        cacheVersions(core, detail, ["1.0.0"])
        const signals = createTemporaryObject(signalLog, tc, {target: detail})
        createTemporaryObject(versionAsker, tc, {target: detail})
        const other = createTemporaryObject(fakeComponent, tc)
        let fired = false
        createTemporaryObject(listProbe, tc, {
            target: detail.takes,
            look: kind => {
                if (!fired) {
                    fired = true
                    detail.core = other
                }
                return kind
            }
        })
        core.emit(dockTopic, "snapshot", twoTakesChanged())
        verify(fired)
        compare(signals.log, ["updated", "versionRead:1.0.0"])
        verify(!detail.version("1.0.0"))
        compare(other.calls.filter(c => c.name === "asset.get_version").length, 1, "asked of the new core")
    }

    // The same with `active` turned off and on from the handler (L5).
    function test_active_off_and_on_inside_a_show_tells_after_updated() { // spec: APP-141
        const [core, detail] = loaded()
        cacheVersions(core, detail, ["1.0.0"])
        const signals = createTemporaryObject(signalLog, tc, {target: detail})
        let fired = false
        createTemporaryObject(listProbe, tc, {
            target: detail.takes,
            look: kind => {
                if (!fired) {
                    fired = true
                    detail.active = false
                    detail.active = true
                }
                return kind
            }
        })
        core.emit(dockTopic, "snapshot", twoTakesChanged())
        verify(fired)
        compare(signals.log, ["updated", "versionRead:1.0.0"])
    }

    // A `versionRead` handler that changes `assetRef` ends the telling: the old asset's other
    // versions are not told on the new asset, and none of the new asset is asked for them (L6).
    function test_a_version_handler_that_changes_the_asset_ends_the_telling() { // spec: APP-141
        const [core, detail] = loaded()
        cacheVersions(core, detail, ["1.0.0", "1.1.0"])
        const told = []
        createTemporaryObject(versionHook, tc, {
            target: detail,
            hook: v => {
                told.push([v, detail.assetRef.split("/").pop()])
                if (told.length === 1)
                    detail.assetRef = ws + "sketchbook/img_two"
                else
                    detail.version(v)
            }
        })
        core.emit(dockTopic, "snapshot", Shapes.assetGetResult("sketchbook", "img_dock"))
        compare(told, [["1.0.0", "img_dock"]])
        compare(core.calls.filter(c => c.name === "asset.get_version" && c.args.asset_id === "img_two").length, 0)
    }

    // `versionRead` comes after `updated()` when a read lands (C13).
    function test_version_read_comes_after_updated() { // spec: APP-141, APP-145
        const [core, detail] = loaded()
        cacheVersions(core, detail, ["1.0.0"])
        const signals = createTemporaryObject(signalLog, tc, {target: detail})
        core.emit(dockTopic, "event", {kind: "trust"})
        tryVerify(() => gets(core).length === 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        compare(signals.log, ["updated", "versionRead:1.0.0"])
    }

    // `reload()` with a core that isn't ready does nothing; the core becoming ready reads (C10).
    function test_reload_waits_for_a_ready_core() { // spec: APP-145
        const [core, detail] = make({assetRef: dockRef})
        tryVerify(() => gets(core).length === 1)
        core.respond(gets(core)[0].id, Shapes.refusal("store.io", "The file is busy."))
        verify(!detail.loaded)
        const updated = spy(detail, "updated")
        core.connection = "connecting"
        detail.reload()
        compare(gets(core).length, 1, "no read")
        compare(updated.count, 0)
        core.connection = "ready"
        compare(gets(core).length, 2, "the normal path reads")
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_dock")))
        verify(detail.loaded)
        compare(updated.count, 1)
    }

    // `assetRef` changed from a `dataChanged` handler of a list with two changed rows: the outer
    // replace tells no more rows, and what is shown is the new asset's (C12).
    function test_an_asset_change_from_a_row_change_ends_the_rows_told() { // spec: APP-145
        const [core, detail] = loaded()
        const rowsSeen = []
        createTemporaryObject(listProbe, tc, {
            target: detail.takes,
            look: kind => {
                rowsSeen.push([kind, detail.assetRef.split("/").pop()])
                if (rowsSeen.length === 1)
                    detail.assetRef = ws + "sketchbook/img_two"
                return kind
            }
        })
        core.emit(dockTopic, "snapshot", twoTakesChanged())
        compare(rowsSeen, [["dataChanged", "img_dock"], ["modelReset", "img_two"]])
        compare(detail.takes.rowCount(), 0)
        tryVerify(() => gets(core).length === 2)
        core.respond(gets(core)[1].id, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_two")))
        compare(detail.summary.asset_id, "img_two")
        compare(detail.takes.get(2).flag, "pick", "img_two's own rows")
    }

    // The lists are replaced in the documented order, `notes` last (C1).
    function test_the_lists_are_replaced_in_order() { // spec: APP-145
        const [core, detail] = loaded()
        const order = []
        const names = ["versions", "takes", "timeline", "uses", "usedBy", "files", "notes"]
        for (const name of names)
            createTemporaryObject(listProbe, tc, {
                target: detail[name],
                look: kind => {
                    if (order.indexOf(name) < 0)
                        order.push(name)
                    return kind
                }
            })
        const result = Shapes.assetGetResult("sketchbook", "img_dock", {
            versions: [{version: "1.0.0", ref: dockRef + "@1.0.0", legacy: false}],
            status_log: [{from: "planned", to: "draft", by: "core", utc: "2026-11-01T09:00:00Z"}],
            uses: [], used_by: [], files: [{path: "v1.0.0/a.png", state: "ok"}],
            notes: [{id: "n_00000001", target: {version: "1.0.0"}, text: "t", state: "open",
                     by: {kind: "owner"}, utc: "2026-12-01T00:00:01Z"}]
        })
        result.candidate_runs[2].files[2].flag = "reject"
        core.emit(dockTopic, "snapshot", result)
        compare(order, names)
    }

    // Every role of the `notes` model, for one note of each kind (m5), and a version's list
    // with its files (I3).
    function test_notes_model_roles() { // spec: APP-163, APP-165
        const by = kind => ({kind: kind})
        const [core, detail] = loaded({notes: [
            {id: "n_00000001", target: {version: "1.1.0"}, text: "on the display file", state: "open",
             by: by("owner"), utc: "2026-12-01T00:00:01Z", region: {kind: "point", x: 0.25, y: 0.5}},
            {id: "n_00000002", target: {version: "1.1.0", file: "b_mask.png"}, text: "on another file",
             state: "open", by: by("claude_code"), utc: "2026-12-01T00:00:02Z", counted: false, untrusted: true},
            {id: "n_00000003", target: {version: "1.0.0", file: "a_cut.png"}, text: "carried forward",
             state: "open", by: by("owner"), utc: "2026-12-01T00:00:03Z",
             region: {kind: "rect", x: 0.1, y: 0.2, w: 0.3, h: 0.4}},
            {id: "n_00000004", target: {run_id: "r_20261201_0900", file: "y.png"}, text: "on a take",
             state: "resolved", by: by("director"), utc: "2026-12-01T00:00:04Z",
             region: {kind: "point", x: 1e308, y: -5}},
        ]})
        const roles = r => ({id: r.id, text: r.text, state: r.state, by_kind: r.by_kind, untrusted: r.untrusted,
                             counted: r.counted, region: r.region, from_version: r.from_version, file: r.file,
                             version: r.version, run_id: r.run_id, utc: r.utc})
        const model = rows(detail.notes)
        compare(Object.keys(model[0]).sort(), ["by_kind", "counted", "file", "from_version", "id", "region",
                                               "run_id", "state", "text", "untrusted", "utc", "version"])
        compare(model.map(roles), [
            {id: "n_00000001", text: "on the display file", state: "open", by_kind: "owner", untrusted: false,
             counted: true, region: {kind: "point", x: 0.25, y: 0.5}, from_version: "", file: "",
             version: "1.1.0", run_id: "", utc: "2026-12-01T00:00:01Z"},
            {id: "n_00000002", text: "on another file", state: "open", by_kind: "claude_code", untrusted: true,
             counted: false, region: undefined, from_version: "", file: "b_mask.png",
             version: "1.1.0", run_id: "", utc: "2026-12-01T00:00:02Z"},
            {id: "n_00000003", text: "carried forward", state: "open", by_kind: "owner", untrusted: false,
             counted: true, region: {kind: "rect", x: 0.1, y: 0.2, w: 0.3, h: 0.4}, from_version: "",
             file: "a_cut.png", version: "1.0.0", run_id: "", utc: "2026-12-01T00:00:03Z"},
            // A region outside the picture is dropped (m4): a whole-file note.
            {id: "n_00000004", text: "on a take", state: "resolved", by_kind: "director", untrusted: true,
             counted: true, region: undefined, from_version: "", file: "y.png",
             version: "", run_id: "r_20261201_0900", utc: "2026-12-01T00:00:04Z"},
        ])

        // On 1.1.0: every note shown there, on every file, carried ones marked.
        const onVersion = detail.notesFor(JSON.stringify({version: "1.1.0"}))
        compare(onVersion.map(n => [n.id, n.file, n.from_version]),
                [["n_00000001", "", ""], ["n_00000002", "b_mask.png", ""], ["n_00000003", "a_cut.png", "1.0.0"]])
        // A view of the display file, named or "" (N3), pins the notes whose `file` is "".
        compare(detail.notesFor(JSON.stringify({version: "1.1.0", file: "b.png"})).map(n => n.id), ["n_00000001"])
        compare(detail.notesFor(JSON.stringify({version: "1.1.0", file: ""})).map(n => n.id), ["n_00000001"])
        compare(detail.notesFor(JSON.stringify({version: "1.1.0", file: "B_MASK.PNG"})).map(n => n.id),
                ["n_00000002"])
        // 1.0.0's note on a_cut.png names 1.0.0's file: listed above, pinned on no file of 1.1.0
        // (N2); on 1.0.0 it is pinned on its file.
        compare(detail.notesFor(JSON.stringify({version: "1.1.0", file: "A_CUT.PNG"})), [])
        compare(detail.notesFor(JSON.stringify({version: "1.0.0", file: "A_CUT.PNG"})).map(n => n.id),
                ["n_00000003"])
    }
}
