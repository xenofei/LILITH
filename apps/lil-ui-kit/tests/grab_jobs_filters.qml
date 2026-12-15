// grab_jobs_filters: the shell's Default layout with the Jobs panel's bar ("Finished", "Filter",
// "Clear inactive"), a live batch under its header, finished jobs with their energy (one reused
// from cache), the list after "Clear inactive" with the filter area open for "Show cleared", and
// two filters on with the area open and closed (its summary line), offscreen, saved as
// <grab dir>/jobs-filters-<state>.png
// (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the reviewer, on FakeCore's scripted
// answers. Each grab must have the window's size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabJobsFilters"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            workspace: ({id: "ws1", path: "D:/art/harbor"})
        }
    }

    Component {
        id: shellComponent
        ShellWindow {}
    }

    function iso(msAgo) {
        return new Date(Date.now() - (msAgo || 0)).toISOString().replace(/\.\d+Z$/, "Z")
    }

    function estimate(wall) {
        return {local: {source: "measured_history", samples: 6, gpu_s_p50: (wall * 0.8).toFixed(1),
                        gpu_s_p90: wall.toFixed(1), wh_p50: (wall / 20).toFixed(3), wh_p90: (wall / 15).toFixed(3)},
                wall_s: {source: "measured_history", samples: 6, p50: wall.toFixed(1), p90: (wall * 1.4).toFixed(1)},
                unknown: []}
    }

    function job(id, over) {
        return Object.assign({job_id: id, kind: "comfy.prompt", lane: "gpu-heavy", priority: "user",
                              status: "queued", substatus: "waiting", created: iso(600000), updated: iso(),
                              attempt: 1, trace_id: "t_" + id, batch_id: "b_" + id, index: 0,
                              origin: {surface: "panel", id: "image"}, status_seq: []}, over || {})
    }

    function done(id, minutes, over) {
        return job(id, Object.assign({status: "succeeded", substatus: null, created: iso(minutes * 60000 + 30000),
                                      started: iso(minutes * 60000 + 20000),
                                      finished: iso(minutes * 60000), updated: iso(minutes * 60000)}, over || {}))
    }

    function lane() {
        return {lane: "gpu-heavy", paused: false, reasons: [], held: 0, restart_held: 0, withdrawn: 0}
    }

    function ok(structured) {
        return {status: "ok", structured: structured, artifacts: [], summary_text: ""}
    }

    // telemetry::JobEnergy: `wh` of the whole system, measured.
    function energyRow(id, wh) {
        const mj = Math.round(wh * 3600000)
        return {job_id: id, workspace: "ws1", from: iso(120000), to: iso(60000), gpu_mj_gross: mj,
                gpu_mj_above_idle: Math.round(mj * 0.6), cpu_mj_gross: 0, cpu_mj_above_idle: 0, system_mj: mj,
                gpu_seconds_milli: 18000, measured: {gpu: true, cpu: false}, fit: null}
    }

    property var answered: ({})

    // Every call still open that the panel and the top bar make, answered as the core does.
    function answerAll(core, jobs) {
        for (const c of core.calls.filter(c => !answered[c.id])) {
            let outcome = null
            if (c.name === "jobs.list")
                outcome = core.jobsListAnswer(c.args, jobs, [lane()])
            else if (c.name === "engines.status")
                outcome = ok({engines: [{engine: "comfyui", state: "ready", outside_jobs: {running: 0, queued: 0}}]})
            else if (c.name === "caps.get")
                outcome = Shapes.tool(Shapes.capsView([]))
            else if (c.name === "app/set_context")
                outcome = Shapes.context(core.workspace, null, "sketchbook")
            else if (c.name === "telemetry.jobs")   // the panel's asks by id; others' get none
                outcome = ok({jobs: (c.args.job_ids || []).map((id, i) => energyRow(id, 0.4 + 0.3 * i))})
            if (outcome) {
                answered[c.id] = true
                core.respond(c.id, outcome)
            }
        }
    }

    function distinctColours(img) {
        const seen = {}
        let n = 0
        for (let gy = 0; gy < 32; ++gy) {
            for (let gx = 0; gx < 32; ++gx) {
                const key = String(img.pixel(Math.floor((gx + 0.5) * img.width / 32),
                                             Math.floor((gy + 0.5) * img.height / 32)))
                if (!seen[key]) {
                    seen[key] = true
                    ++n
                }
            }
        }
        return n
    }

    // The jobs: a batch of three (one running), a job of its own, and finished ones.
    function scene() {
        const batch = {batch_id: "b_a", estimate: estimate(28)}
        return [
            job("j_1", Object.assign({status: "running", substatus: "executing", phase: "sampling",
                                      started: iso(12000), progress: {value: 14, max: 30},
                                      status_seq: [{status: "running", substatus: "executing", at: iso(12000)}]}, batch)),
            job("j_2", Object.assign({queue_position: 0, index: 1}, batch)),
            job("j_3", Object.assign({queue_position: 1, index: 2}, batch)),
            job("j_4", {queue_position: 2, priority: "agent", origin: {surface: "mcp"}}),
            done("d_1", 2, {all_cached: true}),
            done("d_2", 5, {kind: "comfy.inventory", origin: {surface: "core"}}),
            done("d_3", 9, {status: "failed",
                            error: {code: "comfyui.out_of_memory", category: "resource",
                                    message: "ComfyUI ran out of GPU memory, also on 2 retries.",
                                    trace_id: "t", retry: "after_resolve"}}),
            done("d_4", 14, {status: "cancelled", origin: {surface: "cli"}})
        ]
    }

    // The shell with the Jobs panel in front, every read answered and the finished rows' energy in.
    function open(jobs) {
        answered = {}
        const core = createTemporaryObject(fakeComponent, tc)
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        // The Inspector is the right area's front tab (P4c-R30): Jobs is brought in front of it.
        shell.docks.jobs.setAsCurrentTab()
        tryVerify(() => shell.docks.jobs.content && shell.docks.jobs.content.visible
                        && shell.docks.jobs.content.width > 0, 5000)
        const panel = shell.docks.jobs.content
        tryVerify(() => {
            answerAll(core, jobs)
            return panel.model.loaded && panel.live.loaded && shell.topBar.jobs.current
                   && panel.liveView.count + panel.historyView.count === jobs.length
                   && panel.energyCalls > 0 && core.calls.filter(c => !answered[c.id]
                                                                 && c.name === "telemetry.jobs").length === 0
        }, 5000, "every read answered, the energy too")
        return {core: core, shell: shell, panel: panel}
    }

    function grab(t, state, jobs) {
        t.core.emit("telemetry", "event", Shapes.sample(Shapes.gpu()))
        wait(500)
        answerAll(t.core, jobs)
        wait(200)
        compare(t.shell.width, 1280)
        const img = grabImage(t.shell.contentItem)
        const dpr = t.shell.devicePixelRatio
        compare(img.width, Math.round(t.shell.width * dpr))
        compare(img.height, Math.round(t.shell.height * dpr))
        verify(distinctColours(img) >= 4, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/jobs-filters-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("jobs-filters-" + state + ".png") >= 0)
        t.shell.destroy()
        wait(100)
    }

    function test_grab_jobs_filters_batches_and_energy() { // spec: APP-114, APP-131
        const jobs = scene()
        const t = open(jobs)
        tryVerify(() => t.panel.rowFor("d_1") && t.panel.rowFor("d_1").statusText.indexOf("Wh") >= 0, 3000,
                  "the energy shows")
        grab(t, "batches", jobs)
    }

    function test_grab_jobs_filters_cleared() { // spec: APP-114
        const jobs = scene()
        const t = open(jobs)
        t.panel.filters.clearButton.click()
        tryCompare(t.panel.historyView, "count", 0)
        // A job of the batch ends after the list was cleared: it shows; "Show cleared" is there.
        const later = new Date(Date.now() + 1000).toISOString()
        const ended = done("j_1", 0, {batch_id: "b_a", finished: later, updated: later})
        jobs[0] = ended
        t.core.emit("jobs", "event", {kind: "job", job: ended})
        tryVerify(() => {
            answerAll(t.core, jobs)
            return t.panel.historyView.count === 1 && t.panel.liveView.count === 3
        }, 3000, "the ended job moves to the Finished list")
        // The filter area open, for "Show cleared".
        mouseClick(t.panel.filters.filterButton)
        tryVerify(() => t.panel.filters.showCleared.visible)
        grab(t, "cleared", jobs)
    }

    // Two filters on: the kind and who started it.
    function filtered(t, jobs) {
        t.panel.kindFilter = "comfy.prompt"
        t.panel.originFilter = "panel"
        tryVerify(() => {
            answerAll(t.core, jobs)
            return t.panel.model.loaded && t.panel.historyView.count === 2
        }, 3000, "the filtered list")
        compare(t.panel.filters.filterButton.text, "Filter (2)")
    }

    function test_grab_jobs_filters_open() { // spec: APP-114
        const jobs = scene()
        const t = open(jobs)
        filtered(t, jobs)
        mouseClick(t.panel.filters.filterButton)
        verify(t.panel.filters.area.visible)
        grab(t, "open", jobs)
    }

    function test_grab_jobs_filters_summary() { // spec: APP-114
        const jobs = scene()
        const t = open(jobs)
        filtered(t, jobs)
        verify(t.panel.filters.summary.visible)
        grab(t, "summary", jobs)
    }
}
