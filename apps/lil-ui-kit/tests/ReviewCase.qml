// What the tests of Review's large pictures share (tst_review_large.qml, and tst_picture_window.qml): the
// panel in a window of its own at the shell's 1280 x 800, on an asset with two open rounds, in the
// core's own shapes (CoreShapes.js). Each of those files has this as its root and gives it a name; no
// test stands here.
import QtQuick
import Lilith.UiKit
import "CoreShapes.js" as Shapes

LargePictureCase {
    id: tc

    // Round 1 is signed off; rounds 2 and 3 are open.
    readonly property string r1: "r_20261101_0900"
    readonly property string r2: "r_20261120_0900"
    readonly property string r3: "r_20261201_0900"

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property string stateDir: ""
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
                stateDir: host.stateDir
            }
        }
    }

    // ---- the panel ----------------------------------------------------------------------------

    // {core, host, panel}; `size` the window's {width, height}.
    function makePanel(stateDir, size) {
        return makeHost(hostComponent, Object.assign({stateDir: stateDir || ""}, size || {}))
    }

    // The panel on `img_dock`, its read answered with `answer` (else `twoRounds`), the grid shown with
    // the keyboard.
    function review(stateDir, size, answer) {
        const t = makePanel(stateDir, size)
        t.panel.showView({ref: ref("img_dock"), view: "grid"}, true)
        answerRead(t, answer || twoRounds("img_dock"))
        answerThumbs(t.core)
        if (t.panel.hasOpenRound)
            tryVerify(() => t.panel.grid.activeFocus, 2000, "the grid has the keyboard")
        return t
    }

    // `view` shown with the keyboard.
    function show(t, view) {
        t.panel.showView({ref: ref("img_dock"), view: view}, true)
        tryVerify(() => t.panel.activeFocus && (view === "grid" ? t.panel.grid : t.panel[view]), 2000, view + " shows")
        settle(t)
    }

    function answerRead(t, answer) {
        tryVerify(() => open(t.core, "asset.get").length === 1, 3000, "the asset is read")
        t.core.respond(open(t.core, "asset.get")[0].id, answer)
        wait(20)
    }

    // ---- the asset ----------------------------------------------------------------------------

    // A round of `n` takes; `flags` and `ratings` by take.
    function round(runId, created, n, flags, ratings, extra) {
        const files = []
        for (let t = 1; t <= n; ++t) {
            const f = {take: t, primary: true}
            if (flags && flags[t])
                f.flag = flags[t]
            if (ratings && ratings[t])
                f.rating = ratings[t]
            files.push(Shapes.runFile(runId, "t" + t + ".png", f))
        }
        return Shapes.candidateRun(runId, "open", created, files, extra)
    }

    function detailOf(id, runs, over) {
        const signed = Shapes.candidateRun(r1, "selected", "2026-11-01T09:00:00Z", [Shapes.runFile(r1, "a.png")],
                                           {selected: ["a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}})
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id),
                                         {candidate_runs: [signed].concat(runs), version: "1.0.0", approved_version: "1.0.0"},
                                         over || {}))
    }

    // Round 2: four takes (take 3 picked and rated 4); round 3: two takes. `flags` of round 2.
    function twoRounds(id, flags) {
        return detailOf(id, [round(r2, "2026-11-20T09:00:00Z", 4, flags || {3: "pick"}, {3: 4}, {qa: {"t1.png": {size: "pass"}}}),
                             round(r3, "2026-12-01T09:00:00Z", 2)])
    }

    // No open round, 1.0.0 approved with its display file.
    function sealedOnly(id) {
        return detailOf(id, [], {display: {path: "projects/p/assets/" + id + "/v1.0.0/a.png", sha256: "a".repeat(64),
                                           media_kind: "image"}})
    }

    function takePath(runId, take) {
        return "projects/p/assets/img_dock/candidates/" + runId + "/t" + take + ".png"
    }

    function current(t) {
        return [t.panel.grid.currentRunId, t.panel.grid.currentTake]
    }

    // The picture in the cell of run `runId`'s take `take`.
    function picture(t, runId, take) {
        const cell = t.panel.grid.cellOf(runId, take)
        verify(cell, "the cell of take " + take)
        return find(cell, "takePicture")
    }
}
