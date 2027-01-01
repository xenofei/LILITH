// The Generate panel (plan FP; Appendix H "Picture tools" and "Picture jobs", Appendix J "App
// state"): what it sends, the words of every state, the numbers it corrects, the count of the
// pictures, that no state holds it up (a core that goes away, a job nobody knows, a second request),
// and what generate.json keeps. On FakeCore with CoreShapes' picture tools; no ComfyUI is asked.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "../qml/panels/generate/generateCall.js" as Call
import "CoreShapes.js" as Shapes
import "ShellScene.js" as ShellScene

TestCase {
    id: tc
    name: "Generate"
    when: windowShown
    width: 200
    height: 100

    readonly property string prompt: "a red cube on a table"
    readonly property string home: "0123456789abcdef"
    readonly property string otherWorkspace: "fedcba9876543210"
    readonly property string ref: "lil://" + home + "/sketchbook/img_20261230_0901_0a1b"

    A11yWalk { id: walk }

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
    }

    // The shell's part that the panel uses.
    Component {
        id: shellComponent
        QtObject {
            property var asked: []
            function openPanelOn(id, method, arg, focus) {
                asked = asked.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property var shell: null
            property string stateDir
            readonly property alias panel: panel
            width: 420
            height: 1000
            visible: true

            GeneratePanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Generate"
                shell: host.shell
                stateDir: host.stateDir
                shown: true
                stateWriteMs: 40
            }
        }
    }

    function init() {
        TestFiles.captureMessages()
    }

    // The prompt is in no message the app writes, and no binding failed.
    function cleanup() {
        const said = TestFiles.capturedMessages()
        TestFiles.stopCapture()
        for (const line of said)
            verify(!/TypeError|ReferenceError/.test(line), line)
        for (const line of said)
            verify(line.indexOf("red cube") < 0, "a message holds the prompt")
    }

    function open_(core, name) {
        return Object.keys(core._open).map(id => core.calls.find(c => c.id === id)).filter(c => c && c.name === name)
    }

    // Answers the open reads: the models `profiles`, those that can't be used and the engines `engines`.
    function answerReads(core, profiles, engines, refused) {
        for (const c of open_(core, "image.profiles"))
            core.respond(c.id, Shapes.imageProfiles(profiles, refused))
        for (const c of open_(core, "engines.status"))
            core.respond(c.id, Shapes.tool({engines: engines || [ShellScene.comfy()]}))
    }

    // A panel whose models are read: {core, panel, shell, host}. `over`: {profiles, refused, engines, dir, core}.
    function make(over) {
        const o = over || {}
        const core = o.core || createTemporaryObject(fakeComponent, tc)
        const shell = createTemporaryObject(shellComponent, tc)
        const host = createTemporaryObject(hostComponent, tc, {core: core, shell: shell, stateDir: o.dir || ""})
        verify(host, "the panel's window")
        tryVerify(() => host.active && host.panel.height > 0, 3000, "the window is there")
        tryVerify(() => open_(core, "image.profiles").length === 1, 3000, "the models are read")
        answerReads(core, o.profiles || [Shapes.imageProfile()], o.engines, o.refused)
        return {core: core, panel: host.panel, shell: shell, host: host}
    }

    // Presses Generate on `prompt` and returns the open call.
    function send(t) {
        if (t.panel.promptField.text === "")
            t.panel.promptField.text = prompt
        t.panel.generateButton.click()
        const sent = open_(t.core, "image.generate")
        compare(sent.length, 1, "one request is out: " + t.panel.blocked)
        return sent[0]
    }

    // Sends, and answers with job `id` and one seed for each picture.
    function run(t, id, seeds) {
        const c = send(t)
        t.core.respond(c.id, Shapes.imageRequested(id, "img_" + id, seeds || [11, 22, 33, 44]))
        compare(t.panel.status.jobId, id)
    }

    function event(t, id, data) {
        t.core.emit("job:" + id, "event", data)
    }

    function status(t, job) {
        event(t, job.job_id, Shapes.jobStatusEvent(job))
    }

    // The window is in the workspace `id` now.
    function go(t, id) {
        t.core.applyState({connection: "ready", workspace: {id: id, path: "D:/art/" + id}})
    }

    function lineOf(item, name) {
        const line = findChild(item, name)
        verify(line, name)
        return line.visible ? line.text : ""
    }

    // ---- the call's values ----------------------------------------------------------------------

    function test_the_nearest_side_a_model_takes_data() {
        return [{tag: "as it is", n: 832, side: 832}, {tag: "down", n: 839, side: 832}, {tag: "up", n: 840, side: 848},
                {tag: "too small", n: 3, side: 512}, {tag: "too large", n: 99999, side: 2048},
                {tag: "a minimum between two multiples", n: 100, side: 512, over: {min_side: 500}},
                {tag: "a maximum between two multiples", n: 9000, side: 2032, over: {max_side: 2047}}]
    }

    function test_the_nearest_side_a_model_takes(row) { // spec: IMG-142
        compare(Call.nearestSide(row.n, Shapes.imageProfile(row.over)), row.side)
    }

    function test_the_size_of_the_nearest_shape_data() {
        return [{tag: "the same shape", size: [832, 1216], near: [1248, 1824]},
                {tag: "wider than all", size: [2048, 512], near: [2016, 1152]},
                {tag: "higher than all", size: [512, 2048], near: [1248, 1824]},
                {tag: "nearly a square", size: [1024, 1120], near: [1536, 1536]},
                {tag: "the first of two", size: [512, 512], near: [1024, 1024], sizes: [[1024, 1024], [2048, 2048]]},
                {tag: "no sizes", size: [512, 512], near: undefined, sizes: []}]
    }

    function test_the_size_of_the_nearest_shape(row) { // spec: IMG-142, PFP-R22
        compare(Call.nearestShape(row.size[0], row.size[1], row.sizes || large().presets), row.near)
    }

    function test_the_seeds_the_core_takes_data() {
        return [{tag: "zero", text: "0", seed: 0}, {tag: "the largest", text: "9007199254740991", seed: 9007199254740991},
                {tag: "one more", text: "9007199254740992", seed: null}, {tag: "spaces", text: " 7 ", seed: 7},
                {tag: "negative", text: "-1", seed: null}, {tag: "a fraction", text: "1.5", seed: null},
                {tag: "words", text: "seven", seed: null}, {tag: "nothing", text: "", seed: null}]
    }

    function test_the_seeds_the_core_takes(row) { // spec: IMG-142
        compare(Call.seedOf(row.text), row.seed)
    }

    function test_which_picture_a_node_draws() { // spec: IMG-142
        compare([1, 99, 100, 199, 200, 832, "301", "402.0.1", undefined, null, "x"].map(Call.pictureOf),
                [0, 0, 1, 1, 2, 8, 3, 4, 0, 0, 0])
    }

    // ---- what is sent ---------------------------------------------------------------------------

    function test_what_is_sent_at_first() { // spec: IMG-142, APP-156
        const t = make()
        compare(t.panel.blocked, "Write what the picture should show.")
        t.panel.promptField.field.forceActiveFocus()
        for (const ch of "a cube")
            keyClick(ch === " " ? Qt.Key_Space : ch)
        compare(t.panel.blocked, "")
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        const sent = open_(t.core, "image.generate")
        compare(sent.length, 1)
        compare(sent[0].args, {prompt: "a cube", width: 1024, height: 1024, seed_mode: "random", batch_count: 4,
                               profile: "anima", project: "sketchbook"})
    }

    function test_what_the_fields_send() { // spec: IMG-142
        const t = make({profiles: [Shapes.imageProfile(), Shapes.imageProfile({id: "other", name: "Other", is_default: false,
                                                                               uses_negative: true, best_for: ["places", "objects"]})]})
        verify(!t.panel.negativeField.visible, "this model takes no negative text")
        verify(t.panel.modelField.box.visible, "several models are a choice")
        t.panel.modelField.box.activated(1)
        verify(t.panel.negativeField.visible)
        compare(lineOf(t.panel, "modelHint"), "Best for places, objects.")
        t.panel.negativeField.text = "a ball"
        t.panel.sizeField.box.activated(1)
        t.panel.countBox.currentIndex = 1
        t.panel.seedField.box.activated(1)
        compare(t.panel.blocked, "Write what the picture should show.")
        t.panel.promptField.text = prompt
        compare(t.panel.blocked, "Type a seed from 0 to 9007199254740991, or choose Random.")
        t.panel.seedField.text = "9007199254740992"
        verify(!t.panel.generateButton.enabled, "a seed the core doesn't take")
        t.panel.seedField.text = "9007199254740991"
        compare(send(t).args, {prompt: prompt, negative: "a ball", width: 832, height: 1216, seed_mode: "fixed",
                               seed: 9007199254740991, batch_count: 2, profile: "other", project: "sketchbook"})
    }

    // A number is corrected on leaving the field, and the panel says so; also one that is typed and
    // not left yet when the request goes out.
    function test_a_size_the_model_doesnt_take_is_corrected() { // spec: IMG-142
        const t = make()
        const size = t.panel.sizeField
        size.widthField.forceActiveFocus()
        size.widthField.text = "900"
        t.panel.promptField.field.forceActiveFocus()
        compare([size.sizeWidth, size.sizeHeight, size.widthField.text], [896, 1024, "896"])
        compare(size.note, "The width was changed to 896. Each side is a multiple of 16, from 512 to 2048.")
        compare(size.box.displayText, "Your own size")
        size.heightField.text = "tall"
        size.commit()
        compare(size.heightField.text, "1024", "no number: the one before stays")
        // The same model read again leaves a half typed number alone.
        size.widthField.text = "8"
        t.core.emit("engines", "event", {engine: "comfyui"})
        tryVerify(() => open_(t.core, "image.profiles").length === 1, 3000)
        answerReads(t.core, [Shapes.imageProfile()])
        wait(20)
        compare(size.widthField.text, "8")
        compare([send(t).args.width, size.widthField.text], [512, "512"])
        size.box.activated(3)
        compare([size.sizeWidth, size.sizeHeight, size.note], [1344, 768, ""])
        compare(size.box.model, ["Square 1024 × 1024", "Portrait 832 × 1216", "Landscape 1216 × 832",
                                 "Landscape 1344 × 768", "Your own size"])
    }

    // A model whose own sizes are larger.
    function large(over) {
        return Shapes.imageProfile(Object.assign({id: "large", name: "Large", is_default: false, multiple: 32,
                                                  presets: [[1536, 1536], [1248, 1824], [1824, 1248], [2016, 1152]]}, over))
    }

    function sizeOf(t) {
        const size = t.panel.sizeField
        compare([size.widthField.text, size.heightField.text], [String(size.sizeWidth), String(size.sizeHeight)])
        return [size.sizeWidth, size.sizeHeight]
    }

    function test_another_model_keeps_the_shape_data() {
        return [{tag: "square", at: 0, small: [1024, 1024], large: [1536, 1536], name: "Square 1536 × 1536"},
                {tag: "portrait", at: 1, small: [832, 1216], large: [1248, 1824], name: "Portrait 1248 × 1824"},
                {tag: "landscape", at: 2, small: [1216, 832], large: [1824, 1248], name: "Landscape 1824 × 1248"},
                {tag: "wide", at: 3, small: [1344, 768], large: [2016, 1152], name: "Landscape 2016 × 1152"}]
    }

    function test_another_model_keeps_the_shape(row) { // spec: IMG-142, PFP-R22
        const t = make({profiles: [Shapes.imageProfile(), large()]})
        const size = t.panel.sizeField
        size.box.activated(row.at)
        // What was said of a number typed before is no longer true.
        size.widthField.text = String(row.small[0] + 1)
        size.commit()
        verify(size.note !== "")
        t.panel.modelField.box.activated(1)
        compare([sizeOf(t), size.note, size.box.displayText], [row.large, "", row.name])
        t.panel.modelField.box.activated(0)
        compare([sizeOf(t), size.note, size.box.currentIndex], [row.small, "", row.at])
    }

    function test_another_model_only_corrects_a_typed_size() { // spec: IMG-142, PFP-R22
        const t = make({profiles: [Shapes.imageProfile(), large()]})
        const size = t.panel.sizeField
        size.widthField.text = "1008"
        size.heightField.text = "704"
        size.commit()
        t.panel.modelField.box.activated(1)
        compare(sizeOf(t), [1024, 704])
        compare(size.note, "The width was changed to 1024. Each side is a multiple of 32, from 512 to 2048.")
        // Also a number that is typed and not left yet, over one of the model's own sizes.
        size.box.activated(0)
        size.widthField.text = "900"
        t.panel.modelField.box.activated(0)
        compare(sizeOf(t), [896, 1536])
        // One of the model's own sizes, typed and not left yet, is that size.
        size.widthField.text = "1216"
        size.heightField.text = "832"
        t.panel.modelField.box.activated(1)
        compare([sizeOf(t), size.note], [[1824, 1248], ""])
    }

    function test_the_first_size_is_the_models_first() { // spec: IMG-142
        const t = make({profiles: [Shapes.imageProfile({is_default: false}), large({is_default: true})]})
        compare([sizeOf(t), t.panel.sizeField.note], [[1536, 1536], ""])
        // The same model read again, with other sizes, changes nothing.
        t.core.emit("engines", "event", {engine: "comfyui"})
        tryVerify(() => open_(t.core, "image.profiles").length === 1, 3000)
        answerReads(t.core, [large({is_default: true, presets: [[2048, 2048]]})])
        tryCompare(t.panel.sizeField.box, "count", 2, 3000, "the new list is there")
        compare(sizeOf(t), [1536, 1536])
    }

    // One of the other model's sizes, typed for this one, is this one's own business.
    function test_a_size_that_was_kept_isnt_changed_by_the_first_read() { // spec: APP-157, PFP-R22
        const dir = TestFiles.newDir("generate")
        const profiles = [Shapes.imageProfile(), large()]
        const t = make({dir: dir, profiles: profiles})
        t.panel.modelField.box.activated(1)
        t.panel.sizeField.widthField.text = "1024"
        t.panel.sizeField.heightField.text = "1024"
        t.panel.sizeField.commit()
        t.host.destroy()
        tryVerify(() => (kept(dir) || {}).profile === "large", 3000, "it is written")
        const u = make({dir: dir, core: t.core, profiles: profiles})
        compare([u.panel.profile.id, sizeOf(u), u.panel.sizeField.note, u.panel.sizeField.box.displayText],
                ["large", [1024, 1024], "", "Your own size"])
    }

    // ---- the model's states -----------------------------------------------------------------------

    function test_the_model_says_what_it_needs_data() {
        const unknown = {state: "unknown", why: Shapes.elsewhere}
        return [
            {tag: "ready", profile: {}, usable: true, says: "Ready."},
            {tag: "never checked", profile: {state: "unchecked"}, usable: true,
             says: "Ready. Its files are checked once, before the first picture. That can take a few minutes."},
            {tag: "another ComfyUI", profile: unknown, usable: false,
             says: "This model can't be used right now. " + Shapes.elsewhere + " When that is put right, press “Check again”."},
            {tag: "no ComfyUI", profile: {state: "unknown", why: "ComfyUI is not configured."}, usable: false,
             engines: [ShellScene.comfy({class: "none", state: "stopped", launch_profile: null})],
             says: "ComfyUI isn't set up yet. It is the free program that draws the pictures on this PC. Install it, "
                   + "write its folder into suite.toml as “root” under [engines.comfyui], then start LILITH again."},
            {tag: "a file missing", usable: false,
             profile: Shapes.filesMissing([Shapes.missingFile("example_model.safetensors", 4294967296, "diffusion_models")]),
             says: "A file of this model is missing. Download it into the folder named here, below ComfyUI's folder "
                   + "“models”, then press “Check again”.",
             file: "example_model.safetensors, 4 GiB, folder “diffusion_models”"},
            {tag: "a file only in the cloud", usable: false,
             profile: Shapes.filesMissing([Shapes.missingFile("example_model.safetensors", 4294967296, "diffusion_models", Shapes.onlyInTheCloud)]),
             says: "A file of this model can't be used yet. The line below says why. Put that right, then press “Check again”.",
             file: "example_model.safetensors, 4 GiB, folder “diffusion_models”. It is there, but only in the cloud: keep it on this device."},
            {tag: "two files that can't be used", usable: false,
             profile: Shapes.filesMissing([Shapes.missingFile("example_model.safetensors", 4294967296, "diffusion_models", Shapes.anotherFile),
                                           Shapes.missingFile("example_vae.safetensors", 4294967296, "vae", Shapes.onlyInTheCloud)]),
             says: "Files of this model can't be used yet. The lines below say why. Put that right, then press “Check again”.",
             file: "example_model.safetensors, 4 GiB, folder “diffusion_models”. The file with that name there is another one."},
            {tag: "one file missing, and one that can't be used", usable: false,
             profile: Shapes.filesMissing([Shapes.missingFile("example_model.safetensors", 4294967296, "diffusion_models"),
                                           Shapes.missingFile("example_vae.safetensors", 4294967296, "vae", Shapes.onlyInTheCloud)]),
             says: "Files of this model are missing or can't be used yet. Where a line below says why a file can't be used, "
                   + "put that right. Download the rest, each into the folder named here, below ComfyUI's folder “models”, "
                   + "then press “Check again”.",
             file: "example_model.safetensors, 4 GiB, folder “diffusion_models”"}
        ]
    }

    function test_the_model_says_what_it_needs(row) { // spec: IMG-099, IMG-142
        const t = make({profiles: [Shapes.imageProfile(row.profile)], engines: row.engines})
        t.panel.promptField.text = prompt
        compare(lineOf(t.panel, "modelName"), "Anima")
        compare(lineOf(t.panel, "modelState"), row.says)
        compare(t.panel.generateButton.enabled, row.usable)
        compare(t.panel.modelField.checkButton.visible, !row.usable)
        compare(t.panel.blocked, row.usable ? "" : "This model can't draw yet. “Model” above says why.")
        if (row.file)
            compare(lineOf(t.panel, "missingFile"), row.file)
        if (row.usable)
            return
        // Put right, and checked again.
        t.panel.modelField.checkButton.click()
        tryVerify(() => open_(t.core, "image.profiles").length === 1, 3000, "it is read again")
        answerReads(t.core, [Shapes.imageProfile()])
        compare(t.panel.blocked, "")
    }

    function test_the_add_ons_that_are_on_are_counted() { // spec: IMG-099
        const t = make({profiles: [Shapes.imageProfile({add_ons: [Shapes.imageAddOn(), Shapes.imageAddOn()]})]})
        compare(lineOf(t.panel, "modelAddOns"), "2 add-ons are on.")
    }

    // A broken copy hides the model that comes with LILITH: nothing can be drawn, and the panel says
    // why and what to do, not that LILITH itself is at fault.
    function test_a_broken_copy_of_the_only_model() { // spec: IMG-099, IMG-142
        const broken = Shapes.refusedProfile("anima", "My Anima")
        const t = make({profiles: [], refused: [broken]})
        t.panel.promptField.text = prompt
        compare(lineOf(t.panel, "modelState"),
                "No model can be used. The library holds a broken copy, named below. Correct it, or take it out of the "
                + "library, then press “Check again”.")
        compare(lineOf(t.panel, "refusedModel"), "“My Anima” can't be used: `files` has no file with the role `vae`.")
        compare(t.panel.blocked, "There is no model to draw with. See “Model” above.")
        // Taken out of the library.
        t.panel.modelField.checkButton.click()
        tryVerify(() => open_(t.core, "image.profiles").length === 1, 3000, "it is read again")
        answerReads(t.core, [Shapes.imageProfile()])
        compare([lineOf(t.panel, "modelState"), t.panel.blocked], ["Ready.", ""])
        compare(findChild(t.panel, "refusedModel"), null)
    }

    // The model chosen before is refused now: the default one is used, and the line says why. Put
    // right, it is the chosen one again.
    function test_a_chosen_model_that_is_refused_now() { // spec: IMG-099, IMG-142
        const usual = Shapes.imageProfile()
        const other = Shapes.imageProfile({id: "other", name: "Other", is_default: false})
        const t = make({profiles: [usual, other]})
        t.panel.modelField.box.activated(1)
        compare(t.panel.profile.id, "other")
        const read = (profiles, refused) => {
            t.core.emit("engines", "event", {engine: "comfyui"})
            tryVerify(() => open_(t.core, "image.profiles").length === 1, 3000)
            answerReads(t.core, profiles, undefined, refused)
        }
        read([usual], [Shapes.refusedProfile("other", "Other", "x".repeat(900))])
        compare([t.panel.profile.id, lineOf(t.panel, "modelName"), lineOf(t.panel, "modelState")], ["anima", "Anima", "Ready."])
        compare(lineOf(t.panel, "refusedModel"), "“Other” can't be used: " + "x".repeat(399) + "…")
        compare(send(t).args.profile, "anima")
        read([usual, other])
        compare(t.panel.profile.id, "other")
    }

    function test_models_that_cant_be_read_can_be_read_again() { // spec: IMG-142
        const core = createTemporaryObject(fakeComponent, tc)
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        compare(lineOf(host.panel, "modelState"), "Reading which models there are.")
        tryVerify(() => open_(core, "image.profiles").length === 1, 3000)
        core.respond(open_(core, "image.profiles")[0].id, Shapes.refusal("store.io", "The profiles can't be read."))
        compare(lineOf(host.panel, "modelState"), "The list of models can't be read: The profiles can't be read.")
        host.panel.modelField.checkButton.click()
        tryVerify(() => open_(core, "image.profiles").length === 1, 3000)
        answerReads(core, [Shapes.imageProfile()])
        compare(lineOf(host.panel, "modelState"), "Ready.")
    }

    // ---- the request's states ----------------------------------------------------------------------

    function test_the_words_of_each_state_data() {
        const q = (sub, over) => Shapes.imageJob("job_1", "queued", Object.assign({substatus: sub}, over || {}))
        const r = (sub, over) => Shapes.imageJob("job_1", "running", Object.assign({substatus: sub}, over || {}))
        const failed = (code, message, over) => Shapes.imageJobFailed("job_1", code, message, over)
        const keptIn = "The pictures were made, and are kept in this folder: `.lilith/staging/st_0123456789abcdef`"
        const stopped = why => ({stopped: why === "cancelled" ? {why: why}
                                          : {why: why, error: Shapes.errorBody("comfyui.execution_failed", "ComfyUI reported a fault.")}})
        return [
            {tag: "waiting", job: q("waiting"), title: "Waiting behind other work.",
             hint: "It starts by itself. The Jobs panel shows what comes before it.", cancel: true},
            {tag: "paused by you", job: q("queue_paused", {pause_reasons: ["manual"]}), title: "Paused by you.",
             hint: "Resume the queue in the Jobs panel, and your pictures are drawn.", cancel: true},
            {tag: "paused by a full screen", job: q("queue_paused", {pause_reasons: ["fullscreen"]}), title: "Paused while fullscreen.",
             hint: "It goes on by itself when no program fills the screen any more.", cancel: true},
            {tag: "no memory yet", job: q("waiting_for_vram"), title: "Waiting for free memory on the graphics card.",
             hint: "It starts by itself. Closing other programs that use the graphics card helps.", cancel: true},
            {tag: "starting", job: q("submitting"), title: "Getting ready to draw.",
             hint: "ComfyUI, the program that draws the pictures, may have to start first. That can take a minute.", cancel: true},
            {tag: "checking the files", job: q("submitting"), unchecked: true, title: "Checking the model's files.",
             hint: "This is done once, before the first picture with this model. It can take a few minutes.", cancel: true},
            {tag: "in ComfyUI's queue", job: q("queued_in_engine"), title: "Waiting for its turn in ComfyUI.",
             hint: "It starts by itself.", cancel: true},
            {tag: "loading", job: r("executing", {phase: "loading_models"}), title: "Loading the model.",
             hint: "The first request after a start takes the longest.", cancel: true},
            {tag: "drawing", job: r("executing", {phase: "sampling"}), title: "Drawing", hint: "", cancel: true},
            {tag: "drawing a picture", job: r("executing", {phase: "sampling", progress: {value: 3, max: 20, node: "102"}}),
             title: "Picture 1 of 4", hint: "", cancel: true},
            {tag: "tried again", job: r("retrying_2_of_3"), title: "Something went wrong, so it is tried again (2 of 3).",
             hint: "You don't have to do anything.", cancel: true},
            {tag: "saving", job: r("ingesting"), title: "Saving the pictures.", hint: "", cancel: true},
            {tag: "stopping", job: r("cancelling"), title: "Stopping.", hint: "Pictures that are already finished are kept.",
             cancel: true},
            {tag: "a state of a later core", job: r("dreaming"), title: "This request is “dreaming”, which this version doesn't know.",
             hint: "The Jobs panel shows more about it.", cancel: true},
            {tag: "done", job: Shapes.imageJobDone("job_1", ref, 4, 4), title: "Done: 4 pictures.",
             hint: "Open them in Review to choose the ones you like.", open: true},
            {tag: "one done", job: Shapes.imageJobDone("job_1", ref, 1, 1), title: "Done: 1 picture.",
             hint: "Open it in Review to look at it closely.", open: true},
            {tag: "stopped by you", job: Shapes.imageJobDone("job_1", ref, 2, 4, stopped("cancelled")),
             title: "Stopped early: 2 of 4 pictures are finished.",
             hint: "You cancelled the rest. What is finished is kept: open it in Review.", open: true},
            {tag: "stopped by a fault", job: Shapes.imageJobDone("job_1", ref, 1, 4, stopped("failed")),
             title: "Stopped early: 1 of 4 pictures is finished.",
             hint: "Then it failed: ComfyUI reported a fault. What is finished is kept: open it in Review.", open: true},
            {tag: "cancelled", job: Shapes.imageJob("job_1", "cancelled"), title: "Cancelled. No picture was made.",
             hint: "Press Generate to start again."},
            {tag: "ComfyUI stopped", retry: true, title: "ComfyUI stopped before the pictures were finished.",
             job: failed("comfyui.unreachable", "ComfyUI stopped answering.", {substatus: "interrupted"}),
             hint: "ComfyUI stopped answering. Press Retry to draw them again."},
            {tag: "the core stopped", retry: true, title: "LILITH stopped before the pictures were finished.",
             job: failed("core.unreachable", "The core stopped while the job ran.", {substatus: "interrupted"}),
             hint: "The core stopped while the job ran. Press Retry to draw them again."},
            {tag: "another ComfyUI", retry: true, title: "ComfyUI can't be used right now, so no picture was made.",
             job: failed("comfyui.unreachable", Shapes.elsewhere),
             hint: Shapes.elsewhere + " Then press Retry: LILITH starts ComfyUI itself when it isn't running."},
            {tag: "a file went missing", retry: true, title: "A file of the model is missing, so no picture was made.",
             job: failed("model.missing", "A model file is missing. Put it there and try again."),
             hint: "A model file is missing. Put it there and try again. Press Retry when it is there."},
            {tag: "failed", retry: true, title: "It failed, so no picture was added.",
             job: failed("comfyui.execution_failed", "ComfyUI reported a fault."),
             hint: "ComfyUI reported a fault. Press Retry to try again."},
            // The pictures were made and couldn't be added: the last line names their folder.
            {tag: "not recorded", retry: true, title: "It failed, so no picture was added.",
             job: failed("manifest.needs_repair", "The manifest can't be read. " + "It is long. ".repeat(60) + "\n" + keptIn),
             hint: ("The manifest can't be read. " + "It is long. ".repeat(60)).substring(0, 399 - keptIn.length) + "…\n" + keptIn
                   + "\nPress Retry to try again."},
            {tag: "not recorded, in few words", retry: true, title: "It failed, so no picture was added.",
             job: failed("manifest.needs_repair", "The manifest can't be read.\n" + keptIn),
             hint: "The manifest can't be read.\n" + keptIn + "\nPress Retry to try again."},
            {tag: "failed for good", title: "It failed, so no picture was added.", job: failed("core.bug", "Something broke."),
             hint: "Something broke. Press Generate to send a new request."}
        ]
    }

    function test_the_words_of_each_state(row) { // spec: IMG-142, APP-156
        const t = make({profiles: [Shapes.imageProfile(row.unchecked ? {state: "unchecked"} : {})]})
        run(t, "job_1")
        status(t, row.job)
        compare(lineOf(t.panel, "runTitle"), row.title)
        compare(lineOf(t.panel, "runHint"), row.hint)
        compare(t.panel.status.cancelButton.visible, !!row.cancel)
        compare(t.panel.status.openButton.visible, !!row.open)
        compare(t.panel.status.retryButton.visible, !!row.retry)
        compare(t.panel.blocked, "", "another request can be sent in every state")
        for (const word of ["node", "sampler", "latent", "batch", "vae"])
            verify(!new RegExp("\\b" + word, "i").test(row.title + " " + row.hint), "no " + word + " in plain words")
    }

    function test_the_words_of_a_finish_data() {
        const q = (sub, over) => Shapes.imageJob("job_2", "queued", Object.assign({substatus: sub}, over || {}))
        const r = (sub, over) => Shapes.imageJob("job_2", "running", Object.assign({substatus: sub}, over || {}))
        const failed = (code, message, over) => Shapes.imageJobFailed("job_2", code, message, over)
        const keptIn = "The pictures were made, and are kept in this folder: `.lilith/staging/st_0123456789abcdef`"
        return [
            {tag: "paused by you", job: q("queue_paused", {pause_reasons: ["manual"]}), title: "Paused by you.",
             hint: "Resume the queue in the Jobs panel, and your picture is finished.", cancel: true},
            {tag: "starting", job: q("submitting"), title: "Getting ready to finish the picture.",
             hint: "ComfyUI, the program that draws the pictures, may have to start first. That can take a minute.", cancel: true},
            {tag: "checking the files", job: q("submitting"), unchecked: true, title: "Checking the model's files.",
             hint: "This is done once, before it finishes its first picture. It can take a few minutes.", cancel: true},
            {tag: "finishing", job: r("executing", {phase: "sampling"}), title: "Finishing the picture.", hint: "", cancel: true},
            {tag: "its node is named", job: r("executing", {phase: "sampling", progress: {value: 3, max: 20, node: "102"}}),
             title: "Finishing the picture.", hint: "", cancel: true},
            {tag: "saving", job: r("ingesting"), title: "Saving the picture.", hint: "", cancel: true},
            {tag: "stopping", job: r("cancelling"), title: "Stopping.", hint: "The draft is kept.", cancel: true},
            {tag: "done", job: Shapes.imageJobDone("job_2", ref, 1, 1), title: "Done: the picture is finished.",
             hint: "Open it in Review. It is a round of its own, beside its draft.", open: true},
            {tag: "cancelled", job: Shapes.imageJob("job_2", "cancelled"), title: "Cancelled. The picture wasn't finished.",
             hint: "The draft is still in Review."},
            {tag: "ComfyUI stopped", retry: true, title: "ComfyUI stopped before the picture was finished.",
             job: failed("comfyui.unreachable", "ComfyUI stopped answering.", {substatus: "interrupted"}),
             hint: "ComfyUI stopped answering. Press Retry to try again."},
            {tag: "another ComfyUI", retry: true, title: "ComfyUI can't be used right now, so the picture wasn't finished.",
             job: failed("comfyui.unreachable", Shapes.elsewhere),
             hint: Shapes.elsewhere + " Then press Retry: LILITH starts ComfyUI itself when it isn't running."},
            {tag: "a file went missing", retry: true, title: "A file of the model is missing, so the picture wasn't finished.",
             job: failed("model.missing", "A model file is missing. Put it there and try again."),
             hint: "A model file is missing. Put it there and try again. Press Retry when it is there."},
            {tag: "not recorded", retry: true, title: "It failed, so the picture wasn't finished.",
             job: failed("store.io", "The manifest can't be written.\n" + keptIn),
             hint: "The manifest can't be written.\n" + keptIn + "\nPress Retry to try again."},
            {tag: "failed for good", title: "It failed, so the picture wasn't finished.", job: failed("core.bug", "Something broke."),
             hint: "Something broke."}
        ]
    }

    function test_the_words_of_a_finish(row) { // spec: IMG-142, APP-156
        const t = make({profiles: [Shapes.imageProfile(row.unchecked ? {finish: {state: "unchecked", missing: []}} : {})]})
        one(t)
        finish(t)
        status(t, Shapes.finishJob(row.job))
        compare(lineOf(t.panel, "runTitle"), row.title)
        compare(lineOf(t.panel, "runHint"), row.hint)
        compare(t.panel.status.cancelButton.visible, !!row.cancel)
        compare(t.panel.status.openButton.visible, !!row.open)
        compare(t.panel.status.retryButton.visible, !!row.retry)
        verify(!t.panel.status.finishButton.visible, "a finished picture isn't finished again")
    }

    // "Picture 2 of 4" counts the different pictures that progress named, whatever their order.
    function test_the_pictures_are_counted_by_what_progress_names() { // spec: IMG-142
        const t = make()
        run(t, "job_1")
        const title = () => lineOf(t.panel, "runTitle")
        status(t, Shapes.imageJob("job_1", "running"))
        compare(title(), "Drawing")
        for (const [node, says] of [["3", "Drawing"], ["301", "Picture 1 of 4"], ["302", "Picture 1 of 4"],
                                    ["101", "Picture 2 of 4"], ["301", "Picture 2 of 4"], ["402", "Picture 3 of 4"]]) {
            event(t, "job_1", Shapes.jobProgressAt(node, 1, 20))
            compare(title(), says, "at node " + node)
        }
        // It gives way to other work, and starts again from its first picture.
        status(t, Shapes.imageJob("job_1", "queued"))
        status(t, Shapes.imageJob("job_1", "running"))
        compare(title(), "Drawing")
        event(t, "job_1", {kind: "unresponsive", on: true})
        compare(lineOf(t.panel, "runHint"),
                "ComfyUI hasn't said anything for a while. It may still be working: you can wait, or press Cancel.")
        event(t, "job_1", Shapes.jobProgressAt("101", 2, 20))
        compare([title(), lineOf(t.panel, "runHint")], ["Picture 1 of 4", ""])
    }

    function test_the_preview_shows_while_it_draws() { // spec: APP-031, APP-114
        const t = make()
        run(t, "job_1")
        status(t, Shapes.imageJob("job_1", "running"))
        verify(!t.panel.status.preview.visible, "no frame yet")
        const png = "iVBORw0KGgoAAAANSUhEUgAAAAMAAAABCAIAAACUgoPjAAAADUlEQVR4nGNgYPgPQQAL/gL+kc2Z/gAAAABJRU5ErkJggg=="
        t.core.emitFromCore("preview:job_1", "event", {format: "png", data_b64: png})
        tryVerify(() => t.panel.status.preview.visible, 3000, "the frame shows")
        verify(t.panel.status.preview.height > 0)
        status(t, Shapes.imageJobDone("job_1", ref, 4, 4))
        verify(!t.panel.status.preview.visible, "nothing of it is left at the end")
    }

    // ---- nothing holds it up ------------------------------------------------------------------------

    // Cancel is there from the click on: pressed before the answer, it goes out with the job's id.
    function test_cancel_works_from_the_click_on() { // spec: IMG-142, CORE-160
        const t = make()
        const c = send(t)
        compare(lineOf(t.panel, "runTitle"), "Sending your request.")
        verify(t.panel.status.cancelButton.visible)
        t.panel.status.cancelButton.click()
        compare(lineOf(t.panel, "runTitle"), "Cancelling your request.")
        compare(open_(t.core, "job.cancel").length, 0)
        t.core.respond(c.id, Shapes.imageRequested("job_1", "img_1", [1]))
        const cancel = open_(t.core, "job.cancel")
        compare(cancel.length, 1)
        compare(cancel[0].args, {job_id: "job_1"})
        compare(lineOf(t.panel, "runTitle"), "Stopping.")
        t.core.respond(cancel[0].id, Shapes.tool({job: Shapes.imageJob("job_1", "cancelled")}))
        compare(lineOf(t.panel, "runTitle"), "Cancelled. No picture was made.")
    }

    function test_a_cancel_that_fails_can_be_pressed_again() { // spec: CORE-160
        const t = make()
        run(t, "job_1")
        status(t, Shapes.imageJob("job_1", "running"))
        t.panel.status.cancelButton.click()
        t.core.respond(open_(t.core, "job.cancel")[0].id, Shapes.refusal("store.io", "The job can't be written."))
        compare(lineOf(t.panel, "runProblem"), "It wasn't cancelled: The job can't be written.")
        verify(t.panel.status.cancelButton.enabled)
        t.panel.status.cancelButton.click()
        t.core.respond(open_(t.core, "job.cancel")[0].id, Shapes.refusal("job.unknown", "There is no job here."))
        compare(lineOf(t.panel, "runTitle"), "This request isn't known any more.")
        compare(t.panel.blocked, "")
    }

    function test_a_request_that_is_refused_data() {
        return [{tag: "refused", error: Shapes.errorBody("params.invalid", "This asset is blocked."),
                 says: "Nothing was started. This asset is blocked."},
                {tag: "never sent", error: Shapes.unreachable("notConnected"),
                 says: "Nothing was started. The core isn't connected, so nothing was sent. Try again once it is."},
                {tag: "lost on the way", error: Shapes.unreachable("closed"),
                 says: "The connection was lost before an answer came, so your request may have been taken. "
                       + "Look in the Jobs panel before you send it again."}]
    }

    function test_a_request_that_is_refused(row) { // spec: IMG-142
        const t = make()
        const c = send(t)
        compare(t.panel.blocked, "Your request is on its way.")
        t.core.respond(c.id, {status: "error", error: row.error})
        compare(lineOf(t.panel, "blocked"), row.says)
        verify(!t.panel.status.visible, "nothing is followed")
        verify(t.panel.generateButton.enabled, "it can be sent again")
        send(t)
        compare(t.panel.sendProblem, "", "the line is gone with the next request")
    }

    function test_a_slow_answer_can_be_left() { // spec: IMG-142
        const t = make()
        const c = send(t)
        t.panel.status.answerIsSlow()
        verify(t.panel.status.slowLine.visible)
        t.panel.status.slowLine.button.click()
        compare(t.panel.blocked, "")
        verify(!t.panel.status.visible)
        compare(t.core.cancelled, [c.id])
        verify(lineOf(t.panel, "blocked").startsWith("The answer was too slow in coming"))
    }

    // The core goes away and comes back, and the job went on, ended or is gone meanwhile.
    function test_the_core_goes_and_comes_back_data() {
        return [{tag: "it went on", snapshot: Shapes.imageJob("job_1", "running"), title: "Drawing"},
                {tag: "it is done", snapshot: Shapes.imageJobDone("job_1", ref, 4, 4), title: "Done: 4 pictures."},
                {tag: "nobody knows it", snapshot: Shapes.jobGone("job_1"), title: "This request isn't known any more."}]
    }

    function test_the_core_goes_and_comes_back(row) { // spec: IMG-142, APP-029
        const t = make()
        run(t, "job_1")
        status(t, Shapes.imageJob("job_1", "running"))
        t.core.applyState({connection: "connecting"})
        compare(lineOf(t.panel, "runTitle"), "LILITH's core is away.")
        verify(!t.panel.status.cancelButton.enabled)
        compare(t.panel.blocked, "LILITH's core isn't connected. This comes back by itself.")
        verify(!t.panel.generateButton.enabled)
        t.core.applyState({connection: "ready"})
        t.core.emit("job:job_1", "snapshot", row.snapshot)
        compare(lineOf(t.panel, "runTitle"), row.title)
        compare(t.panel.blocked, "")
    }

    // A second request waits in the core; the panel follows the newest and says that one is still out.
    function test_a_second_request_while_one_runs() { // spec: IMG-142
        const t = make()
        run(t, "job_1")
        status(t, Shapes.imageJob("job_1", "running"))
        const c = send(t)
        compare(lineOf(t.panel, "runTitle"), "Sending your request.")
        // Refused, the first one is still there.
        t.core.respond(c.id, Shapes.refusal("params.invalid", "No."))
        compare(lineOf(t.panel, "runTitle"), "Drawing")
        run(t, "job_2")
        status(t, Shapes.imageJob("job_2", "queued"))
        compare(lineOf(t.panel, "runTitle"), "Waiting behind other work.")
        compare(lineOf(t.panel, "earlierRuns"), "An earlier request isn't finished yet. The Jobs panel shows it.")
        run(t, "job_3")
        compare(lineOf(t.panel, "earlierRuns"), "2 earlier requests aren't finished yet. The Jobs panel shows them.")
        t.core.emit("job:job_1", "event", Shapes.jobStatusEvent(Shapes.imageJobDone("job_1", ref, 4, 4)))
        t.core.emit("job:job_2", "snapshot", Shapes.jobGone("job_2"))
        compare(lineOf(t.panel, "earlierRuns"), "")
        compare([t.core.subscriberCount("job:job_1"), t.core.subscriberCount("job:job_2")], [0, 0])
        compare(t.panel.status.jobId, "job_3")
        // And one after a request that is done (`cleanup` finds a binding that failed on the way).
        status(t, Shapes.imageJob("job_3", "running"))
        status(t, Shapes.imageJobDone("job_3", ref, 4, 4))
        run(t, "job_4")
        status(t, Shapes.imageJob("job_4", "queued"))
        compare(lineOf(t.panel, "runTitle"), "Waiting behind other work.")
    }

    function test_retry_follows_the_new_job() { // spec: IMG-142, CORE-146
        const t = make()
        run(t, "job_1")
        status(t, Shapes.imageJobFailed("job_1", "comfyui.unreachable", "ComfyUI stopped answering.", {substatus: "interrupted"}))
        t.panel.status.retryButton.forceActiveFocus()
        t.panel.status.retryButton.click()
        const c = open_(t.core, "job.retry")
        compare(c[0].args, {job_id: "job_1"})
        t.core.respond(c[0].id, Shapes.tool({job: Shapes.imageJob("job_2", "queued"), retry_of: "job_1"}))
        compare(t.panel.status.jobId, "job_2")
        t.core.emit("job:job_2", "snapshot", Shapes.imageJob("job_2", "running"))
        event(t, "job_2", Shapes.jobProgressAt("201", 1, 20))
        compare(lineOf(t.panel, "runTitle"), "Picture 1 of 4")
        compare(lineOf(t.panel, "earlierRuns"), "")
        tryVerify(() => t.panel.status.cancelButton.activeFocus, 2000, "the keyboard went on to Cancel")
        status(t, Shapes.imageJobDone("job_2", ref, 4, 4))
        verify(!t.panel.seedField.useButton.visible, "it drew with new seeds, which nobody told")
        tryVerify(() => t.panel.status.openButton.activeFocus, 2000, "and to Open in Review")
        // A new round goes to the asset it drew into, not to that of the request that failed.
        t.panel.newRoundBox.click()
        compare(send(t).args.asset_id, "img_20261230_0901_0a1b")
    }

    // ---- another workspace ----------------------------------------------------------------------------

    // A job belongs to the workspace it was asked for in: in another one the panel shows none, counts
    // none and keeps its fields; back again, it finds its job again.
    function test_a_job_stays_in_its_workspace() { // spec: IMG-142, APP-157
        const dir = TestFiles.newDir("generate")
        const t = make({dir: dir})
        const p = t.panel
        const offers = () => [p.seedField.useButton.visible, p.newRoundBox.visible]
        run(t, "job_1")
        run(t, "job_2", [11])
        status(t, Shapes.imageJobDone("job_2", ref, 1, 1))
        t.core.respond(send(t).id, Shapes.refusal("params.invalid", "No."))
        compare([p.status.earlier, p.sendProblem], [1, "Nothing was started. No."])
        compare(offers(), [true, true])
        go(t, home)
        compare([p.status.jobId, p.status.earlier], ["job_2", 1], "the same workspace, told again")

        go(t, otherWorkspace)
        compare([p.status.jobId, p.status.visible, p.status.earlier, p.sendProblem], ["", false, 0, ""])
        compare(offers(), [false, false])
        compare([t.core.subscriberCount("job:job_1"), t.core.subscriberCount("job:job_2")], [0, 0])
        compare([p.promptField.text, p.blocked], [prompt, ""])
        compare(kept(dir).last, {job_id: "job_2", workspace: home})

        go(t, home)
        compare(lineOf(p, "runTitle"), "Looking for your last request.")
        t.core.emit("job:job_2", "snapshot", Shapes.imageJobDone("job_2", ref, 1, 1))
        compare([lineOf(p, "runTitle"), lineOf(p, "earlierRuns")], ["Done: 1 picture.", ""])
        compare(offers(), [true, true])

        // The last job is the other workspace's by now.
        go(t, otherWorkspace)
        run(t, "job_3")
        compare(kept(dir).last, {job_id: "job_3", workspace: otherWorkspace})
        go(t, home)
        compare(p.status.jobId, "")
        go(t, otherWorkspace)
        compare(p.status.jobId, "job_3")
    }

    // Found again after a restart: in its own workspace only.
    function test_a_kept_job_is_looked_for_in_its_workspace() { // spec: APP-157
        const dir = TestFiles.newDir("generate")
        const t = make({dir: dir})
        run(t, "job_1")
        t.host.destroy()
        tryVerify(() => t.core.subscriberCount("job:job_1") === 0, 3000, "the panel is gone")
        const core = createTemporaryObject(fakeComponent, tc, {workspace: {id: otherWorkspace, path: "D:/art/other"}})
        const u = make({dir: dir, core: core})
        compare([u.panel.status.visible, core.subscriberCount("job:job_1")], [false, 0])
        go(u, home)
        compare(lineOf(u.panel, "runTitle"), "Looking for your last request.")
        verify(core.subscriberCount("job:job_1") > 0)
    }

    // What was sent before the change and is answered after it belongs to the workspace it was sent in.
    function test_an_answer_that_comes_in_another_workspace_data() {
        const lost = {status: "error", error: Shapes.unreachable("closed")}
        const again = Shapes.tool({job: Shapes.imageJob("job_2", "queued"), retry_of: "job_1"})
        return [
            {tag: "a request", call: "image.generate", answer: Shapes.imageRequested("job_2", "img_2", [22]), job: "job_2"},
            {tag: "a request that is lost", call: "image.generate", answer: lost, job: "job_1"},
            {tag: "Retry", call: "job.retry", answer: again, job: "job_2"},
            {tag: "a Retry that is lost", call: "job.retry", answer: lost, job: "job_1"},
            {tag: "a finish", call: "image.finish", answer: Shapes.imageFinishing("job_2", "img_job_1"), job: "job_2"},
            {tag: "a finish that is lost", call: "image.finish", answer: lost, job: "job_1"}
        ]
    }

    function test_an_answer_that_comes_in_another_workspace(row) { // spec: IMG-142
        const t = make()
        const p = t.panel
        const pressed = {"image.generate": p.generateButton, "job.retry": p.status.retryButton,
                         "image.finish": p.status.finishButton.button}[row.call]
        const press = () => {
            run(t, "job_1", [11])
            status(t, row.call === "job.retry" ? Shapes.imageJobFailed("job_1", "comfyui.unreachable", "ComfyUI stopped answering.")
                                               : Shapes.imageJobDone("job_1", ref, 1, 1))
            pressed.click()
            const c = open_(t.core, row.call)
            compare(c.length, 1)
            return c[0]
        }
        let c = press()
        go(t, otherWorkspace)
        const shows = () => [p.status.visible, p.status.jobId, p.sendProblem, p.blocked]
        compare(shows(), [false, "", "", ""], "nothing of it is shown")
        t.core.respond(c.id, row.answer)
        compare(shows(), [false, "", "", ""], "nor of its answer")
        go(t, home)
        compare([p.status.jobId, lineOf(p, "runProblem"), p.sendProblem], [row.job, "", ""])

        // Nor does it take the place of a job that this workspace has.
        c = press()
        go(t, otherWorkspace)
        p.generateButton.click()
        t.core.respond(open_(t.core, "image.generate").pop().id, Shapes.imageRequested("job_3", "img_3", [33]))
        t.core.respond(c.id, row.answer)
        compare([p.status.jobId, p.last.job_id, p.status.earlier, p.sendProblem, lineOf(p, "runProblem")],
                ["job_3", "job_3", 0, "", ""])
    }

    // ---- after a request ------------------------------------------------------------------------------

    function test_open_in_review_names_the_round() { // spec: APP-112, IMG-142
        const t = make()
        run(t, "job_1")
        status(t, Shapes.imageJobDone("job_1", ref, 4, 4))
        t.panel.status.openButton.click()
        compare(t.shell.asked, [{id: "review", method: "showView", arg: {ref: ref, view: "grid", run: "r_20261230_0901"}, focus: true}])
    }

    // A request that made one picture, `job_1`.
    function one(t) {
        run(t, "job_1", [11])
        status(t, Shapes.imageJobDone("job_1", ref, 1, 1))
    }

    // Presses "Finish this one", which becomes `job_2`.
    function finish(t) {
        t.panel.status.finishButton.button.click()
        const sent = open_(t.core, "image.finish")
        compare(sent.length, 1, "one picture is to be finished")
        compare(sent[0].args, {ref: ref + "@candidate/r_20261230_0901/r_20261230_0901_1.png"})
        t.core.respond(sent[0].id, Shapes.imageFinishing("job_2", "img_job_1"))
        compare(t.panel.status.jobId, "job_2")
    }

    function test_when_a_picture_can_be_finished_data() {
        const missing = Shapes.filesMissing([Shapes.missingFile("example_finish.safetensors", 4182230672, "diffusion_models")])
        return [
            {tag: "one picture", there: true, on: true},
            {tag: "never checked", finish: {state: "unchecked", missing: []}, there: true, on: true},
            {tag: "one of four, stopped", requested: 4, over: {stopped: {why: "cancelled"}}, there: true, on: true},
            {tag: "two pictures", made: 2, requested: 2},
            {tag: "a model without a finish", finish: null},
            {tag: "a file missing", finish: missing, there: true, why: missing.why},
            {tag: "another ComfyUI", finish: {state: "unknown", why: Shapes.elsewhere, missing: []}, there: true, why: Shapes.elsewhere}
        ]
    }

    function test_when_a_picture_can_be_finished(row) { // spec: IMG-099, IMG-142, APP-156
        const t = make({profiles: [Shapes.imageProfile("finish" in row ? {finish: row.finish} : {})]})
        const made = row.made || 1
        run(t, "job_1", [11, 22, 33, 44].slice(0, row.requested || made))
        const button = t.panel.status.finishButton
        verify(!button.visible, "not before it is done")
        status(t, Shapes.imageJobDone("job_1", ref, made, row.requested || made, row.over))
        compare([button.visible, button.visible && button.button.enabled], [!!row.there, !!row.on])
        compare(button.why, row.why || "")
        compare(walk.report(t.panel), [])
        if (!row.why)
            return
        // Off, it is a tab stop that says why.
        t.panel.status.openButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(button.activeFocus, "the next stop")
        tryVerify(() => button.tip.visible, 3000, "its tip shows")
        compare(button.tip.contentItem.text, row.why)
        verify(LilShim.accessibleOf(button).name.indexOf(row.why) > 0, LilShim.accessibleOf(button).name)
    }

    function test_a_picture_is_finished() { // spec: IMG-142, CORE-160
        const dir = TestFiles.newDir("generate")
        const t = make({dir: dir})
        one(t)
        const s = t.panel.status
        s.openButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(s.finishButton.button.activeFocus, "after Open in Review")
        keyClick(Qt.Key_Return)
        compare([s.finishButton.text, s.finishButton.button.enabled], ["Finishing…", false])
        const c = open_(t.core, "image.finish")
        t.core.respond(c[0].id, Shapes.imageFinishing("job_2", "img_job_1"))
        status(t, Shapes.finishJob(Shapes.imageJob("job_2", "running")))
        compare(lineOf(t.panel, "runTitle"), "Finishing the picture.")
        tryVerify(() => s.cancelButton.activeFocus, 2000, "the keyboard went on to Cancel")
        compare(kept(dir).last, {job_id: "job_2", workspace: home})
        status(t, Shapes.finishJob(Shapes.imageJobDone("job_2", ref, 1, 1, {run_id: "r_20261230_0902"})))
        s.openButton.click()
        compare(t.shell.asked, [{id: "review", method: "showView", arg: {ref: ref, view: "grid", run: "r_20261230_0902"}, focus: true}])
        // The seed is still the last picture's.
        compare(t.panel.lastSeeds, [11])
    }

    // No seed is offered for a finished picture when nobody told the draft's.
    function test_a_finish_of_a_picture_whose_seed_isnt_known_data() {
        return [{tag: "after Retry", seeds: [11], retried: true},
                {tag: "one of four, stopped", seeds: [11, 22, 33, 44], over: {stopped: {why: "cancelled"}}}]
    }

    function test_a_finish_of_a_picture_whose_seed_isnt_known(row) { // spec: IMG-142
        const t = make()
        let draft = "job_1"
        run(t, draft, row.seeds)
        if (row.retried) {
            status(t, Shapes.imageJobFailed(draft, "comfyui.unreachable", "ComfyUI stopped answering."))
            t.panel.status.retryButton.click()
            draft = "job_1_again"
            t.core.respond(open_(t.core, "job.retry")[0].id, Shapes.tool({job: Shapes.imageJob(draft, "queued"), retry_of: "job_1"}))
        }
        status(t, Shapes.imageJobDone(draft, ref, 1, row.seeds.length, row.over))
        verify(!t.panel.seedField.useButton.visible)
        finish(t)
        status(t, Shapes.finishJob(Shapes.imageJobDone("job_2", ref, 1, 1, {run_id: "r_20261230_0902"})))
        compare(t.panel.lastSeeds, [])
        verify(!t.panel.seedField.useButton.visible)
    }

    // Asked why it is off, it looks again, once each time: a file may be there by now, and nothing tells
    // of one. The reason stays while the answer is out.
    function test_a_finish_that_is_off_looks_again_data() {
        return [{tag: "the pointer", pointer: true}, {tag: "the keyboard"}]
    }

    function test_a_finish_that_is_off_looks_again(row) { // spec: IMG-099, APP-156
        const missing = Shapes.filesMissing([Shapes.missingFile("example_finish.safetensors", 4182230672, "diffusion_models")])
        const t = make({profiles: [Shapes.imageProfile({finish: missing})]})
        one(t)
        const answer = finish => answerReads(t.core, [Shapes.imageProfile({finish: finish})])
        const s = t.panel.status
        // The read that follows the job's end is out of the way.
        tryVerify(() => { answer(missing); return !t.panel.profilesRead._gate.running }, 5000)
        const ask = on => {
            const at = on ? s.finishButton : s.openButton
            if (row.pointer)
                mouseMove(at, 5, 5)
            else
                at.forceActiveFocus(Qt.TabFocusReason)
        }
        const reads = () => open_(t.core, "image.profiles").length
        ask(true)
        tryVerify(() => reads() === 1 && s.finishButton.tip.visible, 3000, "it is read again")
        let flickers = 0
        s.finishButton.tip.visibleChanged.connect(() => ++flickers)
        compare(s.finishButton.tip.contentItem.text, missing.why, "while it is read")
        answer(missing)
        wait(1100)
        compare([reads(), flickers, s.finishButton.tip.contentItem.text], [0, 0, missing.why], "once for each time")
        ask(false)
        tryVerify(() => !s.finishButton.tip.visible, 3000)
        ask(true)
        tryVerify(() => reads() === 1, 3000, "and again the next time")
        answer({state: "installed", missing: []})
        verify(s.finishButton.button.enabled, "the file is there")
        compare(s.finishButton.button.activeFocus, !row.pointer, "the keyboard stays with it")
    }

    function test_a_finish_that_is_refused_data() {
        const folder = "The manifest can't be written.\nIt is kept in this folder: `.lilith/staging/st_0123456789abcdef`"
        return [
            {tag: "a file missing", answer: Shapes.refusal("model.missing", "A model file is missing."), reads: 1,
             says: "It wasn't finished: A model file is missing."},
            {tag: "signed off meanwhile", answer: Shapes.refusal("status.invalid_transition", "This take has left its round."),
             says: "It wasn't finished: This take has left its round."},
            {tag: "a folder", answer: Shapes.refusal("store.io", folder), says: "It wasn't finished: " + folder},
            {tag: "not sent", answer: {status: "error", error: Shapes.unreachable("notConnected")},
             says: "It wasn't finished: the core isn't connected, so nothing was sent."},
            {tag: "no answer", answer: {status: "error", error: Shapes.unreachable("closed")},
             says: "The connection was lost before an answer came, so the picture may be on its way. "
                   + "Look in the Jobs panel before you press again."}
        ]
    }

    function test_a_finish_that_is_refused(row) { // spec: IMG-142
        const t = make()
        one(t)
        // The read that follows the job's end is out of the way.
        tryVerify(() => { answerReads(t.core, [Shapes.imageProfile()]); return !t.panel.profilesRead._gate.running }, 5000)
        t.panel.status.finishButton.button.click()
        t.core.respond(open_(t.core, "image.finish")[0].id, row.answer)
        compare(lineOf(t.panel, "runProblem"), row.says)
        compare(lineOf(t.panel, "runTitle"), "Done: 1 picture.")
        verify(t.panel.status.finishButton.button.enabled, "it can be pressed again")
        compare(open_(t.core, "image.profiles").length, row.reads || 0)
    }

    // Generate is pressed while the finish's answer is out: the new request is the one shown, and the
    // finish counts as an earlier one.
    function test_a_request_before_the_finish_is_answered() { // spec: IMG-142
        const t = make()
        one(t)
        t.panel.status.finishButton.button.click()
        const c = open_(t.core, "image.finish")[0]
        run(t, "job_3")
        t.core.respond(c.id, Shapes.imageFinishing("job_2", "img_job_1"))
        compare([t.panel.status.jobId, t.panel.last.job_id], ["job_3", "job_3"])
        compare(lineOf(t.panel, "earlierRuns"), "An earlier request isn't finished yet. The Jobs panel shows it.")
        status(t, Shapes.finishJob(Shapes.imageJobDone("job_2", ref, 1, 1)))
        compare(lineOf(t.panel, "earlierRuns"), "")
    }

    function test_the_seeds_can_be_used_again() { // spec: IMG-142
        const t = make()
        const seeds = t.panel.seedField
        run(t, "job_1", [11, 22, 9007199254740991])
        verify(!seeds.useButton.visible, "not before it is done")
        status(t, Shapes.imageJobDone("job_1", ref, 3, 3))
        compare(seeds.takeBox.model, ["Take 1: 11", "Take 2: 22", "Take 3: 9007199254740991"])
        seeds.takeBox.currentIndex = 2
        seeds.useButton.click()
        compare([seeds.mode, seeds.text, seeds.box.displayText], ["fixed", "9007199254740991", "Fixed"])
        compare(send(t).args.seed, 9007199254740991)
    }

    // Off at first, and only once a request made a picture; the round goes to that asset.
    function test_a_new_round_of_the_last_picture() { // spec: IMG-142
        const t = make()
        verify(!t.panel.newRoundBox.visible)
        run(t, "job_1")
        status(t, Shapes.imageJobFailed("job_1", "core.bug", "Something broke."))
        verify(!t.panel.newRoundBox.visible, "no picture, no asset")
        run(t, "job_2")
        status(t, Shapes.imageJobDone("job_2", ref, 4, 4))
        verify(t.panel.newRoundBox.visible)
        verify(!t.panel.newRoundBox.checked)
        let c = send(t)
        compare(c.args.asset_id, undefined)
        t.core.respond(c.id, Shapes.refusal("params.invalid", "No."))
        t.panel.newRoundBox.forceActiveFocus()
        for (const [key, on] of [[Qt.Key_Space, true], [Qt.Key_Return, false], [Qt.Key_Enter, true]]) {
            keyClick(key)
            compare([t.panel.newRoundBox.checked, t.panel.newRound], [on, on])
        }
        c = send(t)
        compare([c.args.project, c.args.asset_id], ["sketchbook", "img_20261230_0901_0a1b"])
        t.core.respond(c.id, Shapes.refusal("params.invalid", "No."))
        // Another workspace holds no such asset.
        go(t, otherWorkspace)
        verify(!t.panel.newRoundBox.visible)
        compare(send(t).args.asset_id, undefined)
    }

    // ---- generate.json ----------------------------------------------------------------------------------

    function kept(dir) {
        const text = TestFiles.read(dir + "/generate.json")
        return text ? JSON.parse(text) : null
    }

    function test_the_fields_and_the_last_job_come_back() { // spec: APP-157, IMG-142
        const dir = TestFiles.newDir("generate")
        const t = make({dir: dir, profiles: [Shapes.imageProfile(), Shapes.imageProfile({id: "other", name: "Other", is_default: false})]})
        compare(kept(dir), null, "opening it writes nothing")
        t.panel.modelField.box.activated(1)
        t.panel.sizeField.box.activated(1)
        t.panel.countBox.currentIndex = 1
        t.panel.seedField.box.activated(1)
        t.panel.seedField.text = "77"
        t.panel.promptField.text = prompt
        tryVerify(() => (kept(dir) || {}).prompt === prompt, 3000, "it is written a moment after the last change")
        run(t, "job_1", [77, 78])
        compare(kept(dir), {version: 1, prompt: prompt, negative: "", width: 832, height: 1216, seed_mode: "fixed", seed: 77,
                            count: 2, profile: "other", new_round: false,
                            last: {job_id: "job_1", workspace: home}})
        // The app closes in the middle, with a change not written yet.
        t.panel.promptField.text = prompt + ", evening"
        t.host.destroy()
        tryVerify(() => t.core.subscriberCount("job:job_1") === 0, 3000, "the panel is gone")
        compare(kept(dir).prompt, prompt + ", evening")

        const u = make({dir: dir, core: t.core, profiles: [Shapes.imageProfile(), Shapes.imageProfile({id: "other", name: "Other", is_default: false})]})
        compare([u.panel.promptField.text, u.panel.sizeField.box.displayText, u.panel.countBox.displayText,
                 u.panel.seedField.text, u.panel.profile.id],
                [prompt + ", evening", "Portrait 832 × 1216", "2", "77", "other"])
        compare(lineOf(u.panel, "runTitle"), "Looking for your last request.")
        compare(u.panel.blocked, "", "it waits for nothing")
        u.core.emit("job:job_1", "snapshot", Shapes.imageJob("job_1", "running", {progress: {value: 1, max: 20, node: "201"}}))
        compare(lineOf(u.panel, "runTitle"), "Drawing", "how many were asked for isn't known any more")
        status(u, Shapes.imageJobDone("job_1", ref, 2, 2))
        compare(lineOf(u.panel, "runTitle"), "Done: 2 pictures.")
        verify(u.panel.newRoundBox.visible)
    }

    // ---- the keyboard and the screen reader ----------------------------------------------------------------

    function test_every_control_is_named_and_reached_in_order() { // spec: APP-156
        const t = make({profiles: [Shapes.imageProfile({uses_negative: true}), Shapes.imageProfile({id: "other", name: "Other", is_default: false})]})
        t.panel.forceActiveFocus()
        verify(t.panel.promptField.field.activeFocus, "the prompt has the keyboard first")
        run(t, "job_1")
        status(t, Shapes.imageJobDone("job_1", ref, 4, 4))
        t.panel.seedField.box.activated(1)
        t.panel.seedField.text = "77"
        compare(walk.report(t.panel), [])
        const p = t.panel
        const order = [p.modelField.box, p.promptField.field, p.negativeField.field, p.sizeField.box, p.sizeField.widthField,
                       p.sizeField.heightField, p.countBox, p.seedField.box, p.seedField.field, p.seedField.takeBox,
                       p.seedField.useButton, p.newRoundBox, p.generateButton, p.status.openButton]
        p.modelField.box.forceActiveFocus(Qt.TabFocusReason)
        for (let i = 0; i < order.length; ++i) {
            verify(order[i].activeFocus, "stop " + (i + 1) + ": " + LilShim.accessibleOf(order[i]).name)
            const y = order[i].mapToItem(p.scroller, 0, 0).y
            verify(y >= -1 && y + order[i].height <= p.scroller.height + 1, "stop " + (i + 1) + " is in view")
            keyClick(Qt.Key_Tab)
        }
    }
}
