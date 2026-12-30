// Review opened at one round (plan FP; Appendix J "Review"): `showView`'s `run`, which the Generate
// panel's "Open in Review" sends. The round is shown from its heading with its first take current,
// once the asset's read holds it; a round that never comes is said and forgotten; anything else you
// open meanwhile ends the wait; and without `run`, or with one that isn't text, the grid keeps its
// current take and its place. The panel runs in a window of its own at the shell's 1280 x 800, on
// FakeCore and the core's own shapes (CoreShapes.js).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "ReviewRun"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"

    Component {
        id: fakeComponent
        FakeCore {
            project: "p"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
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

    function cleanup() {
        Thumbs.core = null
    }

    function ref(id) {
        return ws + "p/" + id
    }

    function runId(n) {
        return "r_20261201_09" + String(n).padStart(2, "0")
    }

    // `asset.get`'s answer for `id` with rounds 1 to `n`, all open, of 8 takes each.
    function rounds(id, n) {
        const runs = []
        for (let i = 1; i <= n; ++i) {
            const files = []
            for (let t = 1; t <= 8; ++t)
                files.push(Shapes.runFile(runId(i), "t" + t + ".png", {take: t, primary: true}))
            runs.push(Shapes.candidateRun(runId(i), "open", "2026-12-01T09:" + String(i).padStart(2, "0") + ":00Z", files))
        }
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id), {candidate_runs: runs}))
    }

    function makePanel() {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        verify(host, "the panel's window")
        return {core: core, panel: host.panel}
    }

    function reads(core) {
        return core.calls.filter(c => c.name === "asset.get" && (c.id in core._open))
    }

    // Answers the asset's read that is out (waiting for one) with `answer`.
    function answerRead(t, answer) {
        tryVerify(() => reads(t.core).length === 1, 3000, "the asset is read")
        t.core.respond(reads(t.core)[0].id, answer)
        wait(20)
    }

    function current(t) {
        return [t.panel.grid.currentRunId, t.panel.grid.currentTake]
    }

    // Where round `n`'s heading stands below the grid's top edge.
    function headingY(t, n) {
        const grid = t.panel.grid
        const item = grid.itemAtIndex(n - 1)
        return item ? item.mapToItem(grid, 0, 0).y : NaN
    }

    function lineOf(t) {
        return t.panel.message.text
    }

    function test_the_round_is_shown_once_the_asset_is_read() { // spec: APP-161, APP-112
        const t = makePanel()
        t.panel.showView({ref: ref("img_dock"), view: "grid", run: runId(5)}, true)
        answerRead(t, rounds("img_dock", 6))
        tryCompare(t.panel.grid, "currentRunId", runId(5))
        compare(current(t), [runId(5), 1])
        const y = headingY(t, 5)
        verify(y >= 0 && y <= Theme.spacing * 2, "round 5 stands at the top: " + y)
        compare(lineOf(t), "")
        // Its takes are those the keys act on, and a later read moves nothing.
        t.panel.grid.move(1)
        t.panel.detail.reload()
        answerRead(t, rounds("img_dock", 6))
        compare(current(t), [runId(5), 2])
    }

    function test_a_round_the_shown_asset_doesnt_hold_yet_is_waited_for() { // spec: APP-161
        const t = makePanel()
        t.panel.showView({ref: ref("img_dock"), view: "grid"}, true)
        answerRead(t, rounds("img_dock", 1))
        compare(current(t), [runId(1), 1])
        // The round was recorded a moment ago: the panel reads the asset again for it.
        t.panel.showView({ref: ref("img_dock"), view: "grid", run: runId(2)}, true)
        answerRead(t, rounds("img_dock", 1))
        compare(current(t), [runId(1), 1])
        answerRead(t, rounds("img_dock", 2))
        tryCompare(t.panel.grid, "currentRunId", runId(2))
        compare(current(t), [runId(2), 1])
        compare(lineOf(t), "")
        compare(reads(t.core).length, 0, "nothing more is read")
    }

    function test_a_round_that_never_comes_is_said_and_forgotten() { // spec: APP-161
        const t = makePanel()
        t.panel.showView({ref: ref("img_dock"), view: "grid", run: runId(9)}, true)
        for (let i = 0; i < 3; ++i)
            answerRead(t, rounds("img_dock", 2))
        tryVerify(() => lineOf(t) !== "", 2000, "the line says it")
        compare(lineOf(t), "That round isn't open any more.")
        compare(current(t), [runId(1), 1])
        compare(reads(t.core).length, 0, "nothing more is read")
        // It isn't waited for any longer.
        t.panel.detail.reload()
        answerRead(t, rounds("img_dock", 9))
        compare(current(t), [runId(1), 1])
    }

    function test_a_failed_read_keeps_the_wait() { // spec: APP-161
        const t = makePanel()
        t.panel.showView({ref: ref("img_dock"), view: "grid", run: runId(2)}, true)
        answerRead(t, Shapes.refusal("store.io", "The asset could not be read."))
        compare(lineOf(t), "")
        t.panel.detail.reload()
        answerRead(t, rounds("img_dock", 2))
        tryCompare(t.panel.grid, "currentRunId", runId(2))
    }

    function test_what_you_open_meanwhile_ends_the_wait_data() {
        return [{tag: "another asset", then: {ref: ref("img_gate"), view: "grid"}, id: "img_gate"},
                {tag: "the same asset without a round", then: {ref: ref("img_dock"), view: "grid"}, id: "img_dock"},
                {tag: "another view", then: {view: "grid"}, id: "img_dock"}]
    }

    function test_what_you_open_meanwhile_ends_the_wait(row) { // spec: APP-161
        const t = makePanel()
        t.panel.showView({ref: ref("img_dock"), view: "grid", run: runId(2)}, true)
        tryVerify(() => reads(t.core).length === 1, 3000, "the asset is read")
        t.panel.showView(row.then, true)
        tryVerify(() => reads(t.core).some(c => c.args.asset_id === row.id), 3000, "the asset shown is read")
        for (const c of reads(t.core))
            t.core.respond(c.id, rounds(c.args.asset_id, 3))
        tryCompare(t.panel.grid, "currentRunId", runId(1))
        wait(50)
        compare(current(t), [runId(1), 1])
        compare(lineOf(t), "")
    }

    function test_without_a_round_the_grid_stays_as_it_is_data() {
        return [{tag: "none", arg: {}}, {tag: "null", arg: {run: null}}, {tag: "empty", arg: {run: ""}},
                {tag: "not text", arg: {run: 5}}]
    }

    function test_without_a_round_the_grid_stays_as_it_is(row) { // spec: APP-161, APP-112
        const t = makePanel()
        t.panel.showView({ref: ref("img_dock"), view: "grid"}, true)
        answerRead(t, rounds("img_dock", 6))
        t.panel.grid.choose(runId(4), 3, false)
        const y = t.panel.grid.contentY
        t.panel.showView(Object.assign({ref: ref("img_dock"), view: "grid"}, row.arg), true)
        wait(50)
        compare(current(t), [runId(4), 3])
        compare(t.panel.grid.contentY, y)
        compare(reads(t.core).length, 0, "nothing is read for it")
        compare(lineOf(t), "")
    }
}
