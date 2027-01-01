// Review's "Finish this one" (plan FP; Appendix H "Picture tools"): for which takes it is there, why it
// is off, what it sends, that each take says "Finishing…" for as long as its own job runs, what a
// refusal and a failure say and where, that the view stays where it is, and when the models are read.
// The panel runs in a window of its own at the shell's 1280 x 800, on FakeCore and the core's own
// shapes (CoreShapes.js).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "ReviewFinish"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string label: "Finish this one"

    A11yWalk { id: walk }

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

    function init() {
        failOnWarning(/TypeError|ReferenceError/)
    }

    function cleanup() {
        Thumbs.core = null
    }

    function ref(id) {
        return ws + "p/" + id
    }

    function runId(n) {
        return "r_20261201_090" + n
    }

    // `asset.get`'s answer for `id`: a round of three takes for each of `recipes` (null: imported).
    function rounds(id, recipes) {
        const runs = recipes.map((recipe, i) => {
            const run = runId(i + 1)
            const files = [1, 2, 3].map(t => Shapes.runFile(run, "t" + t + ".png", {take: t, primary: true}))
            return Shapes.candidateRun(run, "open", "2026-12-01T09:0" + (i + 1) + ":00Z", files, recipe ? {recipe: recipe} : {})
        })
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id), {candidate_runs: runs}))
    }

    function open_(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function asked(core, name) {
        return core.calls.filter(c => c.name === name).length
    }

    // Shows the asset `id` with `recipes`' rounds, its first take current.
    function show(t, id, recipes) {
        t.panel.showView({ref: ref(id), view: "grid"}, true)
        tryVerify(() => open_(t.core, "asset.get").length === 1, 3000, "the asset is read")
        t.core.respond(open_(t.core, "asset.get")[0].id, rounds(id, recipes))
        tryCompare(t.panel.grid, "currentRunId", runId(1))
        wait(20)
        // The button goes to its place with it, and the pointer would be left behind.
        verify(waitForPolish(t.host), "the panel has its layout")
    }

    // The answer to the read of the models that is out.
    function answerModels(t, answer) {
        tryVerify(() => open_(t.core, "image.profiles").length === 1, 5000, "the models are read")
        t.core.respond(open_(t.core, "image.profiles")[0].id, answer)
    }

    // The panel on `img_dock`: a round of drafts, unless `recipes` says otherwise. `finish`: the model's.
    function make(recipes, finish) {
        const core = createTemporaryObject(fakeComponent, tc)
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        verify(host, "the panel's window")
        const t = {core: core, host: host, panel: host.panel, button: host.panel.finishButton}
        tryVerify(() => host.active, 5000, "the window is active")
        show(t, "img_dock", recipes || [Shapes.pictureRecipe("draft")])
        if (finish !== undefined)
            answerModels(t, Shapes.imageProfiles([Shapes.imageProfile({finish: finish})]))
        return t
    }

    function ready() {
        return {state: "installed", missing: []}
    }

    function choose(t, round, take) {
        t.panel.grid.choose(runId(round), take, false)
        wait(20)
    }

    // Presses the button; the call that is out for take `take` of round 1.
    function press(t, take) {
        choose(t, 1, take)
        verify(t.button.button.enabled, "take " + take + " can be finished")
        t.button.button.click()
        const c = open_(t.core, "image.finish").pop()
        compare(c.args, {ref: ref("img_dock") + "@candidate/" + runId(1) + "/t" + take + ".png"})
        return c
    }

    // Presses it, and gives take `take` the job `id`.
    function start(t, take, id) {
        t.core.respond(press(t, take).id, Shapes.imageFinishing(id, "img_dock", {project: "p"}))
    }

    function status(t, job) {
        t.core.emit("job:" + job.job_id, "event", Shapes.jobStatusEvent(Shapes.finishJob(job)))
    }

    function state(t) {
        return [t.button.visible, t.button.text, t.button.button.enabled]
    }

    // ---- where it is, and why it is off -------------------------------------------------------------

    function test_which_takes_have_the_button_data() {
        return [
            {tag: "a draft", recipe: Shapes.pictureRecipe("draft"), there: true},
            {tag: "a finished picture", recipe: Shapes.pictureRecipe("finish")},
            {tag: "an imported picture", recipe: null},
            {tag: "another tool's draft", recipe: Object.assign(Shapes.pictureRecipe("draft"), {source: "comfy.run"})},
            {tag: "a model that isn't there any more", recipe: Shapes.pictureRecipe("draft", "gone"), read: true},
            {tag: "a model without a finish", recipe: Shapes.pictureRecipe("draft"), finish: null}
        ]
    }

    function test_which_takes_have_the_button(row) { // spec: APP-112, IMG-142
        const t = make([row.recipe])
        if (row.there || row.read || "finish" in row)
            answerModels(t, Shapes.imageProfiles([Shapes.imageProfile("finish" in row ? {finish: row.finish} : {})]))
        else
            compare(asked(t.core, "image.profiles"), 0, "nothing is read for it")
        compare(t.button.visible, !!row.there)
        if (!row.there)
            return
        compare(state(t), [true, label, true])
        compare(LilShim.accessibleOf(t.button.button).name, label + ": round 1, take 1")
        // Not for two sealed versions side by side.
        t.panel.compareVersions({ref: ref("img_dock"), versions: ["1.0.0", "1.1.0"]}, true)
        verify(!t.button.visible)
    }

    function test_why_it_is_off_data() {
        const missing = Shapes.filesMissing([Shapes.missingFile("example_finish.safetensors", 4182230672, "diffusion_models"),
                                             Shapes.missingFile("example_upscaler.safetensors", 31053198, "upscale_models")])
        return [{tag: "never checked", finish: {state: "unchecked", missing: []}, on: true, why: ""},
                {tag: "files missing", finish: missing, on: false, why: missing.why},
                {tag: "another ComfyUI", finish: {state: "unknown", why: Shapes.elsewhere, missing: []}, on: false, why: Shapes.elsewhere}]
    }

    function test_why_it_is_off(row) { // spec: IMG-099, APP-156
        const t = make()
        compare(state(t), [true, label, false])
        compare(t.button.why, "", "not known yet: nothing to say")
        verify(!t.button.activeFocusOnTab)
        answerModels(t, Shapes.imageProfiles([Shapes.imageProfile({finish: row.finish})]))
        compare(state(t), [true, label, row.on])
        compare(t.button.why, row.why)
        compare(walk.report(t.panel, item => item.objectName === "openInWindow"), [])
        if (row.on)
            return
        // The pointer and the keyboard both find the reason.
        mouseMove(t.button, 5, 5)
        tryVerify(() => t.button.tip.visible, 3000, "its tip shows")
        compare(t.button.tip.contentItem.text, row.why)
        mouseMove(t.panel, 5, 5)
        tryVerify(() => !t.button.tip.visible, 3000)
        t.panel.grid.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(t.button.activeFocus, "the stop after the takes")
        tryVerify(() => t.button.tip.visible, 3000)
        verify(LilShim.accessibleOf(t.button).name.indexOf(row.why) > 0)
    }

    // ---- finishing ----------------------------------------------------------------------------------

    // It works on the current take, whatever is picked, and each take waits for its own job only.
    function test_each_take_is_finished_on_its_own() { // spec: APP-112, IMG-142
        const t = make([Shapes.pictureRecipe("draft"), null], ready())
        choose(t, 1, 3)
        keyClick(Qt.Key_P)
        const c = press(t, 1)
        compare(state(t), [true, "Finishing…", false])
        compare(LilShim.accessibleOf(t.button.button).name, "Finishing…: round 1, take 1")
        compare(t.button.why, "")
        t.core.respond(c.id, Shapes.imageFinishing("job_1", "img_dock", {project: "p"}))
        start(t, 2, "job_2")
        choose(t, 1, 3)
        compare(state(t), [true, label, true])
        // Another asset, and back.
        show(t, "img_gate", [Shapes.pictureRecipe("draft")])
        compare([t.button.visible, t.button.text], [true, label], "the other asset's take 1 is another one")
        show(t, "img_dock", [Shapes.pictureRecipe("draft"), null])
        compare(t.button.text, "Finishing…")
        status(t, Shapes.imageJob("job_1", "running"))
        compare(t.button.text, "Finishing…")
        status(t, Shapes.imageJobDone("job_1", ref("img_dock"), 1, 1))
        compare(t.button.text, label)
        compare(t.core.subscriberCount("job:job_1"), 0)
        choose(t, 1, 2)
        compare(t.button.text, "Finishing…")
        status(t, Shapes.imageJob("job_2", "cancelled"))
        compare(t.button.text, label)
        compare(t.panel.message.text, "", "a finish that is done or cancelled needs no words")
    }

    // The grid's current take changes at once, what is read of it a moment later: a press between the
    // two would finish the take before it.
    function test_it_waits_for_the_take_that_is_chosen() { // spec: APP-112
        const t = make([Shapes.pictureRecipe("draft"), Shapes.pictureRecipe("finish")], ready())
        compare(state(t), [true, label, true])
        t.panel.grid.choose(runId(2), 1, false)
        verify(!t.button.visible, "not for the take that was current before")
        t.panel.grid.choose(runId(1), 2, false)
        tryVerify(() => t.button.visible, 3000)
        compare(t.button.take.take, 2)
    }

    function test_the_view_stays_when_the_round_comes() { // spec: APP-112, APP-161
        const t = make(undefined, ready())
        start(t, 2, "job_1")
        status(t, Shapes.imageJobDone("job_1", ref("img_dock"), 1, 1))
        t.panel.detail.reload()
        tryVerify(() => open_(t.core, "asset.get").length === 1, 3000)
        t.core.respond(open_(t.core, "asset.get")[0].id, rounds("img_dock", [Shapes.pictureRecipe("draft"), Shapes.pictureRecipe("finish")]))
        tryVerify(() => t.panel.grid.rounds.length === 2, 3000, "the new round is there")
        wait(50)
        compare([t.panel.grid.currentRunId, t.panel.grid.currentTake], [runId(1), 2])
        compare(state(t), [true, label, true])
        choose(t, 2, 1)
        verify(!t.button.visible, "none for the finished one")
    }

    // The button keeps the keyboard when its asset is read again and its take stays the current one.
    function test_the_keyboard_stays_when_the_round_comes() { // spec: APP-156
        const t = make(undefined, ready())
        t.button.button.forceActiveFocus(Qt.TabFocusReason)
        t.panel.detail.reload()
        tryVerify(() => open_(t.core, "asset.get").length === 1, 3000)
        t.core.respond(open_(t.core, "asset.get")[0].id, rounds("img_dock", [Shapes.pictureRecipe("draft"), Shapes.pictureRecipe("finish")]))
        tryVerify(() => t.panel.grid.rounds.length === 2, 3000, "the new round is there")
        wait(50)
        verify(t.button.button.activeFocus)
    }

    // ---- what a refusal says ------------------------------------------------------------------------

    function test_a_finish_that_goes_wrong_data() {
        const mismatch = "The picture `t2.png` was changed or removed before it could be finished, so nothing was drawn."
        const folder = "The manifest can't be written.\nThe pictures were made, and are kept in this folder: `.lilith/staging/st_0123456789abcdef`"
        return [
            {tag: "signed off meanwhile", refusal: Shapes.refusal("status.invalid_transition", "This take has left its round."),
             says: "Round 1, take 2 wasn't finished: This take has left its round."},
            {tag: "a file missing", refusal: Shapes.refusal("model.missing", "A model file is missing."), reads: 1,
             says: "Round 1, take 2 wasn't finished: A model file is missing."},
            {tag: "nothing sent", refusal: {status: "error", error: Shapes.unreachable("workspaceChanged")},
             says: "Round 1, take 2 wasn't finished: the workspace changed, so nothing was sent."},
            {tag: "no answer", refusal: {status: "error", error: Shapes.unreachable("closed")},
             says: "The connection was lost before an answer came: round 1, take 2 may be on its way. Look in the Jobs panel "
                   + "before you press again."},
            {tag: "the picture was changed", job: Shapes.imageJobFailed("job_1", "ref.hash_mismatch", mismatch),
             says: "Round 1, take 2 wasn't finished: " + mismatch},
            {tag: "a folder is named", job: Shapes.imageJobFailed("job_1", "store.io", folder),
             says: "Round 1, take 2 wasn't finished: " + folder},
            {tag: "a file went missing", job: Shapes.imageJobFailed("job_1", "model.missing", "A model file is missing."), reads: 1,
             says: "Round 1, take 2 wasn't finished: A model file is missing."},
            {tag: "a changed model", says: "The model profile `anima` was changed after the draft was drawn.",
             job: Shapes.imageJobDone("job_1", ref("img_dock"), 1, 1,
                                      {warnings: ["The model profile `anima` was changed after the draft was drawn."]})},
            {tag: "a job nobody knows", gone: true,
             says: "Round 1, take 2: nobody can tell what became of it. If it was finished, it is a round of its own."}
        ]
    }

    function test_a_finish_that_goes_wrong(row) { // spec: APP-112, IMG-142
        const t = make(undefined, ready())
        // The read when the asset came up holds the next one back for a moment.
        tryVerify(() => !t.button.profilesRead._gate.running, 3000)
        const c = press(t, 2)
        if (row.refusal) {
            t.core.respond(c.id, row.refusal)
        } else {
            t.core.respond(c.id, Shapes.imageFinishing("job_1", "img_dock", {project: "p"}))
            if (row.gone)
                t.core.emit("job:job_1", "snapshot", Shapes.jobGone("job_1"))
            else
                status(t, row.job)
        }
        compare(t.panel.message.text, row.says)
        waitForItemPolished(t.panel.message)
        verify(!t.panel.message.truncated, "the words are whole")
        compare(state(t), [true, label, true])
        compare(open_(t.core, "image.profiles").length, row.reads || 0)
        // The next press starts afresh.
        press(t, 2)
        compare(t.panel.message.text, "")
    }

    function test_a_failure_names_the_asset_that_isnt_shown() { // spec: APP-112
        const t = make(undefined, ready())
        start(t, 2, "job_1")
        show(t, "img_gate", [null])
        status(t, Shapes.imageJobFailed("job_1", "comfyui.execution_failed", "ComfyUI reported a fault."))
        compare(t.panel.message.text, "img_dock, round 1, take 2 wasn't finished: ComfyUI reported a fault.")
    }

    // ---- the read of the models -----------------------------------------------------------------------

    function test_the_models_are_read_once_for_an_asset() { // spec: IMG-099
        const t = make([Shapes.pictureRecipe("draft"), Shapes.pictureRecipe("finish")], ready())
        compare(t.core.calls.find(c => c.name === "image.profiles").args, {project: "p"})
        for (const [round, take] of [[1, 2], [1, 3], [2, 1], [1, 1]])
            choose(t, round, take)
        wait(1200)
        compare(asked(t.core, "image.profiles"), 1, "not for each take")
        show(t, "img_gate", [Shapes.pictureRecipe("draft")])
        answerModels(t, Shapes.imageProfiles([Shapes.imageProfile()]))
        compare(asked(t.core, "image.profiles"), 2, "once for the next asset")
        // Hidden, nothing is read, also when the core comes back; shown again, once more.
        t.panel.visible = false
        t.core.applyState({connection: "reconnecting"})
        t.core.applyState({connection: "ready"})
        wait(2200)
        compare(asked(t.core, "image.profiles"), 2)
        t.panel.visible = true
        tryVerify(() => asked(t.core, "image.profiles") === 3, 3000)
    }

    // Asked why it is off, it looks again, once each time: nothing tells of a file put into its folder.
    // The reason stays while the answer is out.
    function test_it_looks_again_when_asked_why_data() {
        return [{tag: "the pointer", pointer: true}, {tag: "the keyboard"}]
    }

    function test_it_looks_again_when_asked_why(row) { // spec: IMG-099, APP-156
        const missing = Shapes.filesMissing([Shapes.missingFile("example_finish.safetensors", 4182230672, "diffusion_models")])
        const t = make(undefined, missing)
        const answer = finish => answerModels(t, Shapes.imageProfiles([Shapes.imageProfile({finish: finish})]))
        const ask = on => {
            if (row.pointer)
                mouseMove(on ? t.button : t.panel, 5, 5)
            else
                (on ? t.button : t.panel.grid).forceActiveFocus(Qt.TabFocusReason)
        }
        ask(true)
        tryVerify(() => asked(t.core, "image.profiles") === 2 && t.button.tip.visible, 3000, "it is read again")
        let flickers = 0
        t.button.tip.visibleChanged.connect(() => ++flickers)
        compare(t.button.tip.contentItem.text, missing.why, "while it is read")
        answer(missing)
        wait(1100)
        compare([asked(t.core, "image.profiles"), flickers, t.button.tip.contentItem.text], [2, 0, missing.why], "once for each time")
        ask(false)
        tryVerify(() => !t.button.tip.visible, 3000)
        ask(true)
        tryVerify(() => asked(t.core, "image.profiles") === 3, 3000, "and again the next time")
        answer(ready())
        compare(state(t), [true, label, true])
        compare(t.button.button.activeFocus, !row.pointer, "the keyboard stays with it")
    }

    // ---- the keyboard ---------------------------------------------------------------------------------

    function test_the_keyboard() { // spec: APP-156
        const t = make(undefined, ready())
        t.panel.grid.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(t.button.button.activeFocus, "the stop after the takes")
        keyClick(Qt.Key_Return)
        compare(open_(t.core, "image.finish").length, 1)
        tryVerify(() => t.panel.grid.activeFocus, 2000, "the takes have the keyboard again")
        compare(walk.report(t.panel, item => item.objectName === "openInWindow"), [])
        // The core goes away: it is off.
        choose(t, 1, 2)
        t.core.applyState({connection: "reconnecting"})
        verify(!t.button.button.enabled)
    }
}
