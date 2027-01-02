// Review's Survey view (APP-142, APP-143, APP-145, APP-156; P4c-R14, P4c-R16; Appendix J "Review",
// "Thumbnails in the panels"): the Grid's current round's takes that aren't rejected, at most nine,
// and a line past nine; the set made when Survey opens and when the current round changes, nothing
// filling in; the layouts by count; plain arrows, Home, End and a click moving the active cell,
// which is the Grid's current take; X (and Shift+X) rejecting the active take with
// `review_view: "survey"`, the cell leaving on the detail's re-read and not at the key press, the
// active cell after it; a key before the view settles after a re-read marking nothing; the last
// cell leaving; a take rejected from outside leaving; sign-off from the bar; the large sizes only,
// one each, none of 4096 at 1280 x 800, nothing while Survey isn't shown; the accessibility walk.
// The panel runs in a window of its own at the shell's 1280 x 800, on FakeCore and the core's own
// shapes (CoreShapes.js), with the real Thumbs answered with PNGs made here.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "ReviewSurvey"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string r1: "r_20261101_0900"
    readonly property string r2: "r_20261120_0900"
    readonly property string r3: "r_20261201_0900"
    readonly property string sha: "c".repeat(64)

    property var png: ({})

    Component {
        id: fakeComponent
        FakeCore {
            project: "p"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
    }

    Component {
        id: selectionComponent
        Selection {}
    }

    Component {
        id: shellComponent
        QtObject {
            property var opened: []
            function openPanelOn(id, method, arg, focus) {
                opened = opened.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property string stateDir: ""
            readonly property alias panel: panel
            readonly property alias outside: outside
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            Item {
                id: outside
                width: 1
                height: 1
            }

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

    Window {
        id: maker
        visible: true
        width: 100
        height: 100
        Rectangle {
            id: canvas
            width: 64
            height: 64
            gradient: Gradient {
                GradientStop { position: 0; color: "#9ece6a" }
                GradientStop { position: 1; color: "#7aa2f7" }
            }
        }
    }

    A11yWalk { id: walk }

    property var host: null

    function makePng(name, w, h) {
        const file = TestFiles.newDir("survey") + "/" + name + ".png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(w, h))
        tryVerify(() => saved, 10000, "made " + name)
        png[name] = file
    }

    function initTestCase() {
        makePng("r1024", 1024, 683)
        makePng("t96", 96, 64)
    }

    function cleanup() {
        Thumbs.core = null
        host = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function ref(id) {
        return ws + "p/" + id
    }

    function makeCore() {
        return createTemporaryObject(fakeComponent, tc)
    }

    function makePanel(core, stateDir) {
        Thumbs.core = core
        const h = createTemporaryObject(hostComponent, tc, {core: core, stateDir: stateDir || ""})
        verify(h, "the panel's window")
        h.panel.selection = selectionComponent.createObject(h)
        h.panel.shell = shellComponent.createObject(h)
        h.requestActivate()
        tryVerify(() => h.active, 5000, "the panel's window is active")
        tc.host = h
        return h.panel
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function callsOf(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    function markArgs(core) {
        return callsOf(core, "asset.mark").map(c => c.args)
    }

    function thumbAsks(core) {
        return callsOf(core, "app/thumbs.request").map(c => c.args)
    }

    function find(item, name) {
        if (!item)
            return null
        if (item.objectName === name)
            return item
        for (let i = 0; i < item.children.length; ++i) {
            const f = find(item.children[i], name)
            if (f)
                return f
        }
        return null
    }

    function findAll(item, name, out) {
        const list = out || []
        if (!item)
            return list
        if (item.objectName === name && item.visible)
            list.push(item)
        for (let i = 0; i < item.children.length; ++i)
            findAll(item.children[i], name, list)
        return list
    }

    function takesRun(runId, created, n, flags, ratings, status) {
        const files = []
        for (let t = 1; t <= n; ++t) {
            const f = {take: t, primary: true}
            if (flags && flags[t])
                f.flag = flags[t]
            if (ratings && ratings[t])
                f.rating = ratings[t]
            files.push(Shapes.runFile(runId, "t" + t + ".png", f))
        }
        return Shapes.candidateRun(runId, status || "open", created, files)
    }

    function closedRun() {
        return Shapes.candidateRun(r1, "selected", "2026-11-01T09:00:00Z", [Shapes.runFile(r1, "a.png")],
                                   {selected: ["a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}})
    }

    function detailOf(id, runs) {
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id),
                                         {candidate_runs: runs, version: "1.0.0", approved_version: "1.0.0"}))
    }

    // Round 2 with `n` takes (`flags`, `ratings` by take), round 3 with two.
    function rounds(id, n, flags, ratings) {
        return detailOf(id, [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", n, flags, ratings),
                             takesRun(r3, "2026-12-01T09:00:00Z", 2)])
    }

    function snapshot(core, id, answer) {
        core.emit("asset:" + ref(id), "snapshot", JSON.parse(JSON.stringify(answer.structured)))
    }

    function showAsset(core, panel, id, answer, view) {
        panel.showView({ref: ref(id), view: view || "grid"}, true)
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "the asset is read")
        core.respond(open(core, "asset.get")[0].id, answer)
        tryVerify(() => panel.detail.loaded, 3000, "the asset is in")
        wait(0)
    }

    // Answers every open thumbnail request ready with a made PNG, as the core does: an answer
    // above 512 px names the original, the r1024 PNG's size.
    function answerThumbs(core) {
        for (const c of open(core, "app/thumbs.request")) {
            const box = c.args.large_px || Math.min(2048, Math.round(c.args.tier * (c.args.scale || 1)))
            const thumbs = (c.args.items || []).map(i => Object.assign(
                {path: i.path, sha256: sha, media_kind: "image", renderer: "image@2", state: "ready", px: box,
                 file: box <= 512 ? png.t96 : png.r1024}, box > 512 ? {original: {w: 1024, h: 683}} : {}))
            core.respond(c.id, {status: "ok", thumbs: thumbs})
        }
    }

    // Survey shown on `id` (its read answered).
    function surveyOn(core, panel, id, answer) {
        showAsset(core, panel, id, answer, "grid")
        panel.showView({ref: ref(id), view: "survey"}, true)
        tryVerify(() => !!panel.survey, 2000, "Survey is made")
        tryVerify(() => panel.survey.list.activeFocus, 2000, "Survey takes the keyboard")
        return panel.survey
    }

    function cells(panel) {
        return panel.survey.cellTakes()
    }

    function current(panel) {
        return [panel.grid.currentRunId, panel.grid.currentTake]
    }

    function answerMarks(core) {
        for (let n = 0; n < 100 && open(core, "asset.mark").length > 0; ++n) {
            for (const c of open(core, "asset.mark"))
                core.respond(c.id, Shapes.markResult(0, null))
        }
    }

    function takesOf(runId, list) {
        return list.map(t => [runId, t])
    }

    // ---- the set ------------------------------------------------------------------------------

    function test_up_to_9_and_says_so_past_9() { // spec: APP-142
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_big", rounds("img_big", 11, {2: "reject"}))
        compare(cells(panel), takesOf(r2, [1, 3, 4, 5, 6, 7, 8, 9, 10]), "the first nine that aren't rejected")
        const more = find(survey, "surveyLine")
        verify(more.visible)
        compare(more.text, "Showing the first 9 of 10 takes.")
        compare(more.textFormat, Text.PlainText)
        compare(findAll(survey, "surveyCell").length, 9)
        verify(!find(survey, "surveyLeft").visible)
        // Nine or fewer: what X does, and how many are left.
        showAsset(core, panel, "img_nine", rounds("img_nine", 9), "survey")
        tryVerify(() => !!panel.survey)
        compare(cells(panel).length, 9)
        compare(lines(panel.survey), ["Press X to take a picture away. The others get larger.", "9 of 9 left"])
    }

    function test_the_set_and_nothing_fills_in() { // spec: APP-142
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_big", rounds("img_big", 11))
        compare(cells(panel), takesOf(r2, [1, 2, 3, 4, 5, 6, 7, 8, 9]))
        compare(find(survey, "surveyLine").text, "Showing the first 9 of 11 takes.")
        compare(survey.list.Accessible.name, "Narrow down round 2")
        // Take 1 rejected: its cell leaves; take 10 doesn't come in.
        keyClick(Qt.Key_X)
        answerMarks(core)
        snapshot(core, "img_big", rounds("img_big", 11, {1: "reject"}))
        tryCompare(survey.list, "count", 8)
        compare(cells(panel), takesOf(r2, [2, 3, 4, 5, 6, 7, 8, 9]), "nothing fills in")
        // Taken back from outside: it doesn't come back either.
        snapshot(core, "img_big", rounds("img_big", 11))
        wait(100)
        compare(cells(panel).length, 8)
        // The Grid's current round changes: the set is made again.
        panel.grid.choose(r3, 2, false)
        tryVerify(() => survey.list.Accessible.name === "Narrow down round 3", 2000)
        compare(cells(panel), takesOf(r3, [1, 2]))
        compare(survey.activeTake, {run_id: r3, take: 2}, "the current take is the active cell")
        compare(lines(survey)[1], "2 of 2 left")
    }

    // The two texts above the takes.
    function lines(survey) {
        return ["surveyLine", "surveyLeft"].map(n => {
            const line = find(survey, n)
            verify(line.visible && line.width >= line.implicitWidth, n + " shows whole")
            compare(LilShim.accessibleOf(line).name, line.text)
            return line.text
        })
    }

    function test_it_counts_the_takes_left() { // spec: APP-142
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 4, {2: "reject"}))
        compare(lines(survey)[1], "3 of 4 left")
        keyClick(Qt.Key_X)
        answerMarks(core)
        compare(lines(survey)[1], "3 of 4 left", "not before the core has it")
        snapshot(core, "img_dock", rounds("img_dock", 4, {1: "reject", 2: "reject"}))
        tryCompare(survey.list, "count", 2)
        compare(lines(survey)[1], "2 of 4 left")
        snapshot(core, "img_dock", rounds("img_dock", 4, {1: "reject", 2: "reject", 3: "reject", 4: "reject"}))
        tryCompare(survey.list, "count", 0)
        verify(!find(survey, "surveyLine").visible, "with none left the view says so itself")
    }

    // The view shows the takes there were when it opened, and counts those.
    function test_takes_that_come_later_arent_counted() { // spec: APP-142
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 2))
        compare(lines(survey)[1], "2 of 2 left")
        snapshot(core, "img_dock", rounds("img_dock", 4))
        wait(50)
        compare(lines(survey)[1], "2 of 2 left")
        snapshot(core, "img_dock", rounds("img_dock", 4, {1: "reject"}))
        tryCompare(survey.list, "count", 1)
        compare(lines(survey)[1], "1 of 2 left")
    }

    function test_layouts_by_count() { // spec: APP-142
        const core = makeCore()
        const panel = makePanel(core)
        const want = {1: [1, 1], 2: [2, 1], 3: [2, 2], 4: [2, 2], 5: [3, 2], 6: [3, 2], 7: [3, 3], 8: [3, 3], 9: [3, 3]}
        for (let n = 1; n <= 9; ++n) {
            showAsset(core, panel, "img_" + n, rounds("img_" + n, n), "survey")
            tryVerify(() => !!panel.survey && panel.survey.list.count === n, 2000, n + " cells")
            const s = panel.survey
            compare([s.columns, s.rows], want[n], n + " cells")
            waitForItemPolished(s.list)
            const cellsShown = findAll(s.list, "surveyCell")
            compare(cellsShown.length, n)
            for (const c of cellsShown) {
                verify(Math.abs(c.width - s.list.width / want[n][0]) < 1.5, n + ": the width shared " + c.width)
                verify(Math.abs(c.height - s.list.height / want[n][1]) < 1.5, n + ": the height shared " + c.height)
                verify(c.x + c.width <= s.list.width + 1 && c.y + c.height <= s.list.height + 1, n + ": inside")
            }
        }
    }

    function test_arrows_home_end_and_click() { // spec: APP-142, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_seven", rounds("img_seven", 7))
        compare(survey.activeIndex, 0)
        const steps = [[Qt.Key_Right, 1], [Qt.Key_Down, 4], [Qt.Key_Down, 4], [Qt.Key_Left, 3], [Qt.Key_Up, 0], [Qt.Key_Up, 0],
                       [Qt.Key_End, 6], [Qt.Key_Right, 6], [Qt.Key_Home, 0], [Qt.Key_Left, 0], [Qt.Key_Down, 3], [Qt.Key_Down, 6]]
        for (const [key, at] of steps) {
            keyClick(key)
            compare(survey.activeIndex, at, "key " + key)
            compare(current(panel), [r2, at + 1], "the Grid's current take follows")
        }
        const ring = () => findAll(survey.list, "surveyActiveRing")
        compare(ring().length, 1, "one active ring")
        // The focus colour while Survey has the keyboard, muted otherwise (as the Grid's cell).
        compare(String(ring()[0].border.color), String(Theme.focus))
        tc.host.outside.forceActiveFocus()
        compare(String(ring()[0].border.color), String(Theme.textMuted))
        // A click makes a cell active, and gives Survey the keyboard.
        const cell = findAll(survey.list, "surveyCell").find(c => c.take === 5)
        mouseClick(cell)
        compare(survey.activeIndex, 4)
        compare(current(panel), [r2, 5])
        verify(survey.list.activeFocus, "the keyboard")
        // The Grid's current take moved elsewhere in the set: the active cell follows.
        panel.grid.choose(r2, 2, false)
        tryCompare(survey, "activeIndex", 1)
        // Shift with an arrow is no move of Survey's, nor of the list's own current item.
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        keyClick(Qt.Key_Down, Qt.ShiftModifier)
        compare(survey.activeIndex, 1)
        compare(survey.list.currentIndex, survey.activeIndex)
    }

    // ---- the Shift forms (APP-143): the flag, then the next cell of the set ---------------------

    function test_shift_p_steps_over_a_gap() { // spec: APP-142, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 4))
        // Take 2 rejected and gone from the set.
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_X)
        answerMarks(core)
        snapshot(core, "img_dock", rounds("img_dock", 4, {2: "reject"}))
        tryCompare(survey.list, "count", 3)
        keyClick(Qt.Key_Home)
        compare(survey.activeTake, {run_id: r2, take: 1})
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick", review_view: "survey"},
                "the mark is for the take that was active")
        wait(50)
        compare(survey.activeTake, {run_id: r2, take: 3}, "the next cell of the set, over the gap")
        compare(current(panel), [r2, 3], "the Grid's current take follows the active cell")
        compare(survey.list.Accessible.name, "Narrow down round 2")
    }

    function test_shift_x_on_the_last_cell_stays_in_the_round() { // spec: APP-142, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 4))
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 4, flag: "reject", review_view: "survey"},
                "the mark is for the take that was active")
        wait(50)
        compare(survey.activeTake, {run_id: r2, take: 4}, "the last cell stays active")
        compare(current(panel), [r2, 4], "the Grid stays in the round")
        compare(survey.list.Accessible.name, "Narrow down round 2")
        compare(cells(panel), takesOf(r2, [1, 2, 3, 4]), "still there before the re-read")
        answerMarks(core)
        snapshot(core, "img_dock", rounds("img_dock", 4, {4: "reject"}))
        tryCompare(survey.list, "count", 3)
        compare(survey.activeTake, {run_id: r2, take: 3}, "the cell left: the last is active")
        compare(current(panel), [r2, 3])
        compare(survey.list.Accessible.name, "Narrow down round 2", "the same round")
    }

    // A take key handled before Survey settles (both already queued while the GUI thread was busy;
    // sent here from a handler of the re-read) acts only on the take the view shows as active, which
    // is the Grid's current take: else it does nothing.
    function test_a_key_before_the_settle_after_a_reread() { // spec: APP-142, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 4))
        keyClick(Qt.Key_Right)
        compare(survey.activeTake, {run_id: r2, take: 2})
        // A re-read closes the set's round; P comes in that same pass.
        let sent = false
        const onRead = () => {
            if (sent)
                return
            sent = true
            panel._key("flag.pick")
        }
        panel.detail.updated.connect(onRead)
        try {
            snapshot(core, "img_dock", detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {}, {}, "rejected"),
                                                             takesRun(r3, "2026-12-01T09:00:00Z", 2)]))
            tryVerify(() => sent, 2000)
        } finally {
            panel.detail.updated.disconnect(onRead)
        }
        tryVerify(() => survey.list.Accessible.name === "Narrow down round 3", 2000, "the set made again")
        wait(50)
        compare(markArgs(core).length, 0, "nothing marked: the take then current wasn't in the set shown")
        // Settled: the same key acts on the take shown as active.
        const active = survey.activeTake
        compare(active.run_id, r3)
        keyClick(Qt.Key_P)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r3, take: active.take, flag: "pick", review_view: "survey"})
    }

    // ---- an empty Survey ----------------------------------------------------------------------

    // Round 2 with four takes, each with a QA check; `flags` by take.
    function qaRounds(id, flags) {
        const files = []
        const qa = {}
        for (let t = 1; t <= 4; ++t) {
            const f = {take: t, primary: true}
            if (flags && flags[t])
                f.flag = flags[t]
            files.push(Shapes.runFile(r2, "t" + t + ".png", f))
            qa["t" + t + ".png"] = {size: "pass"}
        }
        return detailOf(id, [closedRun(), Shapes.candidateRun(r2, "open", "2026-11-20T09:00:00Z", files, {qa: qa}),
                             takesRun(r3, "2026-12-01T09:00:00Z", 2)])
    }

    function test_an_empty_survey_marks_nothing() { // spec: APP-142, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", qaRounds("img_dock"))
        const qaLine = find(panel, "currentQaLine")
        tryCompare(qaLine, "text", "Round 2, take 1 · QA size: pass")
        // Every take rejected from outside: no cell is left.
        snapshot(core, "img_dock", qaRounds("img_dock", {1: "reject", 2: "reject", 3: "reject", 4: "reject"}))
        tryCompare(survey.list, "count", 0)
        compare(survey.activeIndex, -1)
        verify(survey.list.activeFocus, "Survey keeps the keyboard")
        verify(panel.grid.currentTake > 0, "the Grid still has a current take, shown nowhere")
        compare(qaLine.text, "", "no QA line for a take shown nowhere")
        const keys = [[Qt.Key_P, 0], [Qt.Key_X, 0], [Qt.Key_U, 0], [Qt.Key_0, 0], [Qt.Key_3, 0],
                      [Qt.Key_P, Qt.ShiftModifier], [Qt.Key_X, Qt.ShiftModifier]]
        for (const [key, mods] of keys)
            keyClick(key, mods)
        wait(50)
        compare(markArgs(core).length, 0, "no take key marks a take shown nowhere")
        compare(panel.message.text, "", "and nothing is said")
        // The labels act on the asset, as everywhere.
        keyClick(Qt.Key_6)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", label: "red"})
        answerMarks(core)
        // In the Grid, the keys act on its current take again.
        keyClick(Qt.Key_G)
        tryVerify(() => panel.grid.visible && panel.grid.activeFocus, 2000)
        const at = [panel.grid.currentRunId, panel.grid.currentTake]
        keyClick(Qt.Key_U)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: at[0], take: at[1], flag: null, review_view: "grid"})
    }

    // ---- the keyboard goes to the view shown --------------------------------------------------

    function test_the_keyboard_goes_to_the_view_shown() { // spec: APP-143, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", rounds("img_dock", 4))
        tryVerify(() => panel.grid.activeFocus, 2000)
        const keys = {G: Qt.Key_G, E: Qt.Key_E, C: Qt.Key_C, N: Qt.Key_N}
        const inView = {
            G: () => panel.grid.activeFocus,
            E: () => !!panel.loupe && panel.loupe.activeFocus,
            C: () => !!panel.compare && panel.compare.activeFocus,
            N: () => !!panel.survey && panel.survey.list.activeFocus
        }
        for (const a of Object.keys(keys)) {
            for (const b of Object.keys(keys)) {
                if (a === b)
                    continue
                keyClick(keys[a])
                tryVerify(inView[a], 2000, a + " (before " + b + ")")
                keyClick(keys[b])
                tryVerify(inView[b], 2000, a + " then " + b)
            }
        }
        // C then N: an arrow moves Survey's active cell.
        keyClick(Qt.Key_C)
        tryVerify(inView.C, 2000)
        keyClick(Qt.Key_N)
        tryVerify(inView.N, 2000)
        const at = panel.survey.activeIndex
        keyClick(Qt.Key_Right)
        compare(panel.survey.activeIndex, at + 1, "Right moves the active cell")
    }

    // ---- X ------------------------------------------------------------------------------------

    function test_x_rejects_and_drops_the_active_take() { // spec: APP-142, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 4))
        keyClick(Qt.Key_Right)
        compare(current(panel), [r2, 2])
        keyClick(Qt.Key_X)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 2, flag: "reject", review_view: "survey"})
        // Not at the key press: the core hasn't answered.
        compare(cells(panel), takesOf(r2, [1, 2, 3, 4]), "still there before the core answers")
        answerMarks(core)
        wait(50)
        compare(cells(panel), takesOf(r2, [1, 2, 3, 4]), "still there before the re-read")
        compare([survey.columns, survey.rows], [2, 2])
        snapshot(core, "img_dock", rounds("img_dock", 4, {2: "reject"}))
        tryCompare(survey.list, "count", 3)
        compare(cells(panel), takesOf(r2, [1, 3, 4]))
        compare(survey.activeTake, {run_id: r2, take: 3}, "the one that followed is active")
        compare(current(panel), [r2, 3])
        verify(survey.list.activeFocus, "the keyboard stays")
        // U, P and the ratings change the words and nothing else.
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_4)
        answerMarks(core)
        compare(markArgs(core).slice(-2).map(a => a.review_view), ["survey", "survey"])
        snapshot(core, "img_dock", rounds("img_dock", 4, {2: "reject", 3: "pick"}, {3: 4}))
        tryVerify(() => findAll(survey.list, "surveyCell").find(c => c.take === 3).Accessible.name
                        === "Round 2, take 3, picked, rated 4 of 5, active", 2000, "the cell's words")
        const c3 = findAll(survey.list, "surveyCell").find(c => c.take === 3)
        compare(find(c3, "surveyLabel").text, "Take 3  ★★★★")
        verify(find(c3, "surveyFlag").visible)
        compare(find(c3, "surveyFlag").text, "Pick")
        compare(cells(panel), takesOf(r2, [1, 3, 4]))
    }

    function test_the_last_cell_leaves() { // spec: APP-142
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 3))
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_X)
        answerMarks(core)
        snapshot(core, "img_dock", rounds("img_dock", 3, {3: "reject"}))
        tryCompare(survey.list, "count", 2)
        compare(survey.activeTake, {run_id: r2, take: 2}, "the last becomes active")
        snapshot(core, "img_dock", rounds("img_dock", 3, {1: "reject", 2: "reject", 3: "reject"}))
        tryCompare(survey.list, "count", 0)
        const empty = find(survey, "surveyEmpty")
        verify(empty.visible)
        compare(empty.text, "No takes are left in this view.")
        compare(find(survey, "surveyEmptyHint").text, "Press G for the grid.")
        compare(String(find(survey, "surveyEmptyHint").color), String(Theme.textMuted))
        keyClick(Qt.Key_G)
        tryVerify(() => panel.grid.visible && panel.grid.activeFocus, 2000, "G: the grid")
    }

    function test_a_take_rejected_from_outside_leaves() { // spec: APP-142
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 4))
        snapshot(core, "img_dock", rounds("img_dock", 4, {3: "reject"}))
        tryCompare(survey.list, "count", 3)
        compare(cells(panel), takesOf(r2, [1, 2, 4]))
        compare(survey.activeTake, {run_id: r2, take: 1}, "the active cell stays")
        compare(markArgs(core).length, 0)
        // The active take rejected from outside: the one that followed.
        snapshot(core, "img_dock", rounds("img_dock", 4, {1: "reject", 3: "reject"}))
        tryCompare(survey.list, "count", 2)
        compare(survey.activeTake, {run_id: r2, take: 2})
        compare(current(panel), [r2, 2])
    }

    function test_shift_x() { // spec: APP-142, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_dock", rounds("img_dock", 4))
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(markArgs(core).pop(), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "reject", review_view: "survey"})
        tryCompare(survey, "activeIndex", 1)
        compare(current(panel), [r2, 2], "the Grid moved on, and the active cell with it")
        compare(survey.list.count, 4, "the cell is still there")
        answerMarks(core)
        snapshot(core, "img_dock", rounds("img_dock", 4, {1: "reject"}))
        tryCompare(survey.list, "count", 3)
        compare(survey.activeTake, {run_id: r2, take: 2})
        compare(current(panel), [r2, 2])
    }

    function test_signoff_from_the_bar() { // spec: APP-142, CORE-176
        const core = makeCore()
        const panel = makePanel(core)
        surveyOn(core, panel, "img_dock", rounds("img_dock", 4, {3: "pick"}))
        verify(panel.bar.visible, "the bar stays")
        const button = find(panel.bar, "signoffButton")
        tryVerify(() => button.enabled, 2000)
        waitForItemPolished(panel.bar)
        mouseClick(button)
        tryVerify(() => open(core, "asset.signoff").length === 1, 2000)
        const args = open(core, "asset.signoff")[0].args
        compare(args.review_view, "survey")
        compare(args.takes, [3], "the takes flagged pick")
        compare(args.run_id, r2)
    }

    // ---- sizes --------------------------------------------------------------------------------

    function test_sizes_asked_and_nothing_while_hidden() { // spec: APP-142, P4c-R14, P4c-R27
        const core = makeCore()
        const dir = TestFiles.newDir("survey-speed")
        TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, loupe: "speed"}))
        const panel = makePanel(core, dir)
        showAsset(core, panel, "img_nine", rounds("img_nine", 9))
        wait(300)
        verify(!thumbAsks(core).some(a => a.large_px || a.tier === 512), "nothing large while the Grid shows")
        panel.showView({ref: ref("img_nine"), view: "survey"}, true)
        tryVerify(() => !!panel.survey)
        const pictures = () => findAll(panel.survey.list, "surveyPicture")
        tryVerify(() => {
            answerThumbs(core)
            return pictures().length === 9 && pictures().every(p => p.pictureState === "ready")
        }, 5000, "nine pictures")
        wait(500)
        answerThumbs(core)
        verify(pictures().every(p => p.quality && !p.interactive), "the large sizes, no zoom")
        const asks = thumbAsks(core)
        verify(!asks.some(a => a.tier === 512), "no 512-tier request at Speed")
        const sizes = {}
        for (const a of asks.filter(a => a.large_px))
            for (const i of a.items)
                sizes[i.path] = (sizes[i.path] || []).concat([a.large_px])
        compare(Object.keys(sizes).length, 9)
        for (const p in sizes) {
            compare(sizes[p].length, 1, "one size for " + p + ": " + sizes[p])
            verify(sizes[p][0] !== 4096, "never 4096 at 1280 x 800 with nine cells")
        }
        console.log("Survey: nine cells of " + Math.round(pictures()[0].width) + " x " + Math.round(pictures()[0].height)
                    + " asked " + JSON.stringify(Object.values(sizes).map(s => s[0])))
        // Nothing while Survey isn't shown.
        keyClick(Qt.Key_G)
        tryVerify(() => !panel.survey)
        const n = thumbAsks(core).filter(a => a.large_px).length
        wait(300)
        compare(thumbAsks(core).filter(a => a.large_px).length, n, "nothing asked once hidden")
    }

    // ---- accessibility ------------------------------------------------------------------------

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const survey = surveyOn(core, panel, "img_nine", rounds("img_nine", 9, {3: "pick"}, {3: 4}))
        compare(walk.report(panel), [])
        const list = survey.list
        compare(LilShim.accessibleOf(list).role, Accessible.List)
        compare(LilShim.accessibleOf(list).name, "Narrow down round 2")
        const chain = walk.tabChain(panel)
        verify(chain.indexOf(list) >= 0, "Survey is a tab stop")
        const c3 = findAll(list, "surveyCell").find(c => c.take === 3)
        compare(LilShim.accessibleOf(c3).role, Accessible.ListItem)
        compare(LilShim.accessibleOf(c3).name, "Round 2, take 3, picked, rated 4 of 5", "not active")
        for (const p of findAll(list, "surveyPicture"))
            verify(chain.indexOf(p) < 0, "a cell's picture is no tab stop")
        // The active cell says so, one cell only, and it moves with the active cell.
        const activeNames = () => findAll(list, "surveyCell").map(c => LilShim.accessibleOf(c).name).filter(n => n.endsWith(", active"))
        compare(activeNames(), ["Round 2, take 1, not flagged, not rated, active"])
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        compare(activeNames(), ["Round 2, take 3, picked, rated 4 of 5, active"])
        // One tab stop: one Tab from the tab stop before it lands in the list (or, with none before
        // it in the panel, Shift+Tab from the one after), and one Tab leaves it.
        const at = chain.indexOf(list)
        verify(at + 1 < chain.length, "a tab stop after Survey")
        if (at > 0) {
            chain[at - 1].forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Tab)
            verify(list.activeFocus, "one Tab from the one before lands in Survey")
        }
        list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(!list.activeFocus, "one Tab leaves Survey")
        verify(chain[at + 1].activeFocus, "for the next tab stop")
        keyClick(Qt.Key_Backtab)
        verify(list.activeFocus, "Shift+Tab comes back to Survey")
        // Nothing left.
        snapshot(core, "img_nine", rounds("img_nine", 9, {1: "reject", 2: "reject", 3: "reject", 4: "reject", 5: "reject",
                                                          6: "reject", 7: "reject", 8: "reject", 9: "reject"}))
        tryCompare(list, "count", 0)
        compare(walk.report(panel), [])
    }
}
