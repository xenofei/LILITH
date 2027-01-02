// grab_generate: the Generate panel in every state the plan lists, offscreen, on FakeCore: up to five states
// beside each other in one picture, as <grab dir>/generate-<group>-<variant>.png (LIL_GRAB_DIR, else
// CMake's build/<preset>/grabs) for the reviewer. The variants: `usual`, the width of the right area;
// `longer`, the same with every text 30 % longer; `narrow`, a much narrower panel with the longer texts.
// `generate-shell.png` is the panel in its place in the whole window.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as ShellScene

TestCase {
    id: tc
    name: "GrabGenerate"
    when: windowShown
    width: 200
    height: 100

    readonly property string ref: "lil://0123456789abcdef/sketchbook/img_20261230_0901_0a1b"
    // A red cube on a table, 26 x 38.
    readonly property string frame: "iVBORw0KGgoAAAANSUhEUgAAABoAAAAmCAIAAABVkBxPAAAEsElEQVR42u3RzQqzuAKAYW9oNmctCIIgCKISVIJKsBLaIjHGn6ZqUxOjuau5tpk7OF2cs/vgXT+b17IjYkedHVE76u2I2dFgR6MdTXY029HLjrgdve1osaPVjjY7+tiRsKOvHe12JO1I2dFhR9qOTju67MhYTkKcpHMS6iS9kzAnGZxkdJLJSWYneTkJd5K3kyxOsjrJ5iQfJxFO8nWS3UmkkygnOZxEO8npJJeTGMsFxAWdC6gLehcwFwwuGF0wuWB2wcsF3AVvFywuWF2wueDjAuGCrwt2F0gXKBccLtAuOF1wucBYXkq8tPNS6qW9lzIvHbx09NLJS2cvfXkp99K3ly5eunrp5qUfLxVe+vXS3UullyovPbxUe+nppZeXGsvPiZ93fk79vPdz5ueDn49+Pvn57OcvP+d+/vbzxc9XP9/8/OPnws+/fr77ufRz5eeHn2s/P/388nNjBZAEsAsgDWAfQBbAIYBjAKcAzgF8BZAH8B3AJYBrALcAfgIoAvgN4B5AGUAVwCOAOoBnAK8AGissSFh0YUHDog8LFhZDWIxhMYXFHBavsOBh8Q6LJSzWsNjC4hMWIiy+YbGHhQwLFRZHWOiwOMPiCgtjxRWJqy6uaFz1ccXiaoirMa6muJrj6hVXPK7ecbXE1RpXW1x94krE1Teu9riScaXi6ogrHVdnXF1xZSyACEAdQBSgHiAG0ADQCNAE0AzQCyAO0BugBaAVoA2gD0ACoC9AO0ASIAXQAZAG6AToAshYWU2yustqmtV9VrOsHrJ6zOopq+esfmU1z+p3Vi9ZvWb1ltWfrBZZ/c3qPatlVqusPrJaZ/WZ1VdWGws2BDYdbChsetgw2AywGWEzwWaGzQs2HDZv2CywWWGzweYDGwGbL2x22EjYKNgcsNGwOWFzwcZYJSYl7kpMS9yXmJV4KPFY4qnEc4lfJeYlfpd4KfFa4q3EnxKLEn9LvJdYlliV+CixLvFZ4qvExkJ3gu4dulN079GdofuA7uPf//nrv4buEt0Vuh/ortH9RPcL3Y11e5Lbs7s96e3Z357s9hxuz5+421Penur2PG5PfXuet+d1exoLtwS3HW4pbnvcMtwOuP2Jw63ErcLtgVuN2xO3F26N9SDkQboHoQ/SPwh7kOFBfuIeRD6IepDjQfSDnA9yPYixWkpa2rWUtrRvKWvp0NKfuJbKlqqWHi3VLT1berXUWB0jHes6RjvWd4x1bOjYT1zHZMdUx46O6Y6dHbs6Ziw2Ejb+K1A29mxkbBzY+BPHRslGxcaDjZqNJxsvNhprmsk0d9NMp7mfZjbNwzT/xE2znGY1zcc062k+p/maZmNxTjjvOKec95wzzgfOf+I4l5wrzg/ONecn5xfnxloXsi7dutB16deFrcuwLj9x6yLXRa3LsS56Xc51udbFWGIjYuvERsXWi42JbRDbT5zYpNiU2A6xabGdYrvEZiwpiBSdFFSKXgomxSDFT5wUUgolxSGFluKU4pLCWHoneu/0TvXe653pfdD7T5zepd6V3g+9a72fer/0biyjiFGdUdSo3ihm1GDUT5xR0ihl1GGUNuo06jLq37O5/T/sD/eH+8P9n7l/APOxcyFCqd1oAAAAAElFTkSuQmCC"

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
    }

    Component {
        id: panelComponent
        GeneratePanel {
            title: "Generate"
            shown: true
        }
    }

    Component {
        id: shellComponent
        ShellWindow {}
    }

    Component {
        id: sheetComponent
        Window {
            readonly property alias row: row
            visible: true
            color: Theme.bg
            Row {
                id: row
                spacing: 8
            }
        }
    }

    function answer(core, profile, engines, refused) {
        for (const c of core.calls.filter(c => c.id in core._open)) {
            if (c.name === "image.profiles")
                core.respond(c.id, Shapes.imageProfiles(Array.isArray(profile) ? profile : [Shapes.imageProfile(profile || {})], refused))
            else if (c.name === "engines.status")
                core.respond(c.id, Shapes.tool({engines: engines || [ShellScene.comfy()]}))
        }
    }

    // Sends the panel's request and gives it the job `id`.
    function send(core, panel, id) {
        panel.generateButton.click()
        const c = core.calls.filter(c => c.name === "image.generate" && c.id in core._open)[0]
        verify(c, "a request is out: " + panel.blocked)
        core.respond(c.id, Shapes.imageRequested(id, "img_" + id, [3141592653589793, 2718281828459045, 1414213562373095, 1732050807568877]))
    }

    function states(group) {
        const jobIs = (status, over) => (core, panel) => {
            send(core, panel, "job_1")
            core.emit("job:job_1", "event", Shapes.jobStatusEvent(Shapes.imageJob("job_1", status, over)))
        }
        const ends = job => (core, panel) => {
            send(core, panel, "job_1")
            core.emit("job:job_1", "event", Shapes.jobStatusEvent(job))
        }
        const drawing = (core, panel) => {
            jobIs("running", {phase: "sampling"})(core, panel)
            for (const node of ["101", "201"])
                core.emit("job:job_1", "event", Shapes.jobProgressAt(node, 3, 10))
        }
        const fileMissing = Shapes.filesMissing([Shapes.missingFile("example_finish_v3.safetensors", 4182230672, "diffusion_models")])
        const pressFinish = (core, panel) => {
            panel.status.finishButton.button.click()
            return core.calls.filter(c => c.name === "image.finish" && c.id in core._open)[0]
        }
        const finishing = (core, panel, job) => {
            ends(Shapes.imageJobDone("job_1", ref, 1, 1))(core, panel)
            core.respond(pressFinish(core, panel).id, Shapes.imageFinishing("job_2", "img_job_1"))
            core.emit("job:job_2", "event", Shapes.jobStatusEvent(Shapes.finishJob(job)))
        }
        const other = Shapes.imageProfile({id: "other", name: "Other", is_default: false, uses_negative: true,
                                           best_for: ["places", "objects"],
                                           add_ons: [Shapes.imageAddOn()]})
        const broken = Shapes.refusedProfile("anima", "My Anima")
        // The second model that comes with LILITH, with its larger sizes and no finish.
        const second = over => Shapes.imageProfile(Object.assign({
            id: "qwen_image_2_1_turbo", name: "Qwen-Image 2.1 Turbo", is_default: false, best_for: ["objects"], multiple: 32,
            presets: [[1536, 1536], [1248, 1824], [1824, 1248], [2016, 1152]], finish: null}, over))
        const chooseSecond = (core, panel) => panel.modelField.box.activated(1)
        return {
            model: [
                {},
                {profile: {state: "unchecked"}},
                {profile: Shapes.filesMissing([Shapes.missingFile("example_model_v1_fp16.safetensors", 4182218328, "diffusion_models"),
                                               Shapes.missingFile("example_text_encoder.safetensors", 1192135096, "text_encoders")])},
                {profile: {state: "unknown", why: Shapes.elsewhere}},
                {profile: {state: "unknown", why: "ComfyUI is not configured."},
                 engines: [ShellScene.comfy({class: "none", state: "stopped", launch_profile: null})]}],
            // Two models: the default one, the other, and the other without its files.
            models: [
                {profile: [Shapes.imageProfile(), second()]},
                {profile: [Shapes.imageProfile(), second()], act: chooseSecond},
                {profile: [Shapes.imageProfile(), second(Shapes.filesMissing([
                    Shapes.missingFile("qwen_image_2.1_turbo_int8_convrot.safetensors", 7256787829, "diffusion_models"),
                    Shapes.missingFile("qwen3vl_8b_int8_convrot.safetensors", 9350798360, "text_encoders")]))],
                 act: chooseSecond}],
            // The chosen one refused, the only one refused, several, a run that couldn't be recorded, and
            // files that are missing beside some that can't be used.
            refused: [
                {refused: [Shapes.refusedProfile("other", "Other")]},
                {profile: [], refused: [broken]},
                {profile: [], refused: [broken, Shapes.refusedProfile("other", "Other",
                    "`size.presets[2]` is 1000 x 700, and each side has to be a multiple of 16 from 512 to 2048.")]},
                {act: ends(Shapes.imageJobFailed("job_1", "manifest.needs_repair",
                    "The manifest of `img_job_1` can't be read, so nothing was changed in it. Open the asset to repair it.\n"
                    + "The pictures were made, and are kept in this folder: `.lilith/staging/st_0123456789abcdef`"))},
                {profile: Shapes.filesMissing([Shapes.missingFile("example_model_v1_fp16.safetensors", 4182218328, "diffusion_models"),
                                               Shapes.missingFile("example_text_encoder.safetensors", 1192135096, "text_encoders", Shapes.anotherFile),
                                               Shapes.missingFile("example_vae.safetensors", 253806246, "vae", Shapes.onlyInTheCloud)])}],
            waiting: [
                {act: (core, panel) => { panel.generateButton.click(); panel.status.answerIsSlow() }},
                {act: jobIs("queued", {substatus: "waiting"})},
                {act: jobIs("queued", {substatus: "submitting"})},
                {profile: {state: "unchecked"}, act: jobIs("queued", {substatus: "submitting"})},
                {act: jobIs("queued", {substatus: "queue_paused", pause_reasons: ["manual"]})}],
            drawing: [
                {act: (core, panel) => { drawing(core, panel); core.emitFromCore("preview:job_1", "event", {format: "png", data_b64: frame}) },
                 ready: panel => panel.status.preview.visible},
                {act: jobIs("running", {phase: "sampling"})},
                {act: (core, panel) => { drawing(core, panel); core.emit("job:job_1", "event", {kind: "unresponsive", on: true}) }},
                {act: jobIs("running", {substatus: "cancelling"})},
                {act: (core, panel) => {
                    drawing(core, panel)
                    send(core, panel, "job_2")
                    core.emit("job:job_2", "event", Shapes.jobStatusEvent(Shapes.imageJob("job_2", "queued")))
                }}],
            ended: [
                {act: ends(Shapes.imageJobDone("job_1", ref, 4, 4))},
                {act: ends(Shapes.imageJobDone("job_1", ref, 2, 4, {stopped: {why: "cancelled"}}))},
                {act: ends(Shapes.imageJobDone("job_1", ref, 2, 4, {
                    stopped: {why: "failed", error: Shapes.errorBody("comfyui.execution_failed", "ComfyUI reported a fault while it drew.")}}))},
                {act: ends(Shapes.imageJob("job_1", "cancelled"))},
                {act: ends(Shapes.imageJobFailed("job_1", "comfyui.unreachable", "ComfyUI stopped answering.", {substatus: "interrupted"}))}],
            // One picture that can be finished, one that can't yet (its tip shows), a refusal, a finish
            // under way and one that is done.
            finish: [
                {act: ends(Shapes.imageJobDone("job_1", ref, 1, 1))},
                {profile: {finish: fileMissing}, act: ends(Shapes.imageJobDone("job_1", ref, 1, 1)),
                 last: panel => panel.status.finishButton.forceActiveFocus(Qt.TabFocusReason)},
                {act: (core, panel) => {
                    ends(Shapes.imageJobDone("job_1", ref, 1, 1))(core, panel)
                    core.respond(pressFinish(core, panel).id, Shapes.refusal("model.missing", fileMissing.why))
                }},
                {act: (core, panel) => finishing(core, panel, Shapes.imageJob("job_2", "running", {phase: "sampling"}))},
                {act: (core, panel) => finishing(core, panel, Shapes.imageJobDone("job_2", ref, 1, 1))}],
            other: [
                {act: ends(Shapes.imageJobFailed("job_1", "comfyui.execution_failed", "ComfyUI reported a fault."))},
                {act: (core, panel) => { send(core, panel, "job_1"); core.emit("job:job_1", "snapshot", Shapes.jobGone("job_1")) }},
                {act: (core, panel) => { drawing(core, panel); core.applyState({connection: "connecting"}) }},
                {act: (core, panel) => {
                    panel.generateButton.click()
                    const c = core.calls.filter(c => c.name === "image.generate")[0]
                    core.respond(c.id, {status: "error", error: Shapes.unreachable("closed")})
                }},
                {profile: [Shapes.imageProfile({is_default: false}), Object.assign({}, other, {is_default: true})],
                 act: (core, panel) => {
                     panel.negativeField.text = "a ball"
                     panel.sizeField.widthField.text = "900"
                     panel.sizeField.commit()
                     panel.seedField.box.activated(1)
                 }}]
        }[group]
    }

    // About a third more letters in every word, still readable.
    function lengthen(text) {
        return text.replace(/([A-Za-z])([A-Za-z])([A-Za-z])/g, "$1$2$2$3")
    }

    // Every text that is shown, longer; what is typed stays.
    function lengthenAll(item) {
        for (const child of item.children)
            lengthenAll(child)
        if ("text" in item && "elide" in item && "textFormat" in item && item.text !== "")
            item.text = lengthen(item.text)
    }

    function test_every_state_data() {
        const rows = []
        for (const group of ["model", "models", "refused", "waiting", "drawing", "ended", "finish", "other"]) {
            rows.push({tag: group + "-usual", group: group, panelWidth: 380, longer: false, height: 860})
            rows.push({tag: group + "-longer", group: group, panelWidth: 380, longer: true, height: 960})
            rows.push({tag: group + "-narrow", group: group, panelWidth: 220, longer: true, height: 1300})
        }
        return rows
    }

    function test_every_state(row) { // spec: IMG-142, APP-156
        const list = states(row.group)
        const sheet = createTemporaryObject(sheetComponent, tc, {width: list.length * (row.panelWidth + 8) - 8, height: row.height})
        for (const s of list) {
            const core = createTemporaryObject(fakeComponent, tc)
            const panel = createTemporaryObject(panelComponent, sheet.row, {core: core, width: row.panelWidth, height: row.height})
            verify(panel, "the panel")
            tryVerify(() => {
                answer(core, s.profile, s.engines, s.refused)
                return panel.profilesRead.loaded && panel.enginesRead.loaded
            }, 3000)
            panel.promptField.text = "a red cube on a wooden table, soft light from the left, a plain grey wall behind it"
            if (s.act)
                s.act(core, panel)
            if (s.ready)
                tryVerify(() => s.ready(panel), 3000)
            wait(50)
            if (row.longer)
                lengthenAll(panel)
        }
        const shows = list.findIndex(s => s.last)
        if (shows >= 0) {
            sheet.requestActivate()
            tryVerify(() => sheet.active, 3000)
            list[shows].last(sheet.row.children[shows])
            wait(600)
        }
        save(sheet, row.tag)
    }

    function test_in_the_shell() { // spec: APP-156
        const core = createTemporaryObject(fakeComponent, tc)
        const shell = createTemporaryObject(shellComponent, tc, {core: core, width: 1280, height: 800})
        verify(shell, "the shell")
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        shell.docks.generate.setAsCurrentTab()
        const answered = {}
        tryVerify(() => {
            ShellScene.answerOpen(core, answered, ShellScene.scene())
            const panel = shell.docks.generate.content
            return panel && panel.width > 0 && panel.profile !== null && panel.enginesRead.loaded
        }, 5000, "the panel has its reads")
        save(shell, "shell")
    }

    function save(window, tag) {
        wait(200)
        const img = grabImage(window.contentItem)
        verify(img.width >= window.width && img.height >= window.height, "the whole window")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "" && TestFiles.mkpath(dir), "a grab folder")
        img.save(dir + "/generate-" + tag + ".png")
        verify(TestFiles.list(dir).indexOf("generate-" + tag + ".png") >= 0)
    }
}
