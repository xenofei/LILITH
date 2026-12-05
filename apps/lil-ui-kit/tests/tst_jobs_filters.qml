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

    // tryVerify with its message worked out when it fails, not before the wait.
    function tryVerifyLazy(test, timeout, message) {
        const end = Date.now() + timeout
        while (!test() && Date.now() < end)
            wait(10)
        verify(test(), message())
    }

    function row(panel, id) {
        let r = null
        tryVerify(() => (r = panel.rowFor(id)) !== null && r.controlsReady, 3000, "the row of " + id)
        return r
    }

    // The batch headers a list shows (a batch of one has none: the list keeps its section item; a
    // section item the view keeps aside is hidden).
    function headers(view) {
        const out = []
        const kids = view.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].section !== undefined && kids[i].visible && kids[i].shown === true)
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

    // Opens the filter area with its button, as a person would.
    function openFilters(panel) {
        const f = panel.filters
        if (!f.open)
            mouseClick(f.filterButton)
        verify(f.open && f.area.visible, "the filter area is open")
        return f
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
        const f = openFilters(t.panel)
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
        tryVerifyLazy(() => historyIds(t.panel).join() === "m1", 2000, () => "m1 shows: " + historyIds(t.panel).join())
        compare(t.panel.historyView.count, 1)
        // Taking the kind filter off shows the held one of another kind at once, before the reload.
        t.panel.kindFilter = ""
        tryVerifyLazy(() => historyIds(t.panel).join() === "k1,m1", 2000, () => "k1 shows: " + historyIds(t.panel).join())
    }

    // The reload it means is a reload of the panel's data (a snapshot); a new panel starts with "Show
    // cleared" off, because the filter choices aren't saved.
    function test_clear_inactive_and_show_cleared_survive_reload() { // spec: APP-114
        const dir = TestFiles.newDir("jobs")
        const old = [done("d1", 1), done("d2", 2), done("d3", 3, {status: "failed"})]
        const t = load({jobs: old, stateDir: dir})
        tryCompare(t.panel.historyView, "count", 3)
        const f = openFilters(t.panel)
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
        tryVerifyLazy(() => historyIds(again.panel).join() === "d4", 2000, () => "d4 alone: " + historyIds(again.panel).join())
        verify(!again.panel.filters.open, "a new panel's filter area is closed")
        openFilters(again.panel)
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
        // Its place in the event is past j9's, so no two jobs share one.
        const late = queued("j3", 2, Object.assign({index: 2, created: iso(1000), updated: iso()}, batch))
        t.core.emit("jobs", "event", {kind: "job", job: late})
        live(t.core, [job("j1", batch), queued("j2", 0, Object.assign({index: 1}, batch)),
                      Object.assign({}, late, {queue_position: 1}), queued("j9", 2)])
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
        for (const id of ["j1", "j2"])
            verify(!findItem(row(t.panel, id), i => i.visible && typeof i.click === "function"
                                                && String(i.text).indexOf("Cancel batch") === 0),
                   id + " under the header has no batch cancel of its own")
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

    // Answers the energy calls as they come until every row in view has been asked for (the
    // timer's call comes when it comes), and checks none was asked twice.
    function catchUpEnergy(core, view, asked) {
        const twice = []
        tryVerify(() => {
            for (const c of openCalls(core, isEnergy)) {
                for (const id of c.args.job_ids) {
                    if (asked[id])
                        twice.push(id)
                    asked[id] = true
                }
                answered[c.id] = true
                core.respond(c.id, ok({jobs: c.args.job_ids.map(id => energyRow(id, 3600000))}))
            }
            return inView(view).every(id => asked[id])
        }, 3000, "every row in view asked for: " + inView(view).filter(id => !asked[id]).join())
        compare(twice, [], "asked twice")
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
            catchUpEnergy(t.core, view, asked)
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
    // settles, or once a second while it keeps moving, not for each row as it comes into view.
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
        const started = Date.now()
        for (let dy = 8; dy <= 1192; dy += 8) {
            view.contentY = top + Math.min(dy, view.contentHeight - view.height)
            wait(16)
        }
        const took = Date.now() - started
        // Once every row in view has been asked for, nothing new is in view: no call can follow.
        catchUpEnergy(t.core, view, asked)
        const calls = energyAsks(t.core).length - before
        // At most one call per started second of the scroll, plus the one after it: 4 for a
        // scroll of about 2.4 s.
        const most = Math.ceil(took / 1000) + 1
        verify(calls >= 1 && calls <= most, calls + " calls for a scroll of " + took + " ms (at most " + most + ")")
    }

    // A slow, continuous scroll: the energy doesn't wait for it to stop.
    function test_energy_comes_during_a_slow_scroll() { // spec: APP-131, APP-114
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
        // Far enough to bring three new rows into view, 4 px every 50 ms: about 2.6 s or more.
        const distance = 3 * view.contentHeight / view.count + 4
        const started = Date.now()
        for (let dy = 4; dy <= distance; dy += 4) {
            view.contentY = top + Math.min(dy, view.contentHeight - view.height)
            wait(50)
        }
        const during = energyAsks(t.core).length - before
        verify(during >= 2, during + " calls during a scroll of " + Math.round(distance) + " px in "
               + (Date.now() - started) + " ms")
        catchUpEnergy(t.core, view, asked)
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
        tryVerifyLazy(() => historyIds(t.panel).join() === "k1", 2000, () => "k1 alone: " + historyIds(t.panel).join())
        // A reload (a snapshot) with the origin filter on, bringing a row it hasn't seen.
        t.panel.originFilter = "panel"
        answerPage(t.core, c => c.args.origin === "panel", [edge("x1"), kept])
        tryVerifyLazy(() => historyIds(t.panel).join() === "k1", 2000, () => "k1 alone: " + historyIds(t.panel).join())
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
        tryVerifyLazy(() => historyIds(t.panel).join() === "k1,m1", 2000, () => "m1 comes in: " + historyIds(t.panel).join())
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
        const f = openFilters(t.panel)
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

    // "Clear inactive" calls nothing; the filter change after it reads the Finished list once, from
    // the cleared time on, so the jobs it hid aren't walked through.
    function test_a_filter_change_after_a_clear_reads_since_the_clear() { // spec: APP-114
        const old = []
        for (let i = 0; i < 2500; ++i)
            old.push(done("o" + (10000 + i), 1 + i))
        const t = load({jobs: old})
        tryCompare(t.panel.historyView, "count", 100)
        compare(t.panel.clearedBefore, "")
        const before = t.core.calls.length
        mouseClick(t.panel.filters.clearButton)
        verify(t.panel.clearedBefore !== "", "cleared")
        tryCompare(t.panel.historyView, "count", 0)
        wait(300)
        compare(t.core.calls.slice(before).filter(c => c.name === "jobs.list").length, 0,
                "Clear inactive calls nothing")
        const clearedMs = Date.parse(t.panel.clearedBefore)
        const since = new Date(clearedMs - 1000).toISOString().replace(/\.\d+Z$/, "Z")
        t.panel.kindFilter = "comfy.prompt"
        const page = answerPage(t.core, () => true, old)
        compare(JSON.stringify(page.args), JSON.stringify({status: "finished", since: since, kind: "comfy.prompt",
                                                           limit: 100}))
        tryVerify(() => t.panel.model.loaded)
        wait(300)
        compare(t.core.calls.slice(before).filter(isPage).length, 1, "one Finished read, no further page")
        compare(t.panel.historyView.count, 0)
        // A filter is on: it is named before the clear.
        tryCompare(t.panel.historyView.headerItem, "text", "No finished jobs match the filters.")
    }

    // After a clear made in this session, the Finished list was read without `since`: a reload (a
    // snapshot, a resync) reads its first page as before, then once more from the cleared time,
    // instead of walking the cleared pages; "Load more" isn't offered, and asked for anyway it reads
    // from the cleared time too. Two reads after a reload, one after "Load more", whatever the
    // number of cleared jobs.
    function test_a_reload_after_a_clear_in_the_session_reads_since_the_clear() { // spec: APP-114
        const old = []
        for (let i = 0; i < 2500; ++i)
            old.push(done("o" + (10000 + i), 1 + i))
        for (const [how, reads] of [["snapshot", 2], ["resync_required", 2], ["load more", 1]]) {
            answered = {}  // a new core numbers its calls from the start
            const t = load({jobs: old})
            tryCompare(t.panel.historyView, "count", 100)
            verify(t.panel.moreFinished, how + ": older ones to load before the clear")
            mouseClick(t.panel.filters.clearButton)
            tryCompare(t.panel.historyView, "count", 0)
            // Right after the clear: every older job is cleared, so nothing more to load.
            verify(!t.panel.moreFinished, how + ": no Load more right after the clear")
            tryCompare(t.panel.historyView.footerItem, "height", 0)
            verify(!button(t.panel.historyView.footerItem, "Load more"))
            const before = t.core.calls.length
            if (how === "load more")
                t.panel.loadMoreFinished()
            else
                t.core.emit("jobs", how, how === "snapshot" ? {} : null)
            const settled = () => t.panel.model.loaded && !t.panel._historySearching
                                  && openCalls(t.core, isPage).length === 0
            const pages = []
            for (let n = 0; n < 25; ++n) {
                tryVerify(() => openCalls(t.core, isPage).length > 0 || (pages.length > 0 && settled()), 3000,
                          how + ": a page or the end")
                if (openCalls(t.core, isPage).length === 0)
                    break
                pages.push(answerPage(t.core, () => true, old).args)
                for (const c of openCalls(t.core, isUnfiltered)) {
                    answered[c.id] = true
                    t.core.respond(c.id, t.core.jobsListAnswer(c.args, old, [lane()]))
                }
            }
            wait(200)
            compare(openCalls(t.core, isPage).length, 0, how + ": no page after")
            const since = new Date(Date.parse(t.panel.clearedBefore) - 1000).toISOString().replace(/\.\d+Z$/, "Z")
            compare(pages.length, reads, how + ": " + JSON.stringify(pages))
            compare(pages[pages.length - 1].since, since, how + ": the last read is from the cleared time")
            verify(pages.every(p => p.cursor === undefined), how + ": no page past the first")
            compare(t.panel.historyView.count, 0)
            tryCompare(t.panel.historyView.headerItem, "text", "No finished jobs since you cleared the list.")
            verify(!t.panel.moreFinished, how + ": nothing more to load after it")
            compare(t.panel.historyView.footerItem.height, 0)
            windows.pop().destroy()
            wait(50)
        }
    }

    // "Clear inactive" stays enabled with nothing shown: from the keyboard the focus stays on it, and
    // it is the way out of a cleared time that lies in the future. It turns "Show cleared" off.
    function test_clear_inactive_keeps_the_focus_and_replaces_a_later_time() { // spec: APP-114, APP-156
        const t = load({jobs: [done("d1", 1), done("d2", 2)]})
        tryCompare(t.panel.historyView, "count", 2)
        const f = t.panel.filters
        f.clearButton.forceActiveFocus()
        verify(f.clearButton.activeFocus)
        keyClick(Qt.Key_Space)
        tryCompare(t.panel.historyView, "count", 0)
        wait(50)
        verify(f.clearButton.enabled, "still enabled")
        verify(f.clearButton.activeFocus, "the focus stays: " + t.window.activeFocusItem)
        // "Show cleared" on, then "Clear inactive": the list empties and the switch reads off.
        openFilters(t.panel)
        f.showCleared.forceActiveFocus()
        keyClick(Qt.Key_Space)
        verify(t.panel.showCleared)
        tryCompare(t.panel.historyView, "count", 2)
        wait(1000)  // the next second, so the new clear hides both again
        mouseClick(f.clearButton)
        verify(!t.panel.showCleared && !f.showCleared.checked, "Show cleared is off")
        tryCompare(t.panel.historyView, "count", 0)

        // A cleared time later than now (a clock set back, a file edited by hand) is replaced.
        const dir = TestFiles.newDir("later")
        const later = new Date(Math.floor(Date.now() / 1000) * 1000 + 3600000).toISOString().replace(/\.\d+Z$/, "Z")
        verify(TestFiles.write(dir + "/jobs.json", JSON.stringify({version: 1, cleared_before: {ws1: later}})))
        answered = {}
        const u = load({jobs: [done("d1", 1)], stateDir: dir})
        compare(u.panel.clearedBefore, later)
        compare(u.panel.historyView.count, 0)
        mouseClick(u.panel.filters.clearButton)
        verify(Date.parse(u.panel.clearedBefore) <= Date.now(), u.panel.clearedBefore)
        compare(JSON.parse(TestFiles.read(dir + "/jobs.json")).cleared_before.ws1, u.panel.clearedBefore)
        // A job that ends now shows again.
        const now = u.panel.clearedBefore
        u.core.emit("jobs", "event", {kind: "job", job: done("n1", 0, {finished: now, updated: now})})
        tryVerifyLazy(() => historyIds(u.panel).join() === "n1", 2000, () => "n1 shows: " + historyIds(u.panel).join())
    }

    // "Show cleared" hides while it has the focus (a workspace with nothing cleared): the focus
    // goes to "Filter".
    function test_the_focus_leaves_show_cleared_as_it_hides() { // spec: APP-156
        const dir = TestFiles.newDir("hides")
        verify(TestFiles.write(dir + "/jobs.json", JSON.stringify({version: 1,
                                                                   cleared_before: {ws1: iso(3600000)}})))
        const t = load({jobs: [done("d1", 1)], stateDir: dir})
        const f = openFilters(t.panel)
        verify(f.showCleared.visible)
        f.showCleared.forceActiveFocus()
        verify(f.showCleared.activeFocus)
        t.core.workspace = {id: "ws9", path: "D:/art/other"}
        tryCompare(t.panel, "clearedBefore", "")
        verify(!f.showCleared.visible)
        tryVerifyLazy(() => f.filterButton.activeFocus, 2000, () => "the focus is on " + t.window.activeFocusItem)
    }

    // A clear in force (shown, so the proxy holds every row) and 2,000 Finished rows held: a running
    // job's events judge no row again, so the Finished list isn't filtered or counted again.
    function test_a_running_jobs_events_dont_refilter_the_finished_list() { // spec: APP-114
        const many = []
        for (let i = 0; i < 2000; ++i)
            many.push(done("d" + (10000 + i), i + 1))
        const t = load({jobs: many})
        tryCompare(t.panel.historyView, "count", 100)
        for (let p = 1; p < 20; ++p) {
            t.panel.loadMoreFinished()
            answerPage(t.core, c => c.args.cursor === "c" + (p * 100), many)
            tryCompare(t.panel.historyView, "count", (p + 1) * 100)
        }
        compare(t.panel.model.rowCount(), 2000)
        t.panel.clearInactive()
        tryCompare(t.panel.historyView, "count", 0)
        t.panel.setShowCleared(true)
        // Nothing to reload: the rows held come back.
        tryCompare(t.panel.historyView, "count", 2000)
        wait(100)
        const proxy = t.panel.historyView.model
        let layouts = 0
        const count = () => layouts++
        proxy.layoutChanged.connect(count)
        let worst = 0
        const started = Date.now()
        for (let i = 0; i < 30; ++i) {
            const at = Date.now()
            t.core.emit("jobs", "event", {kind: "job", job: job("run1", {updated: new Date().toISOString(),
                                                                         substatus: i % 2 ? "executing" : "ingesting"})})
            wait(0)
            worst = Math.max(worst, Date.now() - at)
        }
        wait(50)
        proxy.layoutChanged.disconnect(count)
        console.log("COST 30 events of a running job, 2,000 rows, a clear in force: " + (Date.now() - started)
                    + " ms in all, worst turn " + worst + " ms")
        compare(layouts, 0, "no refilter for a running job's events")
        compare(t.panel.historyView.count, 2000)
    }

    // The empty Finished list says the filters hide the jobs when a filter is on, even with a clear in
    // force; the clear's sentence only with no filter on.
    function test_the_empty_list_names_the_filter_before_the_clear() { // spec: APP-114
        const t = load({jobs: [done("d1", 5)]})
        tryCompare(t.panel.historyView, "count", 1)
        t.panel.clearInactive()
        tryCompare(t.panel.historyView.headerItem, "text", "No finished jobs since you cleared the list.")
        // A job succeeds after the clear.
        const now = t.panel.clearedBefore
        const s1 = done("s1", 0, {finished: now, updated: now})
        t.core.emit("jobs", "event", {kind: "job", job: s1})
        tryCompare(t.panel.historyView, "count", 1)
        // Status "Failed": nothing shows, and the filter is why.
        t.panel.statusFilter = "failed"
        answerPage(t.core, c => c.args.status === "failed", [done("d1", 5), s1])
        tryVerify(() => t.panel.model.loaded)
        tryCompare(t.panel.historyView, "count", 0)
        tryCompare(t.panel.historyView.headerItem, "text", "No finished jobs match the filters.")
    }

    // A job asked for by a link that isn't found while a clear is in force (and "Show cleared" off) or
    // a filter is on: the banner says it may be cleared or filtered out. Nothing is changed.
    function test_a_link_to_a_hidden_job_says_why() { // spec: APP-114
        const dir = TestFiles.newDir("link")
        verify(TestFiles.write(dir + "/jobs.json", JSON.stringify({version: 1,
                                                                   cleared_before: {ws1: iso(600000)}})))
        const store = [done("old1", 20), done("new1", 1)]
        const t = load({jobs: store, stateDir: dir})
        tryVerifyLazy(() => historyIds(t.panel).join() === "new1", 2000, () => historyIds(t.panel).join())
        verify(!t.panel.showJob("old1", true))
        tryVerifyLazy(() => t.panel.banner.visible && t.panel.banner.text.indexOf("old1") >= 0, 3000,
                      () => "the banner: " + t.panel.banner.text)
        compare(t.panel.banner.text, "Job old1 isn't in the list. It may be cleared or hidden by a filter.")
        verify(!t.panel.showCleared, "Show cleared stays off")
        // A filter on, no clear.
        answered = {}
        const u = load({jobs: store})
        u.panel.statusFilter = "failed"
        answerPage(u.core, c => c.args.status === "failed", store)
        tryVerify(() => u.panel.model.loaded)
        verify(!u.panel.showJob("new1", true))
        tryVerifyLazy(() => u.panel.banner.visible && u.panel.banner.text.indexOf("new1") >= 0, 3000,
                      () => "the banner: " + u.panel.banner.text)
        compare(u.panel.banner.text, "Job new1 isn't in the list. It may be cleared or hidden by a filter.")
        compare(u.panel.statusFilter, "failed", "the filter stays")
    }

    // A clear with no workspace open applies, but isn't kept, and says so.
    function test_a_clear_with_no_workspace_says_it_isnt_kept() { // spec: APP-114
        const dir = TestFiles.newDir("nows")
        const core = createTemporaryObject(fakeComponent, tc, {workspace: null})
        const t = load({core: core, jobs: [done("d1", 1)], stateDir: dir})
        tryCompare(t.panel.historyView, "count", 1)
        mouseClick(t.panel.filters.clearButton)
        tryCompare(t.panel.historyView, "count", 0)
        verify(t.panel.banner.visible, "a banner says so")
        compare(t.panel.banner.text, "No workspace is open, so this clear isn't kept.")
        compare(TestFiles.read(dir + "/jobs.json"), undefined, "nothing written")
        // A workspace opens: its own time (none), and the jobs show again.
        core.workspace = {id: "ws1", path: "D:/art/harbor"}
        tryCompare(t.panel, "clearedBefore", "")
        tryCompare(t.panel.historyView, "count", 1)
    }

    // After the rows of a batch that has a header, the next section starts with a rule, whether it
    // has a header of its own or is a batch of one.
    function test_the_end_of_a_shown_batch_is_marked() { // spec: APP-114
        const batch = {batch_id: "b_7"}
        // A batch of two, then two batches of one.
        const t = load({jobs: [job("j1", batch), queued("j2", 0, Object.assign({index: 1}, batch)), queued("j9", 1),
                               queued("k5", 2)]})
        tryCompare(t.panel.liveView, "count", 4)
        const v = t.panel.liveView
        tryVerifyLazy(() => ["b_7", "b_j9", "b_k5"].every(b => sections(v)[b] !== undefined), 2000,
                      () => Object.keys(sections(v)).join())
        tryVerifyLazy(() => sections(v)["b_j9"].afterBatch === true, 2000,
                      () => "b_j9: " + sections(v)["b_j9"].afterBatch)
        let s = sections(v)
        verify(!s["b_j9"].shown, "a batch of one: no header of its own")
        verify(s["b_j9"].height >= 1, "but room for the rule")
        verify(s["b_7"].afterBatch === false, "the first section starts with none")
        verify(s["b_k5"].afterBatch === false, "none after a batch of one")
        compare(s["b_k5"].height, 0)
        // A batch of two after a batch of two: its header has the rule above it.
        answered = {}
        const u = load({jobs: [job("j1", batch), queued("j2", 0, Object.assign({index: 1}, batch)),
                               queued("k3", 1, {batch_id: "b_9"}), queued("k4", 2, {batch_id: "b_9", index: 1})]})
        tryCompare(u.panel.liveView, "count", 4)
        const w = u.panel.liveView
        tryVerifyLazy(() => sections(w)["b_9"] !== undefined && sections(w)["b_9"].afterBatch === true, 2000,
                      () => Object.keys(sections(w)).join())
        verify(sections(w)["b_9"].shown)
        // The Finished list: a batch of two, then a job of no batch, then two batches of one.
        answered = {}
        const ended = {batch_id: "b_8"}
        const f = load({jobs: [done("e1", 1, ended), done("e2", 2, Object.assign({index: 1}, ended)),
                               done("n1", 3, {batch_id: null}), done("o1", 4), done("p1", 5)]})
        const h = f.panel.historyView
        tryCompare(h, "count", 5)
        tryVerifyLazy(() => ["b_8", "", "b_o1", "b_p1"].every(b => sections(h)[b] !== undefined), 2000,
                      () => Object.keys(sections(h)).join())
        tryVerifyLazy(() => sections(h)[""].afterBatch === true, 2000,
                      () => "after the finished batch: " + sections(h)[""].afterBatch)
        verify(sections(h)["b_8"].shown)
        verify(sections(h)[""].height >= 1, "room for the rule")
        verify(sections(h)["b_o1"].afterBatch === false, "none after a job of no batch")
        verify(sections(h)["b_p1"].afterBatch === false, "none after a batch of one")
        compare(sections(h)["b_p1"].height, 0)
    }

    // The rule after a batch in the live list holds while the list scrolls: the batch's size comes
    // from the model, not from its rows the view has made. It goes when the batch really shrinks.
    function test_the_batch_rule_holds_while_scrolling() { // spec: APP-114
        const batch = {batch_id: "b_6"}
        const jobs = []
        for (let i = 0; i < 6; ++i)
            jobs.push(queued("q" + i, i, Object.assign({index: i}, batch)))
        jobs.push(queued("s1", 6))
        for (let i = 0; i < 12; ++i)
            jobs.push(queued("t" + i, 7 + i))
        const t = load({jobs: jobs})
        const v = t.panel.liveView
        tryCompare(v, "count", 19)
        tryVerifyLazy(() => v.contentHeight > v.height + 200, 2000,
                      () => "the list scrolls: " + v.contentHeight + " in " + v.height)
        // The section after the batch, while its row is in view.
        const inView = () => {
            const row = v.itemAtIndex(6)
            const s = sections(v)["b_s1"]
            return row && s && row.y + row.height > v.contentY && row.y < v.contentY + v.height ? s : null
        }
        let seen = 0, height = -1
        for (let y = v.originY; y <= v.originY + v.contentHeight - v.height; y += 10) {
            v.contentY = y
            wait(10)
            const s = inView()
            if (!s)
                continue
            ++seen
            verify(s.afterBatch, "the rule at contentY " + (y - v.originY))
            if (height < 0)
                height = s.height
            compare(s.height, height, "its height at contentY " + (y - v.originY))
        }
        verify(seen > 10, "the section was in view while scrolling: " + seen)
        // Five of the batch end: a batch of one is left, and the rule goes.
        for (let i = 1; i < 6; ++i)
            t.core.emit("jobs", "event", {kind: "job", job: done("q" + i, 0, Object.assign({index: i, updated: iso()}, batch))})
        tryCompare(v, "count", 14)
        v.contentY = v.originY
        tryVerifyLazy(() => sections(v)["b_s1"] !== undefined && sections(v)["b_s1"].afterBatch === false, 2000,
                      () => "after a batch of one: " + (sections(v)["b_s1"] && sections(v)["b_s1"].afterBatch))
    }

    // The list's section items by section, as the view has made them (a shown one before one the
    // view keeps hidden).
    function sections(view) {
        const out = {}
        const kids = view.contentItem.children
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].section !== undefined && (kids[i].visible || out[kids[i].section] === undefined))
                out[kids[i].section] = kids[i]
        }
        return out
    }

    // "Clear inactive" keeps the time to the whole second, rounded down: the core's `finished` is in
    // whole seconds, so a job that ends in the second of the click still shows.
    function test_the_cleared_time_is_a_whole_second() { // spec: APP-114
        const dir = TestFiles.newDir("second")
        const t = load({jobs: [done("d1", 5)], stateDir: dir})
        tryCompare(t.panel.historyView, "count", 1)
        const before = Math.floor(Date.now() / 1000) * 1000
        t.panel.filters.clearButton.click()
        verify(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test(t.panel.clearedBefore), t.panel.clearedBefore)
        verify(Date.parse(t.panel.clearedBefore) >= before && Date.parse(t.panel.clearedBefore) <= Date.now(),
               t.panel.clearedBefore)
        compare(JSON.parse(TestFiles.read(dir + "/jobs.json")).cleared_before.ws1, t.panel.clearedBefore)
        // A job that ended in that second shows.
        const sameSecond = t.panel.clearedBefore
        t.core.emit("jobs", "event", {kind: "job", job: done("s1", 0, {finished: sameSecond, updated: sameSecond})})
        tryVerifyLazy(() => historyIds(t.panel).join() === "s1", 2000, () => "s1 shows: " + historyIds(t.panel).join())
    }

    // The filter area starts closed: no height, not drawn, out of the Tab order and the
    // accessibility tree. Its button opens and closes it with the mouse, Space and Enter, and once
    // open, Tab goes from it to the first drop-down.
    function test_the_filter_area_opens_and_closes() { // spec: APP-114, APP-156
        const t = load({jobs: [done("d1", 1)]})
        const f = t.panel.filters
        verify(!f.open, "closed at start")
        compare(f.area.height, 0)
        verify(!f.area.visible)
        for (const box of [f.statusBox, f.kindBox, f.originBox])
            verify(!box.visible, box.label + " isn't there")
        verify(!f.summary.visible, "no filter on: no summary line")
        compare(f.filterButton.text, "Filter")
        compare(f.height, f.lineHeight, "one line")
        compare(walk.report(t.panel), [])
        // Tab skips the closed area.
        f.filterButton.forceActiveFocus()
        keyClick(Qt.Key_Tab)
        verify(f.clearButton.activeFocus, "Tab goes from Filter to Clear inactive")
        // Space opens it; Tab reaches the first drop-down next.
        f.filterButton.forceActiveFocus()
        keyClick(Qt.Key_Space)
        verify(f.open && f.area.visible && f.area.height > 0)
        verify(f.filterButton.Accessible.checked)
        keyClick(Qt.Key_Tab)
        verify(f.statusBox.activeFocus, "Tab goes to the first drop-down")
        // Enter closes it, and opens it again; the mouse too.
        f.filterButton.forceActiveFocus()
        keyClick(Qt.Key_Return)
        verify(!f.open && !f.area.visible && f.area.height === 0)
        keyClick(Qt.Key_Enter)
        verify(f.open)
        mouseClick(f.filterButton)
        verify(!f.open)
        mouseClick(f.filterButton)
        verify(f.open)
        compare(walk.report(t.panel), [])
    }

    // Filters work and keep their values while the area is closed, and the area's state holds
    // through a data reload.
    function test_filters_hold_while_closed_and_through_a_reload() { // spec: APP-114
        const store = [done("d1", 1), done("f1", 2, {status: "failed"})]
        const t = load({jobs: store})
        const f = openFilters(t.panel)
        next(f.statusBox)
        next(f.statusBox)
        compare(t.panel.statusFilter, "failed")
        answerPage(t.core, c => c.args.status === "failed", store)
        tryVerify(() => historyIds(t.panel).join() === "f1", 2000, historyIds(t.panel).join())
        mouseClick(f.filterButton)
        verify(!f.open)
        compare(f.statusBox.currentIndex, 2, "the value holds")
        compare(t.panel.statusFilter, "failed")
        // An event that doesn't match stays out while closed; a kind set while closed applies.
        t.core.emit("jobs", "event", {kind: "job", job: done("d2", 0, {updated: iso()})})
        wait(100)
        compare(historyIds(t.panel), ["f1"])
        t.panel.kindFilter = "comfy.prompt"
        answerPage(t.core, c => c.args.kind === "comfy.prompt", store)
        tryVerify(() => t.panel.model.loaded)
        // A data reload (a snapshot): closed stays closed, open stays open.
        t.core.emit("jobs", "snapshot", {})
        answerPage(t.core, () => true, store)
        tryVerify(() => t.panel.model.loaded)
        verify(!f.open)
        mouseClick(f.filterButton)
        compare(f.kindBox.currentText, "ComfyUI prompt", "set while closed, shown when open")
        t.core.emit("jobs", "snapshot", {})
        answerPage(t.core, () => true, store)
        tryVerify(() => t.panel.model.loaded)
        verify(f.open, "open stays open")
    }

    // With a filter on, the button counts them, and while the area is closed one line says which,
    // in the drop-downs' own words.
    function test_the_filter_count_and_summary() { // spec: APP-114
        const t = load({jobs: [done("d1", 1)]})
        const f = t.panel.filters
        const says = (label, line) => {
            compare(f.filterButton.text, label)
            // The button's name says how many are on, as its label does.
            const on = (/\((\d+)\)/.exec(label) || [])[1]
            compare(LilShim.accessibleOf(f.filterButton).name,
                    on ? "Filter finished jobs, " + on + " on" : "Filter finished jobs")
            if (line === "") {
                verify(!f.summary.visible, "no summary line")
                compare(f.height, f.lineHeight)
            } else {
                verify(f.summary.visible, "a summary line")
                compare(f.summary.text, line)
                compare(f.summary.textFormat, Text.PlainText)
                verify(f.height > f.lineHeight)
            }
        }
        says("Filter", "")
        t.panel.statusFilter = "failed"
        says("Filter (1)", "Failed")
        t.panel.kindFilter = "comfy.prompt"
        says("Filter (2)", "Failed · ComfyUI prompt")
        t.panel.originFilter = "mcp"
        says("Filter (3)", "Failed · ComfyUI prompt · Started by Claude Code")
        // Open, the drop-downs say it: no summary line.
        mouseClick(f.filterButton)
        verify(!f.summary.visible)
        compare(f.filterButton.text, "Filter (3)")
        mouseClick(f.filterButton)
        // "Show cleared" on counts; a cleared time alone doesn't.
        t.panel.clearInactive()
        says("Filter (3)", "Failed · ComfyUI prompt · Started by Claude Code")
        t.panel.setShowCleared(true)
        says("Filter (4)", "Failed · ComfyUI prompt · Started by Claude Code · Cleared jobs shown")
        t.panel.setShowCleared(false)
        t.panel.statusFilter = ""
        t.panel.kindFilter = ""
        t.panel.originFilter = ""
        says("Filter", "")
    }

    // In a narrow panel the heading elides first: the two buttons keep their room, side by side,
    // inside the panel, and the summary line elides too.
    function test_the_bar_fits_a_narrow_panel() { // spec: APP-114, APP-156
        const t = load({jobs: [done("d1", 1)]})
        const f = t.panel.filters
        t.panel.statusFilter = "failed"
        t.panel.kindFilter = "comfy.prompt"
        t.panel.originFilter = "mcp"
        compare(f.filterButton.text, "Filter (3)")
        verify(!f.heading.truncated, "room for the heading at the column's width")
        t.window.width = 240
        tryVerify(() => f.heading.truncated, 2000, "the heading elides")
        verify(f.heading.width > 0)
        verify(f.heading.x + f.heading.width <= f.filterButton.x, "the heading ends before Filter")
        verify(f.filterButton.x + f.filterButton.width <= f.clearButton.x, "Filter ends before Clear inactive")
        verify(f.clearButton.x + f.clearButton.width <= f.width, "Clear inactive inside the panel")
        compare(f.filterButton.text, "Filter (3)")
        verify(f.summary.visible && f.summary.truncated, "the summary line elides")
        verify(f.summary.x + f.summary.width <= f.width)
    }

    // A kind the core names that this build doesn't is shown as text in the summary line.
    function test_a_hostile_kind_in_the_summary_is_plain_text() { // spec: APP-114, APP-156
        const hostile = "<b>bold</b><img src=x>\u202Eevil"
        const t = load({jobs: [done("h1", 1, {kind: hostile})]})
        tryVerify(() => t.panel.kinds.indexOf(hostile) >= 0, 2000, "the kind joins the filter")
        t.panel.kindFilter = hostile
        const f = t.panel.filters
        verify(f.summary.visible)
        compare(f.summary.textFormat, Text.PlainText)
        compare(f.summary.text, t.panel.kindChoice(hostile))
        compare(t.panel.kindChoice(hostile), t.panel.shown(hostile), "through Core.shownText")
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
        // Closed: the bar's line only.
        compare(walk.report(t.panel), [])
        compare(LilShim.accessibleOf(f.heading).role, Accessible.Heading)
        compare(LilShim.accessibleOf(f.heading).name, "Finished")
        compare(LilShim.accessibleOf(f.filterButton).role, Accessible.Button)
        // "Show cleared" is on: one filter.
        compare(LilShim.accessibleOf(f.filterButton).name, "Filter finished jobs, 1 on")
        verify(!f.filterButton.Accessible.checked)
        openFilters(t.panel)
        verify(f.filterButton.Accessible.checkable && f.filterButton.Accessible.checked)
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
