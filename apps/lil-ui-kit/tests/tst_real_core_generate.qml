// The real Generate panel against a real test-channel core (plan FP; Appendix H "Picture tools" and
// "Picture jobs"), never FakeCore: what it sends is taken, and what comes back is read as it is meant.
// crates/lil-qt/tests/qml_real_core.rs runs it as it runs tst_real_core.qml, on a channel whose
// ComfyUI is lil-testkit's stand-in: LIL_QML_COMFY is its folder. The library holds a small model in
// the place of the shipped one that is the default, and a broken one. The other shipped one is there too.
//
// The stand-in keeps each of the panel's prompts, a finish's too, waiting once its first picture is
// saved. It goes on when a folder is made in LIL_QML_COMFY_ASK (`goOn`), so nothing here waits for a time.
//
// The tests are one story in the order of their numbers: each finds the panel as the one before it left
// it. The last one compares the core's answers with the shapes that every other test of the kit uses
// (CoreShapes.js, "the picture tools").
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "../qml/core/Refs.js" as Refs
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "RealCoreGenerate"
    when: windowShown
    width: 200
    height: 100

    readonly property string comfy: TestFiles.env("LIL_QML_COMFY")
    readonly property string modelFile: comfy + "/models/diffusion_models/draw.safetensors"

    property var shell: null
    property var panel: null
    // What the core answered on the way, for the shapes: the result of a job that was stopped early, and
    // the model's row while a file was missing.
    property var stoppedResult: null
    property var missingRow: null

    Component {
        id: shellComponent
        ShellWindow {
            core: Core
            shim: QtObject {
                function activate(window, takeFocus) {}
            }
        }
    }

    function initTestCase() {
        verify(TestFiles.env("LIL_QML_REAL_CORE") !== "", "run by qml_real_core.rs, which sets LIL_QML_REAL_CORE")
        verify(comfy !== "" && TestFiles.env("LIL_QML_COMFY_ASK") !== "", "the launcher's folders")
        shell = shellComponent.createObject(tc)
        verify(shell, "ShellWindow created")
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 10000, "the docks are laid out")
        tryVerify(() => Core.connection === "ready" && !!Core.workspace, 30000,
                  "the app is connected on a workspace: " + Core.connection)
        showPanel()
    }

    function init() {
        failOnWarning(/TypeError|ReferenceError/)
    }

    function cleanupTestCase() {
        if (shell)
            shell.destroy()
    }

    function showPanel() {
        shell.docks.generate.setAsCurrentTab()
        tryVerify(() => shell.docks.generate.content && shell.docks.generate.content.visible, 10000, "the panel is in front")
        panel = shell.docks.generate.content
    }

    // The newest prompt goes on: `until-<n>`, up to its n-th picture; `on`, to its end.
    function goOn(how) {
        verify(TestFiles.mkpath(TestFiles.env("LIL_QML_COMFY_ASK") + "/" + how), how)
    }

    function line(name) {
        const item = findChild(panel, name)
        return item && item.visible ? item.text : ""
    }

    function says(name, text) {
        tryVerify(() => line(name) === text, 30000, name + " says \"" + text + "\"; it says \"" + line(name) + "\", "
                                                    + JSON.stringify(panel.status.job) + ", " + panel.blocked)
    }

    function savedByComfy() {
        return TestFiles.list(comfy + "/output").length
    }

    // The asset that the job that ended drew into.
    function assetId() {
        return Refs.assetOf(panel.status.result.ref).asset_id
    }

    // "Open in Review" shows the round of the job that ended, its first take current.
    function opensInReview() {
        const result = panel.status.result
        panel.status.openButton.click()
        const review = shell.docks.review.content
        tryVerify(() => review.visible && review.grid.currentRunId === result.run_id, 30000,
                  "Review shows " + result.run_id + "; it shows " + review.grid.currentRunId + ", " + review.message.text)
        compare(review.grid.currentTake, 1)
        verify(String(review.detail.assetRef).endsWith("/" + assetId()), "of its asset: " + review.detail.assetRef)
        showPanel()
    }

    function test_1_three_pictures_are_drawn_and_opened() { // spec: IMG-142, APP-112
        const models = panel.modelField.box
        tryVerify(() => models.visible && models.displayText === "Small test model", 30000,
                  "the default model is chosen among several: " + JSON.stringify(panel.profiles))
        compare(models.model.map(m => m.text), ["Small test model", "Qwen-Image 2.1 Turbo"])
        compare(line("modelName"), "", "a list, and not the one name")
        // The core reads the files as soon as it sees ComfyUI, so they may be checked already.
        tryVerify(() => line("modelState").startsWith("Ready."), 30000, line("modelState"))
        says("modelAddOns", "1 add-on is on.")
        says("refusedModel", "“Broken test model” can't be used: `files` has no file with the role `vae`.")
        verify(panel.negativeField.visible, "this model takes a negative text")
        panel.promptField.text = "a red cube on a table"
        panel.negativeField.text = "a ball"
        panel.countBox.currentIndex = 2
        compare(panel.blocked, "")
        panel.generateButton.click()
        for (let n = 1; n <= 3; ++n) {
            if (n > 1)
                goOn("until-" + n)
            says("runTitle", "Picture " + n + " of 3")
        }
        goOn("on")
        says("runTitle", "Done: 3 pictures.")
        says("modelState", "Ready.")
        compare(panel.status.result.files.length, 3)
        compare(panel.lastSeeds.length, 3)
        opensInReview()
    }

    function test_2_a_second_run_goes_into_the_same_asset() { // spec: IMG-142
        const before = {asset: assetId(), run: panel.status.result.run_id}
        verify(panel.newRoundBox.visible)
        panel.newRoundBox.forceActiveFocus()
        keyClick(Qt.Key_Space)
        verify(panel.newRound, "a new round of the last picture")
        panel.generateButton.click()
        says("runTitle", "Picture 1 of 3")
        goOn("on")
        says("runTitle", "Done: 3 pictures.")
        compare(assetId(), before.asset)
        verify(panel.status.result.run_id !== before.run, "a round of its own")
        opensInReview()
        compare(shell.docks.review.content.grid.rounds.length, 2)
    }

    function test_3_a_cancel_keeps_the_first_picture() { // spec: IMG-142, CORE-160
        panel.generateButton.click()
        says("runTitle", "Picture 1 of 3")
        tryVerify(() => savedByComfy() === 1, 30000, "the first picture is finished")
        panel.status.cancelButton.click()
        says("runTitle", "Stopped early: 1 of 3 pictures is finished.")
        compare(line("runHint"), "You cancelled the rest. What is finished is kept: open it in Review.")
        stoppedResult = panel.status.job.result
        opensInReview()
    }

    function test_4_a_missing_file_is_named_until_it_is_there() { // spec: IMG-099, IMG-142
        const aside = TestFiles.newDir("aside") + "/draw.safetensors"
        verify(TestFiles.copy(modelFile, aside) && TestFiles.remove(modelFile), "the file is away")
        panel.generateButton.click()
        says("missingFile", "draw.safetensors, 9 B, folder “diffusion_models”")
        says("modelState", "A file of this model is missing. Download it into the folder named here, below ComfyUI's folder "
                           + "“models”, then press “Check again”.")
        verify(panel.sendProblem.startsWith("Nothing was started. A model file is missing"), panel.sendProblem)
        verify(!panel.generateButton.enabled)
        missingRow = panel.profile
        // Still away.
        panel.modelField.checkButton.click()
        verify(TestFiles.copy(aside, modelFile), "the file is back")
        tryVerify(() => {
            if (panel.modelField.checkButton.visible)
                panel.modelField.checkButton.click()
            return panel.modelField.usable
        }, 30000, "Check again sees it: " + line("modelState"))
        compare([line("missingFile"), panel.blocked], ["", ""])
    }

    function test_5_one_picture_is_finished_from_the_panel() { // spec: IMG-142, APP-112
        panel.countBox.currentIndex = 0
        panel.generateButton.click()
        says("runTitle", "Picture 1 of 1")
        goOn("on")
        says("runTitle", "Done: 1 picture.")
        const draft = {asset: assetId(), run: panel.status.result.run_id}
        const button = panel.status.finishButton
        tryVerify(() => button.visible && button.button.enabled, 30000, "it can be finished: " + button.why)
        button.button.click()
        says("runTitle", "Finishing the picture.")
        goOn("on")
        says("runTitle", "Done: the picture is finished.")
        compare(assetId(), draft.asset)
        verify(panel.status.result.run_id !== draft.run, "a round of its own")
        verify(!button.visible, "a finished picture isn't finished again")
        opensInReview()
        // Review has the button for the draft, and none for the finished picture.
        shell.docks.review.setAsCurrentTab()
        const review = shell.docks.review.content
        const inReview = review.finishButton
        tryVerify(() => review.visible && !!inReview.take && inReview.take.run_id === panel.status.result.run_id, 10000,
                  "Review has read the finished picture")
        verify(!inReview.visible)
        review.grid.choose(draft.run, 1, false)
        tryVerify(() => inReview.visible && inReview.button.enabled, 30000, "the draft can be finished")
        showPanel()
    }

    // ---- the shapes -----------------------------------------------------------------------------

    // A tool's answer.
    function coreCall(name, args) {
        let out = null
        CoreCall.call(Core, name, args, {owner: tc, ok: r => { out = r }, error: e => { out = {refused: e} }})
        tryVerify(() => out !== null, 100000, name + " answers")
        verify(!out.refused, name + " was refused: " + JSON.stringify(out.refused))
        return out
    }

    // What `value` is made of: the kind of each value under its key, a list by its first entry.
    function made(value) {
        if (value === null)
            return "null"
        if (Array.isArray(value))
            return value.length > 0 ? [made(value[0])] : []
        if (typeof value !== "object")
            return typeof value
        const out = {}
        for (const key of Object.keys(value).sort())
            out[key] = made(value[key])
        return out
    }

    function sameShape(real, built, what) {
        verify(real && built, what)
        compare(JSON.stringify(made(real)), JSON.stringify(made(built)), what)
    }

    function test_6_the_kits_shapes_are_the_cores() { // spec: IMG-099, IMG-142
        const add = {best_for: ["tests"], add_ons: [Shapes.imageAddOn()]}
        const profiles = coreCall("image.profiles", {})
        const usable = Shapes.imageProfiles([Shapes.imageProfile(add)], [Shapes.refusedProfile("broken", "Broken test model")])
        sameShape(profiles.structured, usable.structured, "image.profiles")
        sameShape(missingRow, Shapes.imageProfile(Object.assign(
                      Shapes.filesMissing([Shapes.missingFile("draw.safetensors", 9, "diffusion_models")]), add)),
                  "a model whose file is missing")

        const sent = coreCall("image.generate", {prompt: "a red cube on a table", width: 512, height: 768, batch_count: 2})
        sameShape(sent.structured, Shapes.imageRequested("j", "a", [1, 2]).structured, "image.generate")
        const job = coreCall("job.wait", {job_id: sent.structured.job_id}).structured.job
        compare(job.status, "succeeded", JSON.stringify(job.error))
        const ref = "lil://0123456789abcdef/gallery/" + sent.structured.asset_id
        const done = Shapes.imageJobDone("j", ref, 2, 2).result
        sameShape(job.result, done, "a job that is done")
        sameShape(stoppedResult, Shapes.imageJobDone("j", ref, 1, 3, {stopped: {why: "cancelled"}}).result,
                  "a job that was stopped early")
        const finishing = coreCall("image.finish", {ref: job.result.structured.ref})
        sameShape(finishing.structured, Shapes.imageFinishing("j", "a").structured, "image.finish")
        const finished = coreCall("job.wait", {job_id: finishing.structured.job_id}).structured.job
        compare([finished.status, finished.kind], ["succeeded", Shapes.finishJob({}).kind], JSON.stringify(finished.error))
        sameShape(finished.result, Shapes.imageJobDone("j", ref, 1, 1).result, "a finish that is done")
        const runs = coreCall("asset.get", {project: "gallery", asset_id: sent.structured.asset_id}).structured.candidate_runs
        for (const [run, pass] of [[job.result.structured.run_id, "draft"], [finished.result.structured.run_id, "finish"]]) {
            const recipe = runs.find(r => r.run_id === run).recipe
            const built = Shapes.pictureRecipe(pass)
            compare([recipe.source, recipe.pass, recipe.profile.id, typeof recipe.prompt],
                    [built.source, built.pass, built.profile.id, "string"], pass)
        }
        // The paths and the refs are built alike too.
        const plain = text => String(text).replace(/r_\d{8}_\d{4}(_\w+)?(?=[/_])/g, "RUN").replace(/\/\/[0-9a-f]{16}\//, "//WS/")
        for (const [real, built] of [[job.result.structured.files, done.structured.files],
                                     [job.result.structured.handoff.refs, done.structured.handoff.refs],
                                     [[job.result.structured.ref], [done.structured.ref]]])
            compare(real.map(plain), built.map(plain))
    }
}
