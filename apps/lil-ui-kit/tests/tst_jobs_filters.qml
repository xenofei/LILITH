// The Jobs panel's filters, "Clear inactive", batches and energy (APP-114, APP-131; JB-04, HW-03c,
// P4c-R22): what each filter sends to `jobs.list`, the Finished list as `status: "finished"` and its
// line when there are older finished jobs, an event that doesn't match the filters kept out, the
// cleared time kept in `jobs.json` across a reload, a batch under one header as a job comes late
// and its cancel, "Reused from cache", and each finished row's energy asked once, for the rows in
// view. Every test runs on FakeCore, whose `jobsListAnswer` answers as the core does.
import QtQuick
import QtTest
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "JobsFilters"
    when: windowShown
    width: 200
    height: 100

    A11yWalk { id: walk }

    Component {
        id: fakeComponent
        FakeCore {
            workspace: ({id: "ws1", path: "D:/art/harbor"})
        }
    }

    // The panel in a window of its own, as wide as the Default layout's right column, with the
    // state folder the shell would hand it.
    Component {
        id: panelWindow
        Window {
            id: win
            required property var core
            property string stateDir
            property alias panel: jobs
            width: 420
            height: 780
            visible: true
            JobsPanel {
                id: jobs
                anchors.fill: parent
                core: win.core
                title: "Jobs"
                stateDir: win.stateDir
            }
        }
    }

    function init() {
        answered = {}
        failOnWarning(/Binding loop/)
        wait(50)
    }

    property var windows: []
    function cleanup() {
        for (const w of windows)
            w.destroy()
        windows = []
        wait(0)
    }

    function iso(msAgo) {
        return new Date(Date.now() - (msAgo || 0)).toISOString().replace(/\.\d+Z$/, "Z")
    }

    function job(id, over) {
        return Object.assign({job_id: id, kind: "comfy.prompt", lane: "gpu-heavy", priority: "user",
                              status: "running", substatus: "executing", created: iso(600000),
                              updated: iso(), started: iso(5000), attempt: 1, trace_id: "t_" + id,
                              batch_id: "b_" + id, index: 0, origin: {surface: "panel", id: "image"},
                              status_seq: [{status: "running", substatus: "executing", at: iso(5000)}]},
                             over || {})
    }

    function queued(id, position, over) {
        return job(id, Object.assign({status: "queued", substatus: "waiting", started: undefined,
                                      queue_position: position,
                                      status_seq: [{status: "queued", substatus: "waiting", at: iso(1000)}]},
                                     over || {}))
    }

    // A finished job, `n` minutes old (newer first by `created`).
    function done(id, n, over) {
        return job(id, Object.assign({status: "succeeded", substatus: null, created: iso(n * 60000 + 30000),
                                      started: iso(n * 60000 + 20000), finished: iso(n * 60000),
                                      updated: iso(n * 60000)}, over || {}))
    }

    function lane() {
        return {lane: "gpu-heavy", paused: false, reasons: [], held: 0, restart_held: 0, withdrawn: 0}
    }

    function ok(structured) {
        return {status: "ok", structured: structured, artifacts: [], summary_text: ""}
    }

    // telemetry::JobEnergy.
    function energyRow(id, systemMj) {
        return {job_id: id, workspace: "ws1", from: iso(60000), to: iso(30000), gpu_mj_gross: systemMj,
                gpu_mj_above_idle: systemMj / 2, cpu_mj_gross: 0, cpu_mj_above_idle: 0, system_mj: systemMj,
                gpu_seconds_milli: 1000, measured: {gpu: true, cpu: false}, fit: null}
    }

    property var answered: ({})

    function openCalls(core, pred) {
        return core.calls.filter(c => !answered[c.id] && core.cancelled.indexOf(c.id) < 0 && pred(c))
    }

    function answer(core, pred, outcome, what) {
        tryVerify(() => openCalls(core, pred).length > 0, 3000, "a call: " + (what || ""))
        const call = openCalls(core, pred)[0]
        answered[call.id] = true
        verify(core.respond(call.id, outcome), "answered " + (what || call.name))
        return call
    }

    function isPage(c) { return c.name === "jobs.list" && c.args.order === undefined && c.args.status !== undefined
                                && c.args.status !== "running" && c.args.status !== "queued" }
    // The read of every status that each load makes for the jobs of a status this build doesn't know.
    function isUnfiltered(c) { return c.name === "jobs.list" && c.args.order === undefined && c.args.status === undefined }
    function isEnergy(c) { return c.name === "telemetry.jobs" }

    // The panel, loaded over `jobs`: the core's answers to the Finished page and every read.
    function load(setup) {
        const s = setup || {}
        const core = s.core || createTemporaryObject(fakeComponent, tc)
        const w = createTemporaryObject(panelWindow, tc, {core: core, stateDir: s.stateDir || ""})
        windows.push(w)
        if (s.before)
            s.before(w.panel)
        const jobs = s.jobs || []
        tryVerify(() => openCalls(core, isPage).length > 0, 3000, "the Finished page")
        const page = openCalls(core, isPage)[0]
        answered[page.id] = true
        core.respond(page.id, core.jobsListAnswer(page.args, jobs, [lane()]))
        for (const c of openCalls(core, isUnfiltered)) {
            answered[c.id] = true
            core.respond(c.id, core.jobsListAnswer(c.args, jobs, [lane()]))
        }
        live(core, jobs)
        answer(core, c => c.name === "engines.status", ok({engines: []}), "engines")
        answer(core, c => c.name === "caps.get", ok({display_currency: "USD", period: "2026-12", caps: []}), "caps")
        tryVerify(() => w.panel.model.loaded && w.panel.live.loaded)
        return {window: w, panel: w.panel, core: core}
    }

    // Answers the oldest open Finished page `pred` also matches over the store's `jobs`, as the core.
    function answerPage(core, pred, jobs) {
        tryVerify(() => openCalls(core, c => isPage(c) && pred(c)).length > 0, 3000, "a Finished page")
        const call = openCalls(core, c => isPage(c) && pred(c))[0]
        answered[call.id] = true
        verify(core.respond(call.id, core.jobsListAnswer(call.args, jobs, [lane()])))
        return call
    }

    // One live read over `jobs`, each listing's every page.
    function live(core, jobs) {
        for (const pred of [c => c.name === "jobs.list" && c.args.status === "running",
                            c => c.name === "jobs.list" && c.args.order === "queue",
                            c => c.name === "jobs.list" && c.args.status === "queued"]) {
            for (;;) {
                tryVerify(() => openCalls(core, pred).length > 0, 3000, "a live listing")
                const call = openCalls(core, pred)[0]
                const outcome = core.jobsListAnswer(call.args, jobs, [lane()])
                answered[call.id] = true
                core.respond(call.id, outcome)
                if (!outcome.structured.next_cursor)
                    break
            }
        }
    }

    function findItem(root, test) {
        if (!root)
            return null
        if (test(root))
            return root
        const kids = root.children || []
        for (let i = 0; i < kids.length; ++i) {
            const found = findItem(kids[i], test)
            if (found)
                return found
        }
        return null
    }

    function button(root, text) {
        return findItem(root, i => i.visible && typeof i.click === "function" && i.text === text)
    }

    function row(panel, id) {
        let r = null
        tryVerify(() => (r = panel.rowFor(id)) !== null && r.controlsReady, 3000, "the row of " + id)
        return r
    }

    // The batch headers a list shows (a batch of one has none: the list keeps its section item).
    function headers(view) {
        const out = []
        const kids = view.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].section !== undefined && kids[i].shown === true)
                out.push(kids[i])
        }
        return out
    }

    // The Finished list's rows made so far (a short list makes them all), by job id.
    function historyIds(panel) {
        const out = []
        const view = panel.historyView
        for (let i = 0; i < view.count; ++i) {
            const item = view.itemAtIndex(i)
            if (item)
                out.push(item.jobId)
        }
        return out.sort()
    }

    // Chooses the next entry of a filter's box from the keyboard, as a person would.
    function next(box) {
        box.forceActiveFocus()
        keyClick(Qt.Key_Down)
    }

    function test_finished_uses_status_finished() { // spec: APP-114
        const all = [job("r1"), queued("q1", 0), done("d1", 1), done("f1", 2, {status: "failed"}),
                     done("c1", 3, {status: "cancelled"}),
                     done("i1", 4, {status: "failed", substatus: "interrupted"})]
        const t = load({jobs: all})
        const pages = t.core.calls.filter(isPage)
        compare(pages.length, 1)
        compare(pages[0].args, {status: "finished", limit: 100})
        // The read of every status is one page of the newest 100, for the live list only.
        compare(t.core.calls.filter(isUnfiltered).map(c => c.args), [{limit: 100}], "one read of every status")
        tryCompare(t.panel.historyView, "count", 4)
        compare(historyIds(t.panel), ["c1", "d1", "f1", "i1"])
        compare(t.panel.liveView.count, 2)
    }

    function test_filter_arguments() { // spec: APP-114
        const kinds = [done("d1", 1), done("d2", 2, {kind: "comfy.inventory", origin: {surface: "mcp"}}),
                       done("d3", 3, {status: "failed"})]
        const t = load({jobs: kinds})
        const f = t.panel.filters
        // Status: Done, then Failed.
        next(f.statusBox)
        compare(t.panel.statusFilter, "succeeded")
        let page = answer(t.core, c => isPage(c) && c.args.status === "succeeded",
                          t.core.jobsListAnswer({status: "succeeded"}, kinds, [lane()]), "done")
        compare(page.args, {status: "succeeded", limit: 100})
        next(f.statusBox)
        page = answer(t.core, c => isPage(c) && c.args.status === "failed",
                      t.core.jobsListAnswer({status: "failed"}, kinds, [lane()]), "failed")
        compare(page.args, {status: "failed", limit: 100})
        tryCompare(t.panel.historyView, "count", 1)
        // Kind: the first this build names.
        next(f.kindBox)
        compare(t.panel.kindFilter, "comfy.prompt")
        page = answer(t.core, c => isPage(c) && c.args.kind === "comfy.prompt",
                      t.core.jobsListAnswer({status: "failed", kind: "comfy.prompt"}, kinds, [lane()]), "kind")
        compare(page.args, {status: "failed", kind: "comfy.prompt", limit: 100})
        // Who started it: the apps' panels.
        next(f.originBox)
        compare(t.panel.originFilter, "panel")
        page = answer(t.core, c => isPage(c) && c.args.origin === "panel",
                      t.core.jobsListAnswer({status: "failed", kind: "comfy.prompt", origin: "panel"}, kinds, [lane()]),
                      "origin")
        compare(page.args, {status: "failed", kind: "comfy.prompt", origin: "panel", limit: 100})
        tryCompare(t.panel.historyView, "count", 1)
        compare(historyIds(t.panel), ["d3"])
        // Back to any status: `finished` again, the others kept.
        f.statusBox.forceActiveFocus()
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Up)
        page = answer(t.core, c => isPage(c) && c.args.status === "finished",
                      t.core.jobsListAnswer({status: "finished", kind: "comfy.prompt", origin: "panel"}, kinds, [lane()]),
                      "any status")
        compare(page.args, {status: "finished", kind: "comfy.prompt", origin: "panel", limit: 100})
        tryCompare(t.panel.historyView, "count", 2)
        // The live reads aren't filtered: their places are the whole queue's.
        verify(t.core.calls.filter(c => c.name === "jobs.list" && (c.args.status === "running" || c.args.order === "queue"
                                                                    || c.args.status === "queued"))
                     .every(c => c.args.kind === undefined && c.args.origin === undefined))
    }

    function test_finished_says_when_more_exist() { // spec: APP-114
        const many = []
        for (let i = 0; i < 130; ++i)
            many.push(done("d" + (1000 + i), i))
        const t = load({jobs: many})
        // The first page holds 100: a screenful, so the panel stops, and says there are more.
        tryCompare(t.panel.historyView, "count", 100)
        tryVerify(() => t.panel.moreFinished, 2000)
        const footer = t.panel.historyView.footerItem
        tryVerify(() => footer.visible, 2000, "the line shows")
        verify(findItem(footer, i => i.text === "There are older finished jobs than the list has loaded.") !== null)
        const before = t.core.calls.filter(isPage).length
        button(footer, "Load more").click()
        const more = answer(t.core, c => isPage(c) && c.args.cursor === "c100",
                            t.core.jobsListAnswer({status: "finished", limit: 100, cursor: "c100"}, many, [lane()]),
                            "the next page")
        compare(more.args, {status: "finished", limit: 100, cursor: "c100"})
        compare(t.core.calls.filter(isPage).length, before + 1, "one page")
        tryCompare(t.panel.historyView, "count", 130)
        tryVerify(() => !t.panel.moreFinished && !footer.visible, 2000, "nothing more: the line goes")
    }

    function test_unmatched_event_not_shown() { // spec: APP-114
        const t = load({jobs: [done("d1", 1)]})
        // An event of a job that doesn't match each filter, then one that does.
        t.panel.kindFilter = "comfy.prompt"
        t.panel.originFilter = "panel"
        t.panel.statusFilter = "failed"
        answer(t.core, c => isPage(c) && c.args.status === "failed",
               t.core.jobsListAnswer({status: "failed", kind: "comfy.prompt", origin: "panel"}, [], [lane()]), "the reload")
        tryCompare(t.panel.historyView, "count", 0)
        const now = new Date(Date.now()).toISOString()
        const emit = j => t.core.emit("jobs", "event", {kind: "job", job: j})
        emit(done("k1", 0, {status: "failed", kind: "comfy.inventory", updated: now}))
        emit(done("o1", 0, {status: "failed", origin: {surface: "mcp"}, updated: now}))
        emit(done("o2", 0, {status: "failed", origin: null, updated: now}))
        emit(done("s1", 0, {updated: now}))
        emit(job("r1", {updated: now}))
        wait(200)
        compare(t.panel.historyView.count, 0, "none of them shows: " + historyIds(t.panel))
        emit(done("m1", 0, {status: "failed", updated: now}))
        tryVerify(() => historyIds(t.panel).join() === "m1", 2000, "m1 shows: " + historyIds(t.panel).join())
        compare(t.panel.historyView.count, 1)
        // Taking the kind filter off shows the held one of another kind at once, before the reload.
        t.panel.kindFilter = ""
        tryVerify(() => historyIds(t.panel).join() === "k1,m1", 2000, "k1 shows: " + historyIds(t.panel).join())
    }

    function test_clear_inactive_and_show_cleared_survive_reload() { // spec: APP-114
        const dir = TestFiles.newDir("jobs")
        const old = [done("d1", 1), done("d2", 2), done("d3", 3, {status: "failed"})]
        const t = load({jobs: old, stateDir: dir})
        tryCompare(t.panel.historyView, "count", 3)
        const f = t.panel.filters
        verify(!f.showCleared.visible, "nothing cleared yet")
        const calls = t.core.calls.length
        f.clearButton.click()
        compare(t.core.calls.length, calls, "no core call")
        tryCompare(t.panel.historyView, "count", 0)
        tryCompare(t.panel.historyView.headerItem, "text", "No finished jobs since you cleared the list.")
        const kept = JSON.parse(TestFiles.read(dir + "/jobs.json"))
        compare(kept.version, 1)
        compare(kept.cleared_before.ws1, t.panel.clearedBefore)
        verify(!isNaN(Date.parse(kept.cleared_before.ws1)))
        // A job that ends after it shows.
        const later = new Date(Date.now() + 1000).toISOString()
        t.core.emit("jobs", "event", {kind: "job", job: done("d4", 0, {finished: later, updated: later})})
        tryCompare(t.panel.historyView, "count", 1)
        // Show cleared brings them back; nothing was deleted.
        verify(f.showCleared.visible)
        f.showCleared.forceActiveFocus()
        keyClick(Qt.Key_Space)
        verify(t.panel.showCleared)
        tryCompare(t.panel.historyView, "count", 4)
        // The list reloads (a snapshot): both hold.
        t.core.emit("jobs", "snapshot", {})
        answer(t.core, isPage, t.core.jobsListAnswer({status: "finished"}, old.concat([done("d4", 0, {finished: later})]),
                                                     [lane()]), "the reload")
        live(t.core, [])
        tryVerify(() => t.panel.model.loaded)
        tryCompare(t.panel.historyView, "count", 4)
        verify(t.panel.showCleared && f.showCleared.checked, "Show cleared stays on")
        // Off: the list reads from the cleared time on (`since`).
        f.showCleared.forceActiveFocus()
        keyClick(Qt.Key_Space)
        answerPage(t.core, c => c.args.since !== undefined, old.concat([done("d4", 0, {finished: later, updated: later})]))
        tryCompare(t.panel.historyView, "count", 1)
        // A new panel, as at the next start: the time is read back from jobs.json.
        windows.pop().destroy()
        wait(50)
        const again = load({core: t.core, stateDir: dir,
                            jobs: old.concat([done("d4", 0, {finished: later})])})
        compare(again.panel.clearedBefore, kept.cleared_before.ws1)
        tryCompare(again.panel.historyView, "count", 1)
        tryVerify(() => historyIds(again.panel).join() === "d4", 2000, "d4 alone: " + historyIds(again.panel).join())
        verify(again.panel.filters.showCleared.visible && !again.panel.showCleared)
        again.panel.filters.showCleared.forceActiveFocus()
        keyClick(Qt.Key_Space)
        answerPage(t.core, c => c.args.since === undefined, old.concat([done("d4", 0, {finished: later, updated: later})]))
        tryCompare(again.panel.historyView, "count", 4)
        // Another workspace has a time of its own: none.
        t.core.workspace = {id: "ws2", path: "D:/art/other"}
        tryCompare(again.panel, "clearedBefore", "")
        verify(!again.panel.filters.showCleared.visible)
    }

    function test_batch_grouping_with_a_late_job() { // spec: APP-114
        const batch = {batch_id: "b_7"}
        const first = [job("j1", batch), queued("j2", 0, Object.assign({index: 1}, batch)), queued("j9", 1)]
        const t = load({jobs: first})
        tryCompare(t.panel.liveView, "count", 3)
        let shown = []
        tryVerify(() => (shown = headers(t.panel.liveView)).length === 1, 2000, "one header")
        compare(shown[0].section, "b_7")
        compare(shown[0].text, "Batch of 2 jobs")
        // A third job of the batch comes late, then the read that follows it.
        const late = queued("j3", 1, Object.assign({index: 2, created: iso(1000), updated: iso()}, batch))
        t.core.emit("jobs", "event", {kind: "job", job: late})
        live(t.core, [job("j1", batch), queued("j2", 0, Object.assign({index: 1}, batch)), late, queued("j9", 2)])
        tryCompare(t.panel.liveView, "count", 4)
        tryVerify(() => (shown = headers(t.panel.liveView)).length === 1 && shown[0].text === "Batch of 3 jobs", 2000,
                  shown.map(h => h.section + ": " + h.text).join("; "))
        // The Finished list's batches too: two, and a third that ends late.
        const ended = {batch_id: "b_8"}
        t.core.emit("jobs", "event", {kind: "job", job: done("e1", 2, Object.assign({updated: iso()}, ended))})
        t.core.emit("jobs", "event", {kind: "job", job: done("e2", 1, Object.assign({updated: iso(), index: 1}, ended))})
        tryVerify(() => (shown = headers(t.panel.historyView)).length === 1 && shown[0].text === "Batch of 2 jobs", 2000)
        t.core.emit("jobs", "event", {kind: "job", job: done("e3", 0, Object.assign({updated: iso(), index: 2}, ended))})
        tryVerify(() => (shown = headers(t.panel.historyView)).length === 1 && shown[0].text === "Batch of 3 jobs", 2000)
        verify(!button(shown[0], "Cancel batch"), "nothing of a finished batch to cancel")
    }

    function test_batch_cancel() { // spec: APP-114, CORE-160
        const batch = {batch_id: "b_7"}
        const t = load({jobs: [job("j1", batch), queued("j2", 0, Object.assign({index: 1}, batch))]})
        let shown = []
        tryVerify(() => (shown = headers(t.panel.liveView)).length === 1, 2000)
        const cancel = button(shown[0], "Cancel batch")
        verify(cancel && cancel.requiresCore, "the header's cancel, marked `requiresCore`")
        cancel.click()
        const call = answer(t.core, c => c.name === "job.cancel", ok({jobs: []}), "the cancel")
        compare(call.args, {batch_id: "b_7"})
        wait(100)
        compare(t.core.calls.filter(c => c.name === "job.cancel").length, 1, "one cancel for one click")
        // Not while the core isn't ready.
        t.core.connection = "reconnecting"
        verify(!cancel.enabled)
        t.core.connection = "ready"
    }

    function test_reused_from_cache() { // spec: APP-114
        const t = load({jobs: [done("d1", 1, {all_cached: true}), done("d2", 2)]})
        verify(row(t.panel, "d1").statusText.indexOf("Done · Reused from cache") === 0, row(t.panel, "d1").statusText)
        verify(row(t.panel, "d2").statusText.indexOf("Reused from cache") < 0, row(t.panel, "d2").statusText)
        verify(LilShim.accessibleOf(row(t.panel, "d1")).name.indexOf("Reused from cache") >= 0)
    }

    // The ids each `telemetry.jobs` call asked for, in order.
    function energyAsks(core) {
        return core.calls.filter(isEnergy).map(c => c.args.job_ids)
    }

    // The ended rows a list shows inside its view.
    function inView(view) {
        const out = []
        const kids = view.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            const k = kids[i]
            if (k.jobId && k.ended && k.visible && k.y + k.height > view.contentY && k.y < view.contentY + view.height)
                out.push(k.jobId)
        }
        return out.sort()
    }

    function test_energy_asked_once_per_visible_row() { // spec: APP-131, APP-114
        const many = []
        for (let i = 0; i < 60; ++i)
            many.push(done("d" + (1000 + i), i))
        const t = load({jobs: many})
        const view = t.panel.historyView
        tryCompare(view, "count", 60)
        const first = answer(t.core, isEnergy, ok({jobs: [energyRow("d1000", 7200000)]}), "the energy")
        compare(Object.keys(first.args), ["job_ids"])
        compare(first.args.job_ids.slice().sort(), inView(view), "the rows in view")
        verify(first.args.job_ids.length >= 5, "more than the newest five: " + first.args.job_ids.length)
        tryVerify(() => row(t.panel, "d1000").statusText.indexOf("2.0 Wh (estimated)") >= 0, 2000,
                  row(t.panel, "d1000").statusText)
        verify(row(t.panel, "d1001").statusText.indexOf("Wh") < 0, "a job with none kept shows none")
        verify(LilShim.accessibleOf(row(t.panel, "d1000")).name.indexOf("Wh") < 0, "the energy isn't in the name")
        // Scrolling back and forth asks only for rows not asked for yet, once each.
        const asked = {}
        for (const id of first.args.job_ids)
            asked[id] = true
        for (const y of [view.height / 2, view.height, 0, view.height, view.height * 1.5, 0, view.height / 2]) {
            view.contentY = view.originY + Math.min(y, view.contentHeight - view.height)
            wait(250)
            for (const c of openCalls(t.core, isEnergy)) {
                for (const id of c.args.job_ids) {
                    verify(!asked[id], id + " asked twice")
                    asked[id] = true
                }
                answered[c.id] = true
                t.core.respond(c.id, ok({jobs: c.args.job_ids.map(id => energyRow(id, 3600000))}))
            }
            for (const id of inView(view))
                verify(asked[id], id + " is in view and was asked for")
        }
        const asks = energyAsks(t.core)
        compare(t.panel.energyCalls, asks.length)
        verify(asks.length <= 5, "one call per change of what is in view: " + asks.length)
        verify(asks.every(ids => ids.length > 0))
        // A row asked for while scrolling shows what came for it.
        const late = asks[asks.length - 1][0]
        verify(first.args.job_ids.indexOf(late) < 0)
        view.positionViewAtIndex(Number(late.slice(1)) - 1000, ListView.Contain)
        tryVerify(() => row(t.panel, late).statusText.indexOf("1.0 Wh (estimated)") >= 0, 2000,
                  late + ": " + row(t.panel, late).statusText)
    }

    // Scrolling in small steps, as a wheel or a drag does: the energy is asked for once the view
    // settles, not for each row as it comes into view.
    function test_energy_waits_for_the_view_to_settle() { // spec: APP-131, APP-114
        const many = []
        for (let i = 0; i < 60; ++i)
            many.push(done("d" + (1000 + i), i))
        const t = load({jobs: many})
        const view = t.panel.historyView
        tryCompare(view, "count", 60)
        const first = answer(t.core, isEnergy, ok({jobs: []}), "the energy")
        const asked = {}
        for (const id of first.args.job_ids)
            asked[id] = true
        const before = energyAsks(t.core).length
        const top = view.contentY
        for (let dy = 8; dy <= 1192; dy += 8) {
            view.contentY = top + Math.min(dy, view.contentHeight - view.height)
            wait(16)
        }
        wait(300)
        const calls = t.core.calls.filter(isEnergy).slice(before)
        verify(calls.length >= 1 && calls.length <= 2, "one or two calls for the scroll: " + calls.length)
        for (const c of calls) {
            for (const id of c.args.job_ids) {
                verify(!asked[id], id + " asked twice")
                asked[id] = true
            }
            answered[c.id] = true
            t.core.respond(c.id, ok({jobs: []}))
        }
        for (const id of inView(view))
            verify(asked[id], id + " is in view and was asked for")
    }

    // A row the filter hasn't recorded yet (its origin and finish time) waits out of the list while an
    // origin filter or a cleared time needs them: one that doesn't match is never in it, not even for
    // a frame; one that does comes in after the frame. An event's row is recorded as it comes; a
    // reload's rows reach the list before they are recorded, so a reload is where one waits.
    function test_a_row_not_recorded_yet_waits_out_of_the_list() { // spec: APP-114
        const dir = TestFiles.newDir("waits")
        const clearedMs = Math.floor((Date.now() - 600000) / 1000) * 1000
        const at = ms => new Date(ms).toISOString().replace(/\.\d+Z$/, "Z")
        verify(TestFiles.write(dir + "/jobs.json", JSON.stringify({version: 1, cleared_before: {ws1: at(clearedMs)}})))
        // Ended the second before the clear, updated in its second: on a `since` page, and cleared.
        const edge = id => done(id, 0, {finished: at(clearedMs - 1000), updated: at(clearedMs)})
        const kept = done("k1", 0, {finished: at(clearedMs + 60000), updated: at(clearedMs + 60000)})
        // Whatever the list holds at each change, in the frame of the change, from before the first
        // page lands.
        const seen = {}
        let proxy = null
        let idRole = 0
        const look = () => {
            for (let i = 0; i < proxy.rowCount(); ++i)
                seen[String(proxy.data(proxy.index(i, 0), idRole))] = true
        }
        const watch = panel => {
            proxy = panel.historyView.model
            idRole = 0x0100 + panel.model.roleNames.indexOf("job_id")
            proxy.rowsInserted.connect(look)
            proxy.modelReset.connect(look)
            proxy.layoutChanged.connect(look)
        }
        const t = load({jobs: [edge("x1"), kept], stateDir: dir, before: watch})
        tryVerify(() => historyIds(t.panel).join() === "k1", 2000, "k1 alone: " + historyIds(t.panel).join())
        // A reload (a snapshot) with the origin filter on, bringing a row it hasn't seen.
        t.panel.originFilter = "panel"
        answerPage(t.core, c => c.args.origin === "panel", [edge("x1"), kept])
        tryVerify(() => historyIds(t.panel).join() === "k1", 2000, "k1 alone: " + historyIds(t.panel).join())
        t.core.emit("jobs", "snapshot", {})
        answerPage(t.core, c => c.args.origin === "panel", [edge("x1"), edge("x2"), kept])
        tryVerify(() => t.panel.model.loaded)
        wait(100)
        compare(historyIds(t.panel), ["k1"])
        // Events: one of another origin is never in it; one that matches comes in.
        const now = new Date(Date.now()).toISOString()
        t.core.emit("jobs", "event", {kind: "job", job: done("n1", 0, {origin: {surface: "mcp"}, updated: now})})
        compare(t.panel.historyView.count, 1, "not in the list in the frame it came")
        wait(100)
        compare(t.panel.historyView.count, 1, "nor after it")
        t.core.emit("jobs", "event", {kind: "job", job: done("m1", 0, {updated: now})})
        tryVerify(() => historyIds(t.panel).join() === "k1,m1", 2000, "m1 comes in: " + historyIds(t.panel).join())
        proxy.rowsInserted.disconnect(look)
        proxy.modelReset.disconnect(look)
        proxy.layoutChanged.disconnect(look)
        verify(!seen.x1 && !seen.x2 && !seen.n1, "none of them was ever in the list: " + Object.keys(seen).join())
    }

    // After "Clear inactive", a load reads the Finished list from the cleared time on (`since`, one
    // second before it: the core's is strict), so the jobs cleared before aren't walked through.
    function test_a_load_after_a_clear_reads_since_the_clear() { // spec: APP-114
        const dir = TestFiles.newDir("since")
        const clearedMs = Math.floor((Date.now() - 3600000) / 1000) * 1000
        const cleared = new Date(clearedMs).toISOString().replace(/\.\d+Z$/, "Z")
        verify(TestFiles.write(dir + "/jobs.json", JSON.stringify({version: 1, cleared_before: {ws1: cleared}})))
        const old = []
        for (let i = 0; i < 2500; ++i)
            old.push(done("o" + (10000 + i), 61 + i))
        const t = load({jobs: old, stateDir: dir})
        const since = new Date(clearedMs - 1000).toISOString().replace(/\.\d+Z$/, "Z")
        compare(t.panel.clearedBefore, cleared)
        wait(300)
        const pages = t.core.calls.filter(isPage)
        compare(pages.length, 1, "one Finished read")
        compare(pages[0].args, {status: "finished", since: since, limit: 100})
        compare(t.panel.historyView.count, 0)
        tryCompare(t.panel.historyView.headerItem, "text", "No finished jobs since you cleared the list.")
        verify(!t.panel.moreFinished, "nothing older to load")
        // "Show cleared" reads them all; off again, from the cleared time.
        const f = t.panel.filters
        f.showCleared.forceActiveFocus()
        keyClick(Qt.Key_Space)
        tryVerify(() => openCalls(t.core, isPage).length > 0, 3000, "the reload")
        let page = openCalls(t.core, isPage)[0]
        compare(page.args, {status: "finished", limit: 100})
        answered[page.id] = true
        t.core.respond(page.id, t.core.jobsListAnswer(page.args, old, [lane()]))
        tryCompare(t.panel.historyView, "count", 100)
        keyClick(Qt.Key_Space)
        verify(!t.panel.showCleared)
        tryVerify(() => openCalls(t.core, isPage).length > 0, 3000, "the reload")
        page = openCalls(t.core, isPage)[0]
        compare(page.args, {status: "finished", since: since, limit: 100})
        answered[page.id] = true
        t.core.respond(page.id, t.core.jobsListAnswer(page.args, old, [lane()]))
        tryCompare(t.panel.historyView, "count", 0)
        tryCompare(t.panel.historyView.headerItem, "text", "No finished jobs since you cleared the list.")
    }

    // "Clear inactive" keeps the time to the whole second, rounded down: the core's `finished` is in
    // whole seconds, so a job that ends in the second of the click still shows.
    function test_the_cleared_time_is_a_whole_second() { // spec: APP-114
        const dir = TestFiles.newDir("second")
        const t = load({jobs: [done("d1", 5)], stateDir: dir})
        tryCompare(t.panel.historyView, "count", 1)
        const before = Date.now()
        t.panel.filters.clearButton.click()
        verify(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test(t.panel.clearedBefore), t.panel.clearedBefore)
        verify(Date.parse(t.panel.clearedBefore) <= before && Date.parse(t.panel.clearedBefore) > before - 1000,
               t.panel.clearedBefore)
        compare(JSON.parse(TestFiles.read(dir + "/jobs.json")).cleared_before.ws1, t.panel.clearedBefore)
        // A job that ended in that second shows.
        const sameSecond = t.panel.clearedBefore
        t.core.emit("jobs", "event", {kind: "job", job: done("s1", 0, {finished: sameSecond, updated: sameSecond})})
        tryVerify(() => historyIds(t.panel).join() === "s1", 2000, "s1 shows: " + historyIds(t.panel).join())
    }

    function test_a11y() { // spec: APP-156
        const batch = {batch_id: "b_7"}
        const t = load({jobs: [job("j1", batch), queued("j2", 0, Object.assign({index: 1}, batch)),
                               done("d1", 1, {all_cached: true}), done("d2", 2)]})
        row(t.panel, "j2")
        row(t.panel, "d1")
        t.panel.filters.clearButton.click()
        t.panel.showCleared = true
        tryCompare(t.panel.historyView, "count", 2)
        const f = t.panel.filters
        for (const [box, name] of [[f.statusBox, "Status of finished jobs"], [f.kindBox, "Kind of job"],
                                   [f.originBox, "Who started it"]]) {
            const a = LilShim.accessibleOf(box)
            compare(a.role, Accessible.ComboBox)
            compare(a.name, name)
        }
        for (const [item, name] of [[f.clearButton, "Clear inactive"], [f.showCleared, "Show cleared"]])
            compare(LilShim.accessibleOf(item).name, name)
        const header = headers(t.panel.liveView)[0]
        compare(LilShim.accessibleOf(header).role, Accessible.Heading)
        compare(LilShim.accessibleOf(header).name, "Batch of 2 jobs")
        compare(walk.report(t.panel), [])
    }
}
