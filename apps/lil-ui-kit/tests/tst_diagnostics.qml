// The Diagnostics and Backups panels (ARCH-121, ARCH-126, ARCH-127, APP-133, APP-134, APP-136,
// CORE-164, QA-083, ARCH-116, APP-038) on FakeCore's scripted answers: versions, engines and their
// launch profile, the queue, errors by code, the event log, the model inventory, the thumbnail
// cache's size and "Clear", the notification path, the status lines, the bundle's preview and
// export (into this process's temporary folder only, with a fake shim: no window of Explorer's
// opens), floating
// and re-docking, and the accessibility walk.
import QtQuick
import QtQuick.Dialogs
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "../qml/panels/diagnostics/NotificationText.js" as NotificationText
import "CoreShapes.js" as Shapes
import "ConfirmShapes.js" as Confirm
import "../qml/panels/diagnostics/DiagnosticsText.js" as Words

TestCase {
    id: tc
    name: "Diagnostics"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore { project: "sketchbook" }
    }

    // What the panel reaches the shell and Explorer through, recorded.
    Component {
        id: fakeShimComponent
        QtObject {
            property var shown: []
            property var versions: ({qt: "6.12.0", webEngine: "6.140.0", kddockwidgets: "2.5.0"})
            property bool accepts: true
            function showInExplorer(path) {
                shown = shown.concat([path])
                return accepts
            }
            function componentVersions() { return versions }
        }
    }

    Component {
        id: fakeShellComponent
        QtObject {
            property var opened: []
            function openPanelOn(id, method, arg, focus) {
                opened = opened.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    Component {
        id: logComponent
        EventLogModel {}
    }


    // The panel alone in a window of the shell's size (a TestCase itself isn't visible).
    Component {
        id: panelComponent
        Window {
            id: host
            required property var core
            property var shim: null
            property var shell: null
            property var eventLog: null
            readonly property alias panel: diagnostics
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            DiagnosticsPanel {
                id: diagnostics
                anchors.fill: parent
                core: host.core
                title: "Diagnostics"
                shim: host.shim
                shell: host.shell
                eventLog: host.eventLog
            }
        }
    }

    Component {
        id: backupsComponent
        Window {
            id: host
            required property var core
            readonly property alias panel: backups
            width: 800
            height: 400
            visible: true
            BackupsPanel {
                id: backups
                anchors.fill: parent
                core: host.core
                title: "Backups"
            }
        }
    }

    Component {
        id: shellComponent
        ShellWindow {}
    }

    Component {
        id: fakeSetupComponent
        QtObject {
            property bool appMissing: false
            signal finished(string reportJson)
        }
    }

    // The Confirmations panel in a window, for the confirmation a Diagnostics button asks.
    Component {
        id: confirmationsComponent
        Window {
            id: host
            required property var core
            readonly property alias panel: confirmations
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            ConfirmationsPanel {
                id: confirmations
                anchors.fill: parent
                core: host.core
                title: "Confirmations"
            }
        }
    }

    A11yWalk { id: walk }

    property var answered: ({})

    // The shell of the test before deletes its docks later (KDDockWidgets' names are
    // process-wide): let that run first.
    function init() {
        answered = {}
        wait(100)
    }

    // A FakeCore that outlives the panel made after it (never destroyed before the process ends).
    function makeCore() {
        return fakeComponent.createObject(tc)
    }

    function makeShim() {
        return fakeShimComponent.createObject(tc)
    }

    function makePanel(core, props) {
        const host = createTemporaryObject(panelComponent, tc, Object.assign({core: core, shim: makeShim()}, props || {}))
        verify(host && host.panel, "DiagnosticsPanel created")
        return host.panel
    }

    function ok(structured) {
        return {status: "ok", structured: structured, artifacts: [], summary_text: ""}
    }

    function failed(error) {
        return {status: "error", error: Object.assign({category: "user_fixable", trace_id: "t_0000000000000001", retry: "after_resolve"}, error)}
    }

    function isTool(name) {
        return c => c.name === name
    }

    // The call matching `pred` that isn't answered yet, waited for.
    function nextCall(core, pred) {
        let call = null
        tryVerify(() => (call = core.calls.find(c => pred(c) && !answered[c.id]) || null) !== null, 5000)
        return call
    }

    function answer(core, pred, outcome) {
        const call = nextCall(core, pred)
        answered[call.id] = true
        verify(core.respond(call.id, outcome), "answered " + call.name)
        return call
    }

    function comfy(over) {
        return Object.assign({
            engine: "comfyui", class: "owned", state: "ready", url: "http://127.0.0.1:8188", pid: 4242,
            version: "0.42.1", listen: "loopback", outside_jobs: {running: 0, queued: 0},
            restart_needed: false, models_root_set: true, inventory: {models: 1234, refreshed: "2026-10-30T10:00:00Z"},
            launch_profile: {reserve_vram_gb: "1.5", preview_method: "taesd", manager: false, dynamic_vram: true,
                             flags: ["--reserve-vram", "1.5", "--preview-method", "taesd"]},
            asset_catalogue: "off"
        }, over || {})
    }

    function desktop(over) {
        return Object.assign({
            notifications: {job_finished: true, job_failed: true, confirmation_waiting: true, cap_alert: true,
                            director_decision: true, agent_activity: true, diagnostics: true},
            quiet_while_fullscreen: true, fullscreen_autopause: true,
            keep_awake_gpu: true, keep_awake_available: true,
            notification_path: {toasts: "ready", shortcut: "ok", handlers: "ok"}
        }, over || {})
    }

    function snapshot(over) {
        return Object.assign({
            ts: "2026-10-30T10:00:00Z",
            gpu: {name: "Test GPU", driver: "999.1", util_pct: 40, power_mw: 120000, temp_c: 61, sm_clock_mhz: 2000,
                  mem_clock_mhz: 9000, throttle: [], vram_total_mib: 16384, vram_used_mib: 9728, measured: true},
            processes: [], cpu: {util_permille: 125, per_core_permille: [], package_power_mw: 0, measured: false},
            ram: {total_mib: 65536, used_mib: 32768}, disks: [], sizes: {}, net: [], system_power_mw: 240000,
            system_parts: [{part: "gpu", mw: 120000, measured: "measured"}, {part: "cpu", mw: 0, measured: "unknown"},
                           {part: "rest", mw: 0, measured: "unknown"}],
            alerts: [], gpu_users: []
        }, over || {})
    }

    // What `telemetry.snapshot` answers before the first sample (Snapshot::empty).
    function emptySnapshot() {
        return {ts: "2026-10-30T10:00:00Z", processes: [],
                cpu: {util_permille: 0, per_core_permille: [], package_power_mw: 0, measured: false},
                ram: {total_mib: 0, used_mib: 0}, disks: [], sizes: {}, net: [], system_power_mw: 0,
                system_parts: [{part: "gpu", mw: 0, measured: "unknown"}, {part: "cpu", mw: 0, measured: "unknown"},
                               {part: "rest", mw: 0, measured: "unknown"}],
                alerts: [], gpu_users: []}
    }

    // A capture as `engines.environment` holds it.
    function capture(at) {
        return {system_stats: {system: {comfyui_version: "0.42.1"}, devices: []}, driver: "999.1", comfyui: "abc1234",
                nodes: [], captured: at}
    }

    function report(over) {
        return Object.assign({root: "D:\\comfy", refreshed: "2026-10-30T10:00:00Z", registry: "ok", models: [], missing: []}, over || {})
    }

    // Answers the panel's first reads; `over` replaces a tool's answer by its name.
    function load(core, over) {
        const given = over || {}
        const of = (name, fallback) => name in given ? given[name] : ok(fallback)
        answer(core, isTool("engines.status"), of("engines.status", {engines: [comfy()]}))
        answer(core, isTool("engines.environment"), of("engines.environment", {captures: [], changes: []}))
        answer(core, isTool("diagnostics.recent"), of("diagnostics.recent", {errors: []}))
        answer(core, isTool("desktop.get"), of("desktop.get", desktop()))
        answer(core, isTool("models.report"), of("models.report", report()))
        answer(core, isTool("telemetry.snapshot"), of("telemetry.snapshot", snapshot()))
        answer(core, c => c.name === "jobs.list" && c.args.status === "running",
               of("jobs.running", {jobs: [], next_cursor: null, lanes: []}))
        answer(core, c => c.name === "jobs.list" && c.args.status === "queued",
               of("jobs.queued", {jobs: [], next_cursor: null, lanes: []}))
        answer(core, isTool("backup.status"), "backup.status" in given ? given["backup.status"]
               : Shapes.backupStatus("none", "No backups yet: your work exists only on this disk"))
        answer(core, isTool("integrity.status"), of("integrity.status", integrity()))
    }

    // What `integrity.status` answers; `over` replaces its fields.
    function integrity(over) {
        return Object.assign({last_full: null, cursor_percent: 0, skipped: 0, skipped_manifests: 0, findings: [],
                              findings_total: 0, databases: []}, over || {})
    }

    // The visible texts under `item`.
    function texts(item) {
        const out = []
        const walkItem = i => {
            if (!i.visible)
                return
            // A Text, or a component built on one (lineCount is Text's own).
            if (typeof i.text === "string" && typeof i.lineCount === "number")
                out.push(i.text)
            for (let n = 0; n < i.children.length; ++n)
                walkItem(i.children[n])
        }
        walkItem(item)
        return out
    }

    function shows(item, s) {
        return texts(item).some(t => t.indexOf(s) >= 0)
    }

    function find(item, pred) {
        if (pred(item))
            return item
        for (let n = 0; n < item.children.length; ++n) {
            const found = find(item.children[n], pred)
            if (found)
                return found
        }
        return null
    }

    function button(item, label) {
        return find(item, i => i.visible && typeof i.click === "function" && i.text === label)
    }

    function callsOf(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    // --- Versions and engines -------------------------------------------------------------------

    function test_versions_and_engine_health() { // spec: ARCH-121, APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        tryVerify(() => shows(panel.engines, "ComfyUI 0.42.1 · owned · ready"), 5000)
        verify(shows(panel.versions, "Core 0.0.0+fakecore"), texts(panel.versions).join(" | "))
        verify(shows(panel.versions, "This app 0.0.0+fake"))
        verify(shows(panel.versions, "Qt 6.12.0"))
        verify(shows(panel.versions, "Qt WebEngine 6.140.0"))
        verify(shows(panel.versions, "KDDockWidgets 2.5.0"))
        verify(shows(panel.versions, "ComfyUI 0.42.1"))
        verify(shows(panel.versions, "GPU driver 999.1"))
        verify(shows(panel.engines, "GPU memory 9.5 / 16 GiB"), texts(panel.engines).join(" | "))
        verify(shows(panel.engines, "1,234 model files"))

        // A full-state event replaces the engine, an attached one says so and has no profile.
        core.emit("engines", "event", {kind: "status", engine: comfy({class: "attached", launch_profile: null, version: "0.43"})})
        tryVerify(() => shows(panel.engines, "ComfyUI 0.43 · attached · ready"), 5000)
        verify(!shows(panel.engines, "owned"))
        // Applying the same state again changes nothing.
        core.emit("engines", "event", {kind: "status", engine: comfy({class: "attached", launch_profile: null, version: "0.43"})})
        compare(panel.engines.engines.length, 1)

        // No version known, and no engine running: said, never an empty line.
        core.emit("engines", "event", {kind: "status", engine: comfy({class: "none", state: "stopped", version: undefined})})
        tryVerify(() => shows(panel.engines, "ComfyUI (version not known) · stopped"), 5000)
        verify(shows(panel.versions, "ComfyUI not known"), texts(panel.versions).join(" | "))
    }

    function test_a_version_that_cant_be_read_says_not_known() { // spec: ARCH-121
        const core = makeCore()
        core.coreBuildId = ""
        const shim = makeShim()
        shim.versions = {qt: "6.12.0"}
        const panel = makePanel(core, {shim: shim})
        load(core, {"engines.status": ok({engines: []}), "telemetry.snapshot": ok(snapshot({gpu: undefined}))})
        tryVerify(() => shows(panel.versions, "ComfyUI not known"), 5000, texts(panel.versions).join(" | "))
        for (const line of ["Core not known", "Qt WebEngine not known", "KDDockWidgets not known", "GPU driver not known"])
            verify(shows(panel.versions, line), line)
        verify(!texts(panel.versions).some(t => t.trim() === ""), "no empty line")
        verify(shows(panel.engines, "No GPU reading"), texts(panel.engines).join(" | "))
    }

    function test_the_real_shim_gives_the_versions() { // spec: ARCH-121, APP-137
        const v = LilShim.componentVersions()
        verify(/^6\.12\./.test(v.qt), v.qt)
        verify(/^\d+\.\d+/.test(v.webEngine), v.webEngine)
        verify(/^\d+\.\d+/.test(v.kddockwidgets), v.kddockwidgets)
        verify(!LilShim.isModuleLoaded("Qt6WebEngineCore.dll"), "read without loading WebEngine")
    }

    function test_launch_profile_flags_and_catalogue_are_shown() { // spec: ARCH-126, ARCH-065
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        tryVerify(() => shows(panel.engines, "--reserve-vram 1.5 --preview-method taesd"), 5000)
        verify(shows(panel.engines, "keeps 1.5 GB of GPU memory free"), texts(panel.engines).join(" | "))
        verify(shows(panel.engines, "previews taesd"))
        verify(shows(panel.engines, "Manager off"))
        verify(shows(panel.engines, "dynamic VRAM allowed"))
        verify(shows(panel.engines, "ComfyUI's asset catalogue is off"))
        core.emit("engines", "event", {kind: "status", engine: comfy({asset_catalogue: "on", class: "attached", launch_profile: null})})
        tryVerify(() => shows(panel.engines, "ComfyUI's asset catalogue is on"), 5000)
        verify(!shows(panel.engines, "--reserve-vram"))
        verify(shows(panel.engines, "An attached ComfyUI keeps its own launch settings"))
        core.emit("engines", "event", {kind: "status", engine: comfy({asset_catalogue: "unknown"})})
        tryVerify(() => shows(panel.engines, "ComfyUI's asset catalogue is unknown"), 5000)
    }

    function test_the_environments_changes_are_listed() { // spec: CORE-130, CORE-166
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"engines.environment": ok({captures: [capture("2026-10-30T10:00:00Z"), capture("2026-10-29T10:00:00Z")],
            changes: [{what: "driver", from: "998", to: "999.1", change: "changed"},
                      {what: "node", name: "<b>pack</b>", to: "1.2 (abc)", change: "added"},
                      {what: "comfyui", from: "aaa", change: "removed"}]})})
        tryVerify(() => shows(panel.engines, "GPU driver: 998 → 999.1"), 5000, texts(panel.engines).join(" | "))
        verify(shows(panel.engines, "<b>pack</b>: added, 1.2 (abc)"), texts(panel.engines).join(" | "))
        verify(shows(panel.engines, "ComfyUI: removed, was aaa"))
    }

    function test_the_queue_is_shown() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        const job = n => ({job_id: "j_" + n, status: "queued"})
        load(core, {"jobs.running": ok({jobs: [job(1)], next_cursor: null,
                                        lanes: [{lane: "gpu-heavy", paused: false, reasons: [], held: 0, restart_held: 0, withdrawn: 0},
                                                {lane: "cpu", paused: false, reasons: [], held: 0, restart_held: 0, withdrawn: 0}]}),
                    "jobs.queued": ok({jobs: Array.from({length: 100}, (x, n) => job(n)), next_cursor: "more", lanes: []})})
        tryVerify(() => shows(panel.queue, "1 running, 100 or more queued"), 5000, texts(panel.queue).join(" | "))
        verify(shows(panel.queue, "GPU work: not paused"), texts(panel.queue).join(" | "))
        // A queue event is the lane's full state.
        core.emit("jobs", "event", {kind: "queue", state: {lane: "gpu-heavy", paused: true, reasons: ["manual", "x<i>y"], held: 2, restart_held: 0, withdrawn: 0}})
        tryVerify(() => shows(panel.queue, "GPU work: paused by you and by x<i>y, 2 held"), 5000, texts(panel.queue).join(" | "))
        // A job's change reads the counts again, at most once a second.
        const reads = callsOf(core, "jobs.list").length
        core.emit("jobs", "event", {kind: "job", job: job(1)})
        core.emit("jobs", "event", {kind: "job", job: job(2)})
        core.emit("jobs", "event", {kind: "job", job: job(3)})
        answer(core, c => c.name === "jobs.list" && c.args.status === "running", ok({jobs: [], next_cursor: null, lanes: []}))
        answer(core, c => c.name === "jobs.list" && c.args.status === "queued", ok({jobs: [job(1)], next_cursor: null, lanes: []}))
        tryVerify(() => shows(panel.queue, "0 running, 1 queued"), 5000, texts(panel.queue).join(" | "))
        compare(callsOf(core, "jobs.list").length, reads + 2, "one read for the burst so far")
    }

    function test_a_read_older_than_an_engine_event_doesnt_overwrite_it() { // spec: ARCH-100, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        // The read is open when the event comes; its answer is older than the event.
        const open = nextCall(core, isTool("engines.status"))
        core.emit("engines", "event", {kind: "status", engine: comfy({state: "ready"})})
        tryVerify(() => shows(panel.engines, "· owned · ready"), 5000)
        answered[open.id] = true
        core.respond(open.id, ok({engines: [comfy({state: "starting"})]}))
        verify(shows(panel.engines, "· owned · ready"), texts(panel.engines).join(" | "))
        verify(!shows(panel.engines, "starting"))
        // A fresh read follows, and its answer is the state.
        answer(core, isTool("engines.status"), ok({engines: [comfy({state: "ready", version: "0.50"})]}))
        tryVerify(() => shows(panel.engines, "ComfyUI 0.50 · owned · ready"), 5000)
    }

    function test_a_read_older_than_a_queue_event_doesnt_overwrite_it() { // spec: ARCH-100, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        const lane = paused => ({lane: "gpu-heavy", paused: paused, reasons: paused ? ["manual"] : [], held: 0, restart_held: 0, withdrawn: 0})
        const running = nextCall(core, c => c.name === "jobs.list" && c.args.status === "running")
        const queued = nextCall(core, c => c.name === "jobs.list" && c.args.status === "queued")
        core.emit("jobs", "event", {kind: "queue", state: lane(true)})
        tryVerify(() => shows(panel.queue, "GPU work: paused by you"), 5000, texts(panel.queue).join(" | "))
        for (const c of [running, queued]) {
            answered[c.id] = true
            core.respond(c.id, ok({jobs: [{job_id: "j_1", status: c.args.status}], next_cursor: null, lanes: [lane(false)]}))
        }
        verify(shows(panel.queue, "GPU work: paused by you"), texts(panel.queue).join(" | "))
        // The counts of that answer still count; a fresh read follows.
        verify(shows(panel.queue, "1 running, 1 queued"), texts(panel.queue).join(" | "))
        answer(core, c => c.name === "jobs.list" && c.args.status === "running", ok({jobs: [], next_cursor: null, lanes: [lane(true)]}))
        answer(core, c => c.name === "jobs.list" && c.args.status === "queued", ok({jobs: [], next_cursor: null, lanes: [lane(true)]}))
        tryVerify(() => shows(panel.queue, "0 running, 0 queued"), 5000, texts(panel.queue).join(" | "))
        verify(shows(panel.queue, "GPU work: paused by you"))
    }

    function test_telemetry_says_so_before_the_first_sample() { // spec: APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"telemetry.snapshot": ok(emptySnapshot())})
        tryVerify(() => shows(panel.telemetry, "No hardware reading yet"), 5000, texts(panel.telemetry).join(" | "))
        for (const zero of ["CPU 0", "RAM 0", "No hardware alerts", "No GPU reading"])
            verify(!shows(panel.telemetry, zero), zero)
        verify(shows(panel.engines, "GPU memory: not read yet"), texts(panel.engines).join(" | "))
        verify(!shows(panel.engines, "No GPU reading"))
        core.emit("telemetry", "event", {kind: "sample", snapshot: snapshot({ts: "2026-10-30T10:00:05Z"})})
        tryVerify(() => shows(panel.telemetry, "Test GPU: 40 % load"), 5000)
    }

    function test_telemetry_summary_follows_the_samples() { // spec: ARCH-121, APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        tryVerify(() => shows(panel.telemetry, "Test GPU: 40 % load, 61 °C"), 5000, texts(panel.telemetry).join(" | "))
        verify(shows(panel.telemetry, "CPU 13 % load"), texts(panel.telemetry).join(" | "))
        verify(shows(panel.telemetry, "RAM 32 / 64 GiB"))
        verify(shows(panel.telemetry, "240 W, estimated"))
        verify(shows(panel.telemetry, "No hardware alerts"))
        const later = snapshot({ts: "2026-10-30T10:00:05Z", gpu: Object.assign(snapshot().gpu, {util_pct: 90, vram_used_mib: 2048}),
                                alerts: [{id: "gpu_temperature", kind: "temperature", value: 88, since: "2026-10-30T10:00:05.000Z"}]})
        core.emit("telemetry", "event", {kind: "sample", snapshot: later})
        tryVerify(() => shows(panel.telemetry, "Test GPU: 90 % load"), 5000)
        verify(shows(panel.telemetry, "1 hardware alert"))
        verify(shows(panel.engines, "GPU memory 2 / 16 GiB"), "the engines card follows the same sample")
        // An older sample (events can overtake one another) changes nothing.
        core.emit("telemetry", "event", {kind: "sample", snapshot: snapshot()})
        verify(shows(panel.telemetry, "Test GPU: 90 % load"))
    }

    // --- Errors ---------------------------------------------------------------------------------

    function test_recent_errors_are_grouped_by_code() { // spec: ARCH-121
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core, {"diagnostics.recent": ok({errors: [
            {code: "comfyui.out_of_memory", count: 1234, first_at: "2026-10-30T09:00:00Z", last_at: "2026-10-30T10:00:00Z",
             last_message: "ComfyUI ran out of GPU memory.", last_tool: "comfy.prompt", last_job_id: "j_0123"},
            {code: "store.io", count: 1, first_at: "2026-10-30T08:00:00Z", last_at: "2026-10-30T08:00:00Z",
             last_message: "<img src=\"http://x/y\">%USERPROFILE%\\a.png", last_tool: "asset.get"}]})})
        tryVerify(() => panel.errors.rows.length === 2, 5000)
        verify(shows(panel.errors, Words.findingTitle(core, "comfyui.out_of_memory") + " · 1,234 times"), texts(panel.errors).join(" | "))
        verify(shows(panel.errors, Words.findingTitle(core, "store.io") + " · once"), texts(panel.errors).join(" | "))
        verify(!shows(panel.errors, "comfyui.out_of_memory"), "no code in a headline")
        verify(shows(panel.errors, "ComfyUI ran out of GPU memory."))
        verify(shows(panel.errors, "<img src=\"http://x/y\">"), "shown as its text")
        // No tool or job id on a row: "Show the job" reaches the job.
        verify(!shows(panel.errors, "asset.get") && !shows(panel.errors, "comfy.prompt") && !shows(panel.errors, "j_0123"),
               texts(panel.errors).join(" | "))
        // Only the row that names a job offers it, and it opens Jobs on that job through the shell.
        const show = button(panel.errors, "Show the job")
        verify(show, "the job's row has its button")
        show.click()
        compare(shell.opened.length, 1)
        compare(shell.opened[0].id, "jobs")
        compare(shell.opened[0].method, "showJob")
        compare(shell.opened[0].arg, "j_0123")
        compare(shell.opened[0].focus, true)

        // An event reads the list again, a burst once a second at most.
        const reads = callsOf(core, "diagnostics.recent").length
        core.emit("diagnostics", "event", {kind: "error", code: "x", at: "2026-10-30T10:00:00Z"})
        core.emit("diagnostics", "event", {kind: "error", code: "x", at: "2026-10-30T10:00:00Z"})
        answer(core, isTool("diagnostics.recent"), ok({errors: []}))
        tryVerify(() => shows(panel.errors, "No errors since the core started"), 5000)
        compare(callsOf(core, "diagnostics.recent").length, reads + 1)
    }

    // PROTO-1: a refused session's read is recorded as an error, which is an event, which read again.
    // After a failed read the card reads again for events only as its backoff allows (1 s, doubling to
    // a cap), requests inside the window coalesced into one read at its end, and it recovers by itself
    // once a read works. The windows are timed from each failure, which the test answers itself.
    function test_a_failing_errors_read_backs_off_up_to_a_cap_and_recovers() { // spec: ARCH-121, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        panel.errors.errorsRead.backoffMaxMs = 2000
        const refused = failed({code: "state.unavailable", message: "The workspace state can't be opened."})
        const event = () => core.emit("diagnostics", "event", {kind: "error", code: "state.unavailable", at: "2026-10-30T10:00:00Z"})
        const calls = () => callsOf(core, "diagnostics.recent").length
        const recent = isTool("diagnostics.recent")
        load(core)
        tryVerify(() => shows(panel.errors, "No errors since the core started"), 5000)
        const base = calls()

        // The first failure. A burst right after it, inside its 1 s window, reads nothing; at the
        // window's end, one read.
        event()
        answer(core, recent, refused)
        for (let n = 0; n < 3; ++n)
            event()
        wait(400)
        compare(calls(), base + 1, "no 1 Hz loop: nothing inside the window")
        tryVerify(() => calls() === base + 2, 3000)

        // An event arrives while that read is open, and the read fails: the window is 2 s now, and the
        // failed read schedules no re-read of its own.
        event()
        answer(core, recent, refused)
        wait(1300)
        compare(calls(), base + 2, "a failed read never re-reads at once; its window is longer now")
        tryVerify(() => calls() === base + 3, 3000)

        // It fails again: 4 s without a cap, 2 s with it.
        answer(core, recent, refused)
        event()
        tryVerify(() => calls() === base + 4, 2600, "the window stops growing at its cap")

        // The cause has cleared: the read works, with no reconnect or re-show.
        verify(shows(panel.errors, "The workspace state can't be opened."), "the warning was shown: " + texts(panel.errors).join(" | "))
        answer(core, recent, ok({errors: []}))
        verify(!shows(panel.errors, "The workspace state can't be opened."), texts(panel.errors).join(" | "))
    }

    // A refused read is not recorded, so no topic event follows it: the window's end reads again by
    // itself (while the panel is shown), and the card shows the answer once the cause has cleared.
    function test_a_failed_errors_read_is_retried_when_its_window_ends_with_no_event() { // spec: ARCH-121, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        const message = "This core serves only the default workspace."
        load(core, {"diagnostics.recent": failed({code: "workspace.unsupported", message: message})})
        tryVerify(() => shows(panel.errors, message), 5000, texts(panel.errors).join(" | "))
        const reads = callsOf(core, "diagnostics.recent").length
        // No event at all: the 1 s window's end is the retry.
        tryVerify(() => callsOf(core, "diagnostics.recent").length === reads + 1, 3000, "no retry")
        // The default is back: the retry works, and the card shows it.
        answer(core, isTool("diagnostics.recent"), ok({errors: []}))
        tryVerify(() => shows(panel.errors, "No errors since the core started"), 5000)
        verify(!shows(panel.errors, message))
        // A success ends the retries.
        wait(1500)
        compare(callsOf(core, "diagnostics.recent").length, reads + 1, "no retry after a success")
    }

    // Only Recent errors retries on its own: a refusal of the other cards' reads is recorded, so a retry at
    // each window's end would put one entry a minute (and more) in the ring for each of them.
    function test_a_failing_card_other_than_recent_errors_isnt_retried_with_no_event() { // spec: ARCH-121, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"telemetry.snapshot": failed({code: "workspace.unsupported", message: "This core serves only the default workspace."})})
        const reads = callsOf(core, "telemetry.snapshot").length
        wait(1800)
        compare(callsOf(core, "telemetry.snapshot").length, reads, "no read at the end of its window with no event")
    }

    // Hiding the panel forgets how long its card has been failing: after a show, the first failure's
    // window is the shortest again.
    function test_hiding_the_panel_resets_the_backoff() { // spec: ARCH-121, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        panel.errors.errorsRead.backoffMaxMs = 2000
        const refused = failed({code: "state.unavailable", message: "The workspace state can't be opened."})
        const event = () => core.emit("diagnostics", "event", {kind: "error", code: "state.unavailable", at: "2026-10-30T10:00:00Z"})
        const calls = () => callsOf(core, "diagnostics.recent").length
        const recent = isTool("diagnostics.recent")
        load(core)
        tryVerify(() => shows(panel.errors, "No errors since the core started"), 5000)
        event()
        answer(core, recent, refused)

        // Away and back: the show reads, and it fails. Reset, its window is 1 s; not reset, 2 s.
        panel.visible = false
        tryVerify(() => !panel.shown, 5000)
        panel.visible = true
        answer(core, recent, refused)
        const reads = calls()
        event()
        tryVerify(() => calls() === reads + 1, 1600, "the first window after a show is the shortest")
    }

    // --- The event log --------------------------------------------------------------------------

    function test_event_log_keeps_the_newest_1000() { // spec: ARCH-121, APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        compare(panel.log.view.count, 0)
        verify(shows(panel.log, "No events yet"))
        for (let i = 0; i < 1003; ++i)
            core.emit("things", "event", {n: i})
        // The raw rows are folded under their label until opened (they are codes and ids as sent).
        const raw = panel.log.rawEvents
        tryVerify(() => raw.visible, 5000)
        verify(!raw.expanded, "folded at first")
        compare(raw.title, "Raw events, as the suite records them (for a report)")
        verify(!shows(panel.log, "resync_required"), "no raw row shown while folded")
        raw.header.click()
        verify(raw.expanded)
        core.emit("<b>topic</b>", "resync_required", {text: "<img src=\"http://x/y\">"})
        compare(panel.log.view.count, 1000)
        tryVerify(() => shows(panel.log, "1,000 events"), 5000, texts(panel.log).join(" | "))
        verify(panel.log.model.get(0).text.indexOf('"n":4') >= 0, panel.log.model.get(0).text)
        // It follows the newest, shown as plain text.
        tryVerify(() => panel.log.view.atYEnd, 5000, "at the newest")
        tryVerify(() => shows(panel.log, "<b>topic</b> resync_required"), 5000, texts(panel.log).slice(0, 4).join(" | "))
        verify(shows(panel.log, "<img src="))
        compare(TestFiles.networkRequests(), 0, "markup in an event loads nothing")
        // A reader who scrolled back isn't moved.
        panel.log.view.positionViewAtBeginning()
        panel.log.view.movementEnded()
        verify(!panel.log.following)
        core.emit("things", "event", {n: "x"})
        wait(50)
        verify(lastRowShown(panel.log.view) < 900, "stays where you read: " + lastRowShown(panel.log.view))
    }

    // The last row on screen, read from the view rather than `atYEnd`, which goes stale at the cap.
    function lastRowShown(view) {
        return view.indexAt(20, view.contentY + view.height - 2)
    }

    function test_event_log_follows_the_newest_past_the_cap() { // spec: ARCH-121, APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        panel.log.rawEvents.expanded = true
        let n = 0
        for (let batch = 0; batch < 26; ++batch) {
            for (let i = 0; i < 100; ++i)
                core.emit("things", "event", {n: n++})
            wait(20)
            const count = panel.log.view.count
            tryVerify(() => lastRowShown(panel.log.view) >= count - 2, 2000,
                      "after " + n + " events the last row on screen is " + lastRowShown(panel.log.view))
        }
        compare(panel.log.view.count, 1000)
        verify(panel.log.following)
        const newest = panel.log.view.itemAtIndex(999)
        verify(newest, "the newest row is made")
        verify(shows(newest, '"n":' + (n - 1)), texts(newest).join(" | "))
    }

    function test_the_keyboard_moves_from_the_newest_row() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        panel.log.rawEvents.expanded = true
        for (let i = 0; i < 200; ++i)
            core.emit("things", "event", {n: i})
        const view = panel.log.view
        tryVerify(() => lastRowShown(view) >= 198, 5000)
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        view.forceActiveFocus(Qt.TabFocusReason)
        const end = view.contentY
        compare(view.currentIndex, 199, "the current row is the newest")
        keyClick(Qt.Key_Down)
        wait(50)
        verify(view.contentY >= end - 1, "stays at the end: " + view.contentY + " from " + end)
        verify(panel.log.following)
        keyClick(Qt.Key_Up)
        tryVerify(() => view.currentIndex === 198, 2000, "one row back: " + view.currentIndex)
        verify(view.contentY >= end - 40, "one row, not the top: " + view.contentY + " from " + end)
        verify(!panel.log.following, "reading back")
        core.emit("things", "event", {n: "x"})
        wait(50)
        compare(view.currentIndex, 198, "a new event leaves the reader's row")
        verify(!panel.log.following)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        tryVerify(() => panel.log.following, 2000, "back at the newest, it follows again")
    }

    // A page that very large events cut short doesn't fill the view, so nothing scrolls to its top:
    // the older rows are read by themselves until it is full, and no further.
    function test_event_log_fills_its_view_past_a_page_cut_short() { // spec: APP-134, QA-106
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        core.topicSubscribed("*")
        panel.log.rawEvents.expanded = true
        const page = (from, to, more) => {
            const events = []
            for (let n = from; n <= to; ++n)
                events.push({id: n, at: "2026-12-20T10:00:00.000Z", topic: "things", seq: n, kind: "event", data: {n: n}})
            return ok({events: events, more: more, seqs: {things: 40}})
        }
        const asks = isTool("diagnostics.events")
        answer(core, asks, page(40, 40, true))
        const second = answer(core, asks, page(38, 39, true))
        compare(second.args.before, 40)
        const third = answer(core, asks, page(18, 37, true))
        compare(third.args.before, 38)
        const view = panel.log.view
        tryVerify(() => view.count === 23 && view.contentHeight > view.height, 5000)
        tryVerify(() => lastRowShown(view) >= 21, 5000, "still at the newest")
        wait(50)
        compare(callsOf(core, "diagnostics.events").length, 3, "a full view asks for no more")
        // The rest at the top, as before.
        view.positionViewAtBeginning()
        view.movementEnded()
        verify(!panel.log.following)
        verify(panel.log.model.hasOlder)
    }

    function test_event_log_says_what_it_leaves_out() { // spec: APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        verify(shows(panel.log, "Telemetry samples, job progress, a job's repeated status and preview frames aren't kept here"),
               texts(panel.log).join(" | "))
        verify(shows(panel.log, "It starts with the events from before the app started; Diagnostics keeps them 90 days. Scroll up for older rows. Recent errors keep their own list."),
               texts(panel.log).join(" | "))
        core.emit("diagnostics", "event", {kind: "error", code: "store.io", tool: "asset.get", at: "2026-10-30T10:00:00Z"})
        for (let i = 0; i < 1000; ++i)
            core.emit("telemetry", "event", {kind: "sample", snapshot: snapshot()})
        tryVerify(() => shows(panel.log, "1 event"), 5000, texts(panel.log).join(" | "))
        compare(panel.log.view.count, 1, "1,000 samples push nothing out")
        verify(panel.log.model.get(0).text.indexOf("store.io") >= 0)
    }

    // A core too old to take every topic sends the log nothing: it says so, and only then
    // (Core.coreTakesAllTopics; its Rust unit test pins the protocols).
    function test_event_log_says_when_the_core_is_too_old_for_it() { // spec: APP-134, ARCH-029
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const note = "older than the event log needs"
        verify(!shows(panel.log, note), "a core that takes every topic gets no note")
        core.applyState({connection: "ready", coreProtocol: "1.4", coreTakesAllTopics: false})
        tryVerify(() => shows(panel.log, "This core speaks protocol 1.4, " + note), 2000,
                  texts(panel.log).join(" | "))
        core.applyState({connection: "reconnecting", coreTakesAllTopics: false})
        tryVerify(() => !shows(panel.log, note), 2000, "only while ready")
        core.applyState({connection: "ready", coreProtocol: "1.5", coreTakesAllTopics: true})
        tryVerify(() => !shows(panel.log, note), 2000, texts(panel.log).join(" | "))
    }

    function test_event_log_takes_the_shells_model_when_it_has_one() { // spec: ARCH-121
        const core = makeCore()
        const given = createTemporaryObject(logComponent, tc, {core: core})
        core.emit("before", "event", {early: true})
        const panel = makePanel(core, {eventLog: given})
        load(core)
        compare(panel.log.model, given)
        tryVerify(() => panel.log.view.count === 1, 5000, "the events from before the panel")
        core.emit("after", "event", {})
        compare(panel.log.view.count, 2)
        compare(panel.ownLog.rowCount(), 0, "its own model stays out of the way")

        // With none, the panel's own model follows the core.
        const alone = makePanel(makeCore())
        verify(alone.log.model === alone.ownLog)
        alone.core.emit("things", "event", {})
        compare(alone.log.view.count, 1)
    }

    // --- The bundle and its preview (QA-121) ------------------------------------------------------

    // A preview as the core writes one, under `dir`: its files, a hidden full copy of
    // engines.json and its index.json, which holds each file's marks (UTF-8 bytes); and the answer.
    function previewOf(dir, over) {
        const files = dir + "/bp_0123456789abcdef/files"
        const full = dir + "/bp_0123456789abcdef/full"
        verify(TestFiles.mkpath(files + "/logs") && TestFiles.mkpath(full))
        const health = "{\n  \"dropped\": 0\n}\n"
        const engines = "{\n  \"root\": \"<path>\",\n  \"node\": \"custom node 1\"\n}\n"
        const log = "started\nopened %USERPROFILE% for Sample Title\n"
        verify(TestFiles.write(files + "/health.json", health))
        verify(TestFiles.write(files + "/engines.json", engines))
        verify(TestFiles.write(full + "/engines.json", "{\n  \"root\": \"<path>\",\n  \"node\": \"sample-nodes\"\n}\n"))
        verify(TestFiles.write(files + "/logs/lil-core.2027-01-15.log", log))
        verify(TestFiles.write(dir + "/bp_0123456789abcdef/index.json", JSON.stringify({created: 1, files: [
            {name: "health.json", redactions: 0},
            {name: "engines.json", redactions: 2,
             marks: [{kind: "path", start: 13, len: 6}, {kind: "custom_node", start: 33, len: 13}]},
            {name: "logs/lil-core.2027-01-15.log", redactions: 1, marks: [{kind: "profile", start: 15, len: 13}]}
        ]})))
        return Object.assign({
            preview: "bp_0123456789abcdef", dir: files, form: "shareable",
            files: [
                {name: "health.json", bytes: health.length, redactions: {}},
                {name: "engines.json", bytes: engines.length, redactions: {path: 1, custom_node: 1}},
                {name: "logs/lil-core.2027-01-15.log", bytes: log.length, redactions: {profile: 1}}
            ]
        }, over || {})
    }

    // The panel with its preview open on `preview`.
    function previewed(core, panel, preview) {
        panel.exportButton.click()
        const call = answer(core, isTool("diagnostics.bundle"), ok(preview))
        compare(call.args, {preview: true}, "a preview, no job, and no path named by the panel")
        tryVerify(() => panel.bundlePreview.visible && panel.bundlePreview.lineView.count > 0, 5000)
        return panel.bundlePreview
    }

    function visibleLine(item, name) {
        for (const c of findAll(item, name))
            if (c.visible)
                return c
        return null
    }

    // Every item under `item` named `name`, each once.
    function findAll(item, name) {
        const out = []
        const walkItem = i => {
            if (!i || out.indexOf(i) >= 0 && i.objectName === name)
                return
            if (i.objectName === name)
                out.push(i)
            for (const c of (i.children || []))
                walkItem(c)
            if (i.contentItem && i.contentItem !== i && (i.children || []).indexOf(i.contentItem) < 0)
                walkItem(i.contentItem)
        }
        walkItem(item)
        return out
    }

    function test_export_opens_the_preview_and_saves_where_you_pick() { // spec: ARCH-121, ARCH-122, APP-134, QA-121
        const core = makeCore()
        const shim = makeShim()
        const panel = makePanel(core, {shim: shim})
        load(core)
        const dir = TestFiles.newDir("bundle-preview")
        compare(panel.exportButton.text, "Export diagnostics bundle")
        verify(!panel.explorerButton.visible, "nothing to show yet")
        const preview = previewed(core, panel, previewOf(dir))
        verify(!panel.exportButton.enabled, "one at a time")
        compare(preview.fileList.count, 3, "each file once")
        verify(shows(preview, "Removed: 1 custom node name, 1 path, 1 user folder."), texts(preview).join(" | "))
        verify(shows(preview, "Nothing was removed here."))
        // The second file: its marks in place, and its line the full form holds otherwise.
        preview.fileList.currentIndex = 1
        tryVerify(() => preview.lineView.count === 4 && findAll(preview.lineView, "removedMark").length === 2, 5000)
        const differs = findAll(preview.lineView, "differsMark").filter(m => m.visible)
        compare(differs.length, 1, "the node's line differs in the full form")
        verify(shows(preview, "Removed here: 1 custom node name, 1 path."))

        // Save: where it goes, then the warnings, before anything is written.
        preview.saveButton.click()
        const asked = answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        compare(asked.args, {}, "the diagnostics folder")
        verify(visibleLine(preview.warnings, "publicIssueLine") !== null)
        verify(visibleLine(preview.warnings, "checkPreviewLine") !== null)
        verify(visibleLine(preview.warnings, "syncedLine") === null)
        verify(!shows(preview, "holds no names") && !shows(preview, "no names"), "no promise names are gone")
        compare(callsOf(core, "diagnostics.bundle_save"), [], "nothing written yet")
        const to = dir + "/picked.zip"
        preview.destination = to
        preview.askDestination()
        compare(answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false})).args, {to: to})
        preview.confirmSaveButton.click()
        const saved = answer(core, isTool("diagnostics.bundle_save"),
                             ok({path: to, bytes: 18, files: ["health.json", "engines.json"], redactions: 12345}))
        compare(saved.args, {preview: "bp_0123456789abcdef", form: "shareable", to: to})
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
        tryVerify(() => !preview.visible && panel.banner.visible, 5000)
        compare(panel.banner.kind, "ok")
        verify(panel.banner.text.indexOf(to) >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("12,345") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("leaves this PC only when you hand it on") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("Look through the bundle before you share it") >= 0, "the preview is gone: " + panel.banner.text)
        verify(panel.exportButton.enabled)
        verify(panel.explorerButton.visible)
        panel.explorerButton.click()
        compare(shim.shown, [to])
        // The next export starts at the diagnostics folder, its search box empty.
        preview.searchField.text = "left from before"
        const next = previewed(core, panel, previewOf(dir))
        compare(next.destination, "", "not the file the last bundle went to")
        compare(next.searchField.text, "")
        next.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    // PDF-R18: a folder another program syncs is warned of before the zip is written, and "Back"
    // returns to the preview with nothing written.
    function test_synced_destination_warns() { // spec: QA-121, PDF-R18
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-synced")
        const preview = previewed(core, panel, previewOf(dir))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        const to = dir + "/OneDrive/bundle.zip"
        preview.destination = to
        preview.askDestination()
        verify(!preview.confirmSaveButton.enabled, "no save before the answer")
        compare(answer(core, isTool("diagnostics.bundle_destination"), ok({synced: true})).args, {to: to})
        tryVerify(() => visibleLine(preview.warnings, "syncedLine") !== null, 5000)
        verify(shows(preview, Words.syncedLine))
        preview.backButton.click()
        verify(preview.visible && preview.fileList.visible, "back to the preview")
        compare(callsOf(core, "diagnostics.bundle_save"), [], "nothing written")
        // The diagnostics folder again: no warning once it says so.
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.folderButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => visibleLine(preview.warnings, "syncedLine") === null, 5000)
    }

    // QA-121: every save shows the public-issue line; the full form, made as a preview of its own,
    // shows its own warning too, and the old preview is removed.
    function test_public_issue_warning_on_every_save() { // spec: QA-121, PDF-R18
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-public")
        for (let round = 0; round < 2; ++round) {
            const preview = previewed(core, panel, previewOf(dir))
            preview.saveButton.click()
            answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
            verify(visibleLine(preview.warnings, "publicIssueLine") !== null, "save " + round)
            compare(String(visibleLine(preview.warnings, "publicIssueLine").text), Words.publicIssueLine)
            if (round === 1) {
                preview.backButton.click()
                preview.discardButton.click()
                break
            }
            preview.fullForm.click()
            const warning = "This full bundle holds what each job was given. That can include your prompts, adult content and folder paths, so keep it for yourself or share it only with someone you trust."
            const made = answer(core, isTool("diagnostics.bundle"),
                                ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full", warning: warning})))
            compare(made.args, {preview: true, form: "full"})
            compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
            answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
            tryVerify(() => visibleLine(preview.warnings, "fullWarningLine") !== null, 5000)
            verify(visibleLine(preview.warnings, "publicIssueLine") !== null, "the full form too")
            verify(shows(preview, warning))
            verify(!shows(preview, "LILITH removes the names"), "the full form keeps them: " + texts(preview).join(" | "))
            verify(!shows(preview, "exactly as it will be saved"), "the lines shown are the shareable form's")
            verify(preview.fullForm.checked)
            preview.confirmSaveButton.click()
            compare(answer(core, isTool("diagnostics.bundle_save"), ok({path: dir + "/f.zip", bytes: 1, files: [], redactions: 0})).args,
                    {preview: "bp_fedcba9876543210", form: "full"})
            answer(core, isTool("diagnostics.bundle_discard"), ok({}))
            tryVerify(() => !preview.visible, 5000)
        }
    }

    // QA-121: the search box finds the text in every file of the bundle, ignoring case, in this
    // process; a hit opens its file at its line.
    function test_search_finds_text_in_every_file() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-search")
        const preview = previewed(core, panel, previewOf(dir))
        const before = core.calls.length
        preview.searchField.text = "sample title"
        preview.searchField.accepted()
        tryVerify(() => preview.hitList.count === 1, 5000)
        compare(preview.hits[0].file, "logs/lil-core.2027-01-15.log")
        compare(preview.hits[0].line, 2)
        verify(shows(preview, "Found in 1 line."))
        compare(core.calls.length, before, "the search never reaches the core")
        // Opened from the keyboard, as a click opens it.
        preview.hitList.forceActiveFocus(Qt.TabFocusReason)
        preview.hitList.currentIndex = 0
        keyClick(Qt.Key_Return)
        tryCompare(preview, "selected", 2)
        preview.fileList.currentIndex = 0
        tryCompare(preview, "selected", 0)
        preview.hitList.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Enter)
        tryCompare(preview, "selected", 2)
        // The full form searches the full copies too.
        preview.preview = Object.assign({}, preview.preview, {form: "full"})
        preview.search("SAMPLE-NODES")
        tryVerify(() => preview.hitList.count === 1 && preview.hits[0].file === "engines.json", 5000)
        preview.search("nowhere in it")
        tryVerify(() => !preview.searching && preview.hits.length === 0, 5000)
        verify(shows(preview, "Not found in the bundle's files."))
    }

    // An answer the core had to cut holds no preview: the panel says so in words, for the first
    // preview and for a switch of form, and never opens one with no files. A preview whose index
    // can't be read says that too, instead of showing a file with no marks.
    function test_a_cut_answer_is_an_error_and_never_an_empty_preview() { // spec: QA-121, ARCH-025
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        panel.exportButton.click()
        answer(core, isTool("diagnostics.bundle"), ok({truncated: true}))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.kind, "danger")
        verify(panel.banner.text.indexOf(Words.cutPreviewLine) >= 0, panel.banner.text)
        verify(!panel.bundlePreview.visible, "no empty preview")
        verify(panel.exportButton.enabled)

        const made = previewOf(TestFiles.newDir("bundle-cut"))
        const preview = previewed(core, panel, made)
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.fullForm.click()
        answer(core, isTool("diagnostics.bundle"), ok({truncated: true}))
        tryVerify(() => preview.banner.visible, 5000)
        verify(preview.banner.text.indexOf(Words.cutPreviewLine) >= 0, preview.banner.text)
        compare(preview.form, "shareable")
        compare(preview.files.length, 3, "the preview there was stays")
        compare(callsOf(core, "diagnostics.bundle_discard"), [])

        preview.backButton.click()
        verify(TestFiles.write(made.dir + "/../index.json", "{"))
        preview.fileList.currentIndex = 1
        tryVerify(() => !preview.reading && preview.readFailed !== "", 5000)
        verify(shows(preview, "This file can't be read"), texts(preview).join(" | "))
    }

    // A crash's message is left out of the shareable form: the preview counts it and says why, and
    // that the full form keeps it. Without one, or in the full form, it says nothing of it.
    function test_a_left_out_crash_message_is_said() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const made = previewOf(TestFiles.newDir("bundle-crash"))
        const preview = previewed(core, panel, made)
        const line = find(preview, i => i.objectName === "crashMessageLine")
        verify(!line.visible)
        made.files[2].redactions = {profile: 1, crash_message: 2}
        preview.open(made)
        verify(line.visible)
        verify(shows(preview, "2 crash messages"), texts(preview).join(" | "))
        preview.open(Object.assign({}, made, {form: "full"}))
        verify(!line.visible)
    }

    // A switch of form that fails leaves the box, the warnings and the save on the form there is.
    function test_a_failed_switch_keeps_the_form() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-switch")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.fullForm.click()
        answer(core, isTool("diagnostics.bundle"), failed({code: "store.io", message: "The disk is full."}))
        tryVerify(() => !preview.busy, 5000)
        compare(preview.form, "shareable")
        verify(!preview.fullForm.checked, "the box shows the shareable form")
        verify(visibleLine(preview.warnings, "publicIssueLine") !== null)
        preview.backButton.click()
        preview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    function test_discard_removes_the_preview() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-discard")))
        preview.discardButton.click()
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
        verify(!preview.visible)
        verify(panel.exportButton.enabled)
        compare(callsOf(core, "diagnostics.bundle_save"), [])
    }

    // What diagnostics-check.ps1 can't read from the native dialog on every Windows build. The dialog
    // here is Qt's own, the offscreen platform's.
    function test_the_save_dialog_asks_for_a_zip() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-dialog")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.chooseButton.click()
        tryVerify(() => preview.saveDialog.item !== null, 5000, "the dialog is made")
        const dialog = preview.saveDialog.item
        compare(dialog.nameFilters, ["ZIP files (*.zip)"])
        compare(dialog.defaultSuffix, "zip")
        compare(dialog.fileMode, FileDialog.SaveFile)
        dialog.reject()
        wait(50)
        compare(preview.destination, "", "a cancel keeps the diagnostics folder")
        compare(callsOf(core, "diagnostics.bundle_save"), [], "a cancel saves nothing")
    }

    function test_a_failed_bundle_says_why_and_its_fix() { // spec: ARCH-121
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core)
        // An unknown action is shown by its label and does nothing else.
        panel.exportBundle()
        answer(core, isTool("diagnostics.bundle"), failed({code: "store.io", message: "The disk is <b>full</b>.",
            fix: {ui_action: {id: "free_disk", label: "Free some disk"}, user_hint: "Remove old files."}}))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.kind, "danger")
        for (const s of ["The disk is <b>full</b>.", "Remove old files.", "Free some disk"])
            verify(panel.banner.text.indexOf(s) >= 0, panel.banner.text)
        verify(!panel.fixButton.visible, "no button for an action this build doesn't know")
        verify(!panel.explorerButton.visible)
        verify(!panel.bundlePreview.visible, "no preview")

        // show_job with its job: "Show the job", which opens Jobs on it through the shell.
        panel.exportBundle()
        answer(core, isTool("diagnostics.bundle"), failed({code: "x.y", message: "No.", data: {job_id: "j_77"},
            fix: {ui_action: {id: "show_job", label: "Show the job"}}}))
        tryVerify(() => panel.fixButton.visible, 5000)
        compare(panel.fixButton.text, "Show the job")
        panel.fixButton.click()
        compare(shell.opened, [{id: "jobs", method: "showJob", arg: "j_77", focus: true}])
    }

    function test_a_show_job_fix_with_no_button_keeps_its_label() { // spec: ARCH-121
        const fix = {ui_action: {id: "show_job", label: "Show the job"}, user_hint: "Look at it."}
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"models.report": failed({code: "x.y", message: "No report.", fix: fix})})
        tryVerify(() => shows(panel.models, "No report."), 5000)
        verify(shows(panel.models, "Show the job"), "a card has no button, so its label stays: " + texts(panel.models).join(" | "))
        panel.exportBundle()
        answer(core, isTool("diagnostics.bundle"), failed({code: "x.y", message: "No bundle.", fix: fix}))
        tryVerify(() => panel.banner.visible, 5000)
        verify(!panel.fixButton.visible, "no job to open")
        verify(panel.banner.text.indexOf("Show the job") >= 0, panel.banner.text)
    }

    function test_a_failed_save_stays_in_the_preview() { // spec: ARCH-121, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-save-failed")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.confirmSaveButton.click()
        answer(core, isTool("diagnostics.bundle_save"), failed({code: "params.invalid", message: "A file is already there."}))
        tryVerify(() => preview.banner.visible, 5000)
        compare(preview.banner.kind, "danger")
        verify(preview.banner.text.indexOf("A file is already there.") >= 0, preview.banner.text)
        verify(preview.visible, "the preview stays")
        compare(callsOf(core, "diagnostics.bundle_discard"), [], "and isn't removed")
    }

    // What the save step and the line after a save say of the folder is true of it: synced, not
    // synced, or one the core couldn't judge.
    function test_what_a_save_says_fits_the_folder() { // spec: QA-121, ARCH-122, PDF-R18
        const unread = failed({code: "store.io", message: "The folder can't be read."})
        const handOn = "leaves this PC only when you hand it on"
        for (const [folder, reply, line] of [["private", ok({synced: false}), ""],
                                             ["synced", ok({synced: true}), "syncedLine"],
                                             ["unread", unread, "syncUnknownLine"],
                                             ["unjudged", ok({synced: null}), "syncUnknownLine"]]) {
            answered = {}
            const core = makeCore()
            const panel = makePanel(core)
            load(core)
            const dir = TestFiles.newDir("bundle-folder-" + folder)
            const preview = previewed(core, panel, previewOf(dir))
            preview.saveButton.click()
            answer(core, isTool("diagnostics.bundle_destination"), reply)
            tryVerify(() => preview.confirmSaveButton.enabled, 5000, folder + ": it can be saved")
            for (const name of ["syncedLine", "syncUnknownLine"])
                compare(visibleLine(preview.warnings, name) !== null, name === line, folder + ": " + name)
            preview.confirmSaveButton.click()
            answer(core, isTool("diagnostics.bundle_save"), ok({path: dir + "/b.zip", bytes: 1, files: [], redactions: 0}))
            tryVerify(() => panel.banner.visible, 5000)
            const said = panel.banner.text
            compare(said.indexOf(handOn) >= 0, folder === "private", folder + ": " + said)
            compare(said.indexOf("may copy it off this PC") >= 0, folder === "synced", folder + ": " + said)
            compare(said.indexOf("couldn't tell whether another program syncs") >= 0, line === "syncUnknownLine", folder + ": " + said)
        }
    }

    // Two folders picked one after the other: the first one's late answer says nothing of the
    // second.
    function test_a_late_folder_answer_is_for_its_own_folder() { // spec: QA-121, PDF-R18
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-two-folders")
        const preview = previewed(core, panel, previewOf(dir))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        const pick = to => {
            preview.destination = to
            preview.askDestination()
            return nextCall(core, c => c.name === "diagnostics.bundle_destination" && c.args.to === to)
        }
        const first = pick(dir + "/a.zip")
        const second = pick(dir + "/OneDrive/b.zip")
        answered[second.id] = true
        core.respond(second.id, ok({synced: true}))
        tryVerify(() => visibleLine(preview.warnings, "syncedLine") !== null, 5000)
        answered[first.id] = true
        core.respond(first.id, ok({synced: false}))
        verify(visibleLine(preview.warnings, "syncedLine") !== null, "the second folder is synced")
    }

    // While the preview is open nothing of the panel under it takes a click, the wheel or the
    // keyboard, nor is there for a screen reader: over the files, and in the save step, which is
    // mostly empty. The figures are where you left them once it closes.
    function test_nothing_behind_the_preview_is_reached() { // spec: QA-121, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, Shapes.quietFindings())
        tryVerify(() => panel.findingsList.repeater.count === 5, 5000)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        verify(waitForPolish(win), "laid out")
        panel.scroller.contentY = 40
        const row = findingRows(panel)[4].button
        const at = row.mapToItem(panel, row.width / 2, row.height / 2)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-over")))
        const check = step => {
            mouseClick(panel, at.x, at.y)
            mouseWheel(panel, at.x, at.y, 0, -240)
            compare(panel.selectedFinding, "", step + ": no click reaches a row under it")
            compare(panel.scroller.contentY, 40, step + ": nor the wheel")
            for (let i = 0; i < 20; ++i) {
                keyClick(Qt.Key_Tab)
                verify(holds(preview, win.activeFocusItem), step + ", Tab " + i + ": " + win.activeFocusItem)
                verify(win.activeFocusItem.visible, step + ", Tab " + i + ": it shows")
            }
            compare(walk.interactiveCount(panel), walk.interactiveCount(preview), step + ": only the preview is there")
        }
        check("the files")
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        const save = preview.confirmSaveButton
        verify(save.mapToItem(panel, 0, save.height).y < at.y, "the row is under the step's empty part")
        check("the save step")
        preview.backButton.click()
        preview.discardButton.click()
        tryVerify(() => !preview.visible, 5000)
        compare(panel.scroller.contentY, 40, "where it was scrolled to")
        mouseClick(panel, at.x, at.y)
        verify(panel.selectedFinding !== "", "the row takes the click again")
    }

    // The keyboard stays on something that shows as the save step opens and closes, as the form
    // changes, and as a control goes with its own press.
    function test_the_save_step_keeps_the_keyboard_on_what_shows() { // spec: QA-121, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        const dir = TestFiles.newDir("bundle-keyboard")
        const preview = previewed(core, panel, previewOf(dir))
        const press = button => {
            button.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => button.activeFocus, 2000, button.text + " has the focus")
            keyClick(Qt.Key_Space)
        }
        const has = (item, why) => tryVerify(() => item.activeFocus && item.visible, 2000, why + ": " + win.activeFocusItem)
        press(preview.saveButton)
        has(preview.fullForm, "the save step's first control")
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        press(preview.backButton)
        has(preview.saveButton, "back on Save…")

        press(preview.saveButton)
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        press(preview.fullForm)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"})))
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        has(preview.fullForm, "the form's box, once the other form is there")

        preview.destination = dir + "/a.zip"
        press(preview.folderButton)
        has(preview.chooseButton, "\"Use the diagnostics folder\" is gone")
        press(preview.backButton)

        // The lines found go while the keyboard is on them.
        preview.search("sample title")
        tryVerify(() => preview.hitList.count === 1, 5000)
        preview.hitList.forceActiveFocus(Qt.TabFocusReason)
        preview.search("nowhere in it")
        tryVerify(() => !preview.searching, 5000)
        has(preview.searchField, "no line found")
    }

    // A hit in the file already open says nothing of where the next file opens.
    function test_a_hit_leaves_the_next_file_at_its_top() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const made = previewOf(TestFiles.newDir("bundle-hit"))
        const rows = n => Array.from({length: 400}, (_, i) => i === n ? "a needle" : "row " + i).join("\n") + "\n"
        verify(TestFiles.write(made.dir + "/health.json", rows(300)))
        verify(TestFiles.write(made.dir + "/logs/lil-core.2027-01-15.log", rows(-1)))
        const preview = previewed(core, panel, made)
        tryVerify(() => preview.lineView.count >= 400, 5000)
        preview.search("needle")
        tryVerify(() => preview.hits.length === 1, 5000)
        preview.showHit(preview.hits[0])
        verify(preview.lineView.contentY > 0, "at the hit")
        preview.fileList.currentIndex = 2
        tryVerify(() => !preview.reading && preview.lineView.count >= 400, 5000)
        compare(preview.lineView.contentY, preview.lineView.originY, "the next file from its top")
    }

    // A hit in a file that is still being read: pressed twice it still leads to its line, and
    // another file chosen meanwhile opens at its own top.
    function test_a_hit_waits_for_its_own_file() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const made = previewOf(TestFiles.newDir("bundle-hit-loading"))
        const rows = n => Array.from({length: 400}, (_, i) => i === n ? "a needle" : "row " + i).join("\n") + "\n"
        verify(TestFiles.write(made.dir + "/engines.json", rows(300)))
        verify(TestFiles.write(made.dir + "/logs/lil-core.2027-01-15.log", rows(-1)))
        const preview = previewed(core, panel, made)
        const view = preview.lineView
        preview.search("needle")
        tryVerify(() => preview.hits.length === 1, 5000)
        const hit = preview.hits[0]
        preview.showHit(hit)
        verify(preview.reading, "its file is being read")
        preview.showHit(hit)
        tryVerify(() => !preview.reading && view.count >= 400, 5000)
        const row = view.itemAtIndex(300)
        verify(row && row.y >= view.contentY && row.y < view.contentY + view.height, "pressed twice: at the hit")

        preview.fileList.currentIndex = 0
        tryVerify(() => !preview.reading, 5000)
        preview.showHit(hit)
        verify(preview.reading)
        preview.fileList.currentIndex = 2
        tryVerify(() => !preview.reading && view.count >= 400, 5000)
        compare(view.contentY, view.originY, "another file chosen meanwhile, from its top")
    }

    function test_a_file_explorer_cant_show_is_said() { // spec: ARCH-121
        const core = makeCore()
        const shim = makeShim()
        const panel = makePanel(core, {shim: shim})
        load(core)
        const dir = TestFiles.newDir("bundle-moved")
        const preview = previewed(core, panel, previewOf(dir))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.confirmSaveButton.click()
        answer(core, isTool("diagnostics.bundle_save"), ok({path: dir + "/picked.zip", bytes: 1, files: [], redactions: 0}))
        tryVerify(() => panel.explorerButton.visible, 5000)
        shim.accepts = false
        panel.explorerButton.click()
        compare(panel.banner.kind, "danger")
        verify(panel.banner.text.indexOf("Explorer can't show") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf(dir + "/picked.zip") >= 0, panel.banner.text)
    }

    function test_explorer_takes_only_an_existing_zip() { // spec: ARCH-121
        const dir = TestFiles.newDir("explorer")
        const zip = dir + "/a.zip"
        verify(TestFiles.write(zip, "x"))
        verify(TestFiles.write(dir + "/a.exe", "x"))
        verify(TestFiles.mkpath(dir + "/folder.zip"))
        const argument = LilShim.explorerSelectArgument(zip)
        verify(argument.startsWith('/select,"') && argument.endsWith('a.zip"'), argument)
        verify(argument.indexOf("/", 1) < 0 || argument.indexOf("\\") > 0, "native separators: " + argument)
        for (const refused of [dir + "/missing.zip", dir + "/a.exe", dir + "/folder.zip", "a.zip", ""])
            compare(LilShim.explorerSelectArgument(refused), "", refused)
    }

    // --- The model inventory --------------------------------------------------------------------

    function test_models_report_states_are_listed() { // spec: CORE-164
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"models.report": ok(report({
            models: [
                {path: "checkpoints\\a<b>.safetensors", size: 2147483648, sha256: "aa", family: "sdxl", states: ["orphan"], untrusted: true},
                {path: "loras\\b.safetensors", size: 1048576, sha256: "bb", family: null, states: ["duplicate", "unknown_family"], untrusted: true},
                {path: "vae\\c.gguf", size: 1048576, sha256: null, family: "flux", states: [], model_id: "m_c", model_name: "Flux VAE", untrusted: true}],
            missing: [{model_id: "m_gone", model_name: "Gone model", sha256: "cc"}]}))})
        tryVerify(() => panel.models.rows.length === 4, 5000)
        verify(shows(panel.models, "3 model files, in D:\\comfy"), texts(panel.models).join(" | "))
        verify(shows(panel.models, "1 orphan, 1 duplicate, 1 of unknown family, 1 missing"), texts(panel.models).join(" | "))
        const row = n => panel.models.view.itemAtIndex(n)
        tryVerify(() => row(0) !== null, 5000)
        verify(shows(row(0), "Missing"), texts(row(0)).join(" | "))
        verify(shows(row(0), "Gone model"))
        verify(shows(row(1), "checkpoints\\a<b>.safetensors"), "the name as its text")
        verify(shows(row(1), "2 GiB"), texts(row(1)).join(" | "))
        verify(shows(row(1), "sdxl"))
        verify(shows(row(1), "orphan"))
        verify(shows(row(2), "duplicate"))
        verify(shows(row(2), "unknown family"))
        verify(shows(row(3), "Flux VAE"))
        verify(shows(row(3), "not hashed"), "a file never read: " + texts(row(3)).join(" | "))
    }

    // The states line says the noun that fits each count: "1 orphan", "3 orphans".
    function test_models_report_counts_read_as_words() { // spec: CORE-164
        const core = makeCore()
        const panel = makePanel(core)
        const file = (name, states) => ({path: "loras\\" + name + ".safetensors", size: 1048576, sha256: name, family: null,
                                         states: states, untrusted: true})
        load(core, {"models.report": ok(report({
            models: [file("a", ["orphan", "duplicate"]), file("b", ["orphan", "duplicate"]), file("c", ["orphan", "duplicate"])],
            missing: [{model_id: "m_gone", model_name: "Gone model", sha256: "cc"},
                      {model_id: "m_lost", model_name: "Lost model", sha256: "dd"},
                      {model_id: "m_away", model_name: "Away model", sha256: "ee"}]}))})
        tryVerify(() => panel.models.rows.length === 6, 5000)
        verify(shows(panel.models, "3 orphans, 3 duplicates, 3 missing"), texts(panel.models).join(" | "))
    }

    function test_a_registry_that_isnt_read_calls_nothing_orphan() { // spec: CORE-164
        for (const [status, words] of [["missing", "registry/models.yaml doesn't exist"],
                                       ["unreadable", "registry/models.yaml couldn't be read"],
                                       ["no_workspace", "There is no default workspace"]]) {
            answered = {}
            const core = makeCore()
            const panel = makePanel(core)
            load(core, {"models.report": ok(report({registry: status, models: [
                {path: "a.safetensors", size: 10, sha256: "aa", family: "sdxl", states: ["orphan"], untrusted: true}]}))})
            tryVerify(() => panel.models.rows.length === 1, 5000, status)
            verify(shows(panel.models, words), status + ": " + texts(panel.models).join(" | "))
            verify(shows(panel.models, "no file is called orphan or missing"))
            tryVerify(() => panel.models.view.itemAtIndex(0) !== null, 5000)
            verify(!shows(panel.models.view.itemAtIndex(0), "orphan"), status)
            verify(!texts(panel.models).some(t => /\d orphan/.test(t)), status)
        }
    }

    function test_models_report_before_the_first_inventory_and_when_not_configured() { // spec: CORE-164
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"engines.status": ok({engines: [comfy({inventory: undefined})]}),
                    "models.report": ok(report({refreshed: null}))})
        tryVerify(() => shows(panel.models, "No inventory yet"), 5000, texts(panel.models).join(" | "))
        // The core's `status` event when the job keeps the capture: the environment is read again.
        const environments = callsOf(core, "engines.environment").length
        core.emit("engines", "event", {kind: "status", engine: comfy({inventory: undefined})})
        answer(core, isTool("engines.environment"), ok({captures: [capture("2026-10-30T10:00:00Z")], changes: []}))
        tryVerify(() => shows(panel.engines, "Engine environment recorded"), 5000, texts(panel.engines).join(" | "))
        compare(callsOf(core, "engines.environment").length, environments + 1)
        verify(shows(panel.models, "No inventory yet"), "no new inventory yet")
        // Its `status` event when the job keeps the inventory (set_inventory, core test
        // engines_topic_says_when_the_inventory_and_the_capture_are_kept): the report is read again;
        // the same inventory isn't.
        const before = callsOf(core, "models.report").length
        core.emit("engines", "event", {kind: "status", engine: comfy()})
        answer(core, isTool("models.report"), ok(report()))
        tryVerify(() => shows(panel.models, "0 model files"), 5000, texts(panel.models).join(" | "))
        verify(shows(panel.engines, "1,234 model files"))
        compare(callsOf(core, "models.report").length, before + 1)
        core.emit("engines", "event", {kind: "status", engine: comfy({state: "starting"})})
        wait(1100)
        compare(callsOf(core, "models.report").length, before + 1)

        const core2 = makeCore()
        const panel2 = makePanel(core2)
        answered = {}
        load(core2, {"models.report": failed({code: "engine.not_configured", message: "ComfyUI has no root."})})
        tryVerify(() => shows(panel2.models, "ComfyUI has no root."), 5000, texts(panel2.models).join(" | "))
    }

    function test_model_sizes_read_in_their_own_unit() { // spec: CORE-164
        const core = makeCore()
        const panel = makePanel(core)
        const entry = (path, size) => ({path: path, size: size, sha256: "a", family: "x", states: [], untrusted: true})
        load(core, {"models.report": ok(report({models: [entry("a", 500), entry("b", 30 * 1024), entry("c", 144 * 1048576), entry("d", 6.5 * 1073741824)]}))})
        tryVerify(() => panel.models.view.itemAtIndex(3) !== null, 5000)
        for (const [row, size] of [[0, "500 B"], [1, "30 KiB"], [2, "144 MiB"], [3, "6.5 GiB"]])
            verify(shows(panel.models.view.itemAtIndex(row), size), size + ": " + texts(panel.models.view.itemAtIndex(row)).join(" | "))
    }

    // --- The thumbnail cache --------------------------------------------------------------------

    function test_the_thumbnail_cache_shows_its_size_and_clears() { // spec: APP-038
        const core = makeCore()
        const panel = makePanel(core)
        const card = panel.thumbCache
        const forgot = {count: 0}
        card.thumbs = {reset: () => { forgot.count += 1 }}
        answer(core, isTool("diagnostics.thumbs"), ok({bytes: 144 * 1048576, entries: 1200, cap_bytes: 4096 * 1048576}))
        tryVerify(() => shows(card, "Size: 144 MiB in 1,200 thumbnails, of a 4 GiB cap"), 5000, texts(card).join(" | "))
        verify(shows(card, "[thumbnails] cache_cap_mib in suite.toml"), texts(card).join(" | "))

        verify(button(card, "Clear"), "Clear is offered")
        mouseClick(card.clearButton)
        const call = answer(core, isTool("diagnostics.clear_thumbs"), ok({removed: 1200, bytes: 0, entries: 0, cap_bytes: 4096 * 1048576}))
        compare(JSON.stringify(call.args), "{}")
        tryVerify(() => shows(card, "Size: 0 B in 0 thumbnails"), 5000, texts(card).join(" | "))
        compare(forgot.count, 1, "the app's thumbnails are forgotten, to be asked for again")

        // A clear that fails says why, and forgets nothing.
        mouseClick(card.clearButton)
        answer(core, isTool("diagnostics.clear_thumbs"), failed({code: "workspace.not_found", message: "No default workspace."}))
        tryVerify(() => shows(card, "The thumbnail cache wasn't cleared"), 5000, texts(card).join(" | "))
        compare(forgot.count, 1)
    }

    // PDF-R23: a clear with no answer after the slow-call wait says so, and "Stop waiting" drops it,
    // gives Clear back and reads the size again.
    function test_a_slow_clear_can_be_stopped() { // spec: APP-038, APP-034
        const core = makeCore()
        const panel = makePanel(core)
        const card = panel.thumbCache
        card.slowWaitMs = 2000
        answer(core, isTool("diagnostics.thumbs"), ok({bytes: 144 * 1048576, entries: 1200, cap_bytes: 4096 * 1048576}))
        tryVerify(() => shows(card, "Size: 144 MiB"), 5000, texts(card).join(" | "))
        mouseClick(card.clearButton)
        // Before anything runs the event loop: the timer can't have fired.
        verify(!card.slowLine.visible, "no line before the slow-call wait")
        const clear = nextCall(core, isTool("diagnostics.clear_thumbs"))
        verify(!card.clearButton.enabled, "Clear waits for its answer")
        tryVerify(() => card.slowLine.visible, 5000)
        compare(card.slowLine.text, "This is taking longer than usual.")
        compare(card.slowLine.button.text, "Stop waiting")
        verify(shows(card, "This is taking longer than usual."), texts(card).join(" | "))

        verify(waitForPolish(card.Window.window), "laid out")
        mouseClick(card.slowLine.button)
        verify(core.cancelled.indexOf(clear.id) >= 0, "the clear is dropped here")
        verify(!card.clearing && card.clearButton.enabled, "Clear is back")
        verify(!card.slowLine.visible)
        answer(core, isTool("diagnostics.thumbs"), ok({bytes: 0, entries: 0, cap_bytes: 4096 * 1048576}))
        tryVerify(() => shows(card, "Size: 0 B in 0 thumbnails"), 5000, texts(card).join(" | "))
    }

    // PDF-R22, PDF-R23: a bundle being made is a long call. After the slow-call wait the panel says
    // so; "Stop waiting" gives its button and the keyboard back, and the preview that comes after
    // all is removed, not opened.
    function test_a_slow_bundle_can_be_let_go_of() { // spec: APP-034, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        panel.slowWaitMs = 300
        panel.exportButton.click()
        verify(!panel.exportSlowLine.visible, "no line before the slow-call wait")
        const late = nextCall(core, isTool("diagnostics.bundle"))
        tryVerify(() => panel.exportSlowLine.visible, 5000)
        compare(panel.exportSlowLine.button.text, "Stop waiting")
        panel.exportSlowLine.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!panel.exportSlowLine.visible && panel.exportButton.enabled, "the button is back")
        tryVerify(() => panel.exportButton.activeFocus, 2000, "with the keyboard: " + win.activeFocusItem)
        const dir = TestFiles.newDir("bundle-late")
        answered[late.id] = true
        core.respond(late.id, ok(previewOf(dir)))
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
        verify(!panel.bundlePreview.opened, "nobody waits for it")
        verify(panel.exportButton.activeFocus)

        // The next one opens as ever.
        previewed(core, panel, previewOf(dir))
        verify(!panel.exportSlowLine.visible)
        panel.bundlePreview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    // The same in the save step: "Stop waiting" keeps the form there is; a save's line only hides,
    // since the zip may still be written, and how it ends is said.
    function test_a_slow_form_and_a_slow_save_say_so() { // spec: APP-034, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        panel.slowWaitMs = 300
        const dir = TestFiles.newDir("bundle-slow-save")
        const preview = previewed(core, panel, previewOf(dir))
        const line = preview.slowLine
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.fullForm.click()
        const other = nextCall(core, isTool("diagnostics.bundle"))
        compare(preview.confirmSaveButton.text, "Save", "nothing is being saved")
        tryVerify(() => line.visible, 5000)
        compare(line.button.text, "Stop waiting")
        line.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!line.visible && !preview.busy && !preview.fullForm.checked, "the form there is")
        tryVerify(() => preview.fullForm.activeFocus, 2000, "the keyboard: " + win.activeFocusItem)
        answered[other.id] = true
        core.respond(other.id, ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"})))
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_fedcba9876543210"})
        compare(preview.form, "shareable")

        preview.confirmSaveButton.click()
        const save = nextCall(core, isTool("diagnostics.bundle_save"))
        compare(preview.confirmSaveButton.text, "Saving…")
        tryVerify(() => line.visible, 5000)
        compare(line.button.text, "Hide")
        line.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!line.visible && preview.busy, "it still waits")
        answered[save.id] = true
        core.respond(save.id, failed({code: "store.io", message: "The diagnostics bundle could not be written"}))
        tryVerify(() => preview.banner.visible, 5000)
        tryVerify(() => preview.confirmSaveButton.activeFocus, 2000, "the keyboard: " + win.activeFocusItem)
        preview.backButton.click()
        preview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    // "Stop waiting" goes with its press: the keyboard goes to Clear, which is back.
    function test_stop_waiting_gives_the_keyboard_to_clear() { // spec: APP-038, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const card = panel.thumbCache
        card.slowWaitMs = 100
        answer(core, isTool("diagnostics.thumbs"), ok({bytes: 1, entries: 1, cap_bytes: 4096 * 1048576}))
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        card.clearButton.click()
        tryVerify(() => card.slowLine.visible, 5000)
        card.slowLine.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => card.clearButton.activeFocus, 2000, "Clear has it: " + panel.Window.window.activeFocusItem)
    }

    function test_no_configured_comfyui_means_no_report_read() { // spec: CORE-164
        const core = makeCore()
        const panel = makePanel(core)
        answer(core, isTool("engines.status"), ok({engines: [{engine: "comfyui", class: "none", state: "stopped", url: "http://127.0.0.1:8188", listen: "unknown", outside_jobs: {running: 0, queued: 0}, restart_needed: false, models_root_set: false, launch_profile: null, asset_catalogue: "unknown"}]}))
        tryVerify(() => shows(panel.models, "There is no model inventory until ComfyUI's folder is set"), 5000, texts(panel.models).join(" | "))
        wait(50)
        compare(callsOf(core, "models.report"), [], "no engine.not_configured for a panel nobody asked of")
        verify(shows(panel.engines, "ComfyUI isn't configured"), texts(panel.engines).join(" | "))
        verify(!shows(panel.engines, "Where it listens"), texts(panel.engines).join(" | "))
        // Configured later: it reads.
        core.emit("engines", "event", {kind: "status", engine: comfy({state: "stopped", class: "none", inventory: undefined})})
        answer(core, isTool("models.report"), ok(report({refreshed: null})))
        tryVerify(() => shows(panel.models, "No inventory yet"), 5000)
    }

    function test_no_root_means_no_report_read_whatever_the_engine() { // spec: CORE-164
        const core = makeCore()
        const panel = makePanel(core)
        answer(core, isTool("engines.status"), ok({engines: [comfy({class: "attached", launch_profile: null, inventory: undefined, models_root_set: false})]}))
        tryVerify(() => shows(panel.models, "There is no model inventory until ComfyUI's folder is set"), 5000, texts(panel.models).join(" | "))
        wait(50)
        compare(callsOf(core, "models.report"), [], "models.report would fail with no root, and the core would record it")
        // Shown again, still none.
        panel.visible = false
        tryVerify(() => !panel.shown, 5000)
        panel.visible = true
        tryVerify(() => panel.shown, 5000)
        wait(2100)
        compare(callsOf(core, "models.report"), [])
        // The same for an engine that has a launch profile but no root, stopped.
        core.emit("engines", "event", {kind: "status", engine: comfy({class: "none", state: "stopped", inventory: undefined, models_root_set: false})})
        wait(1100)
        compare(callsOf(core, "models.report"), [])
        // A root set, on an attached engine with no inventory yet: the report says so itself.
        core.emit("engines", "event", {kind: "status", engine: comfy({class: "attached", launch_profile: null, inventory: undefined})})
        answer(core, isTool("models.report"), ok(report({refreshed: null})))
        tryVerify(() => shows(panel.models, "No inventory yet"), 5000, texts(panel.models).join(" | "))
        verify(!shows(panel.models, "folder is set"), texts(panel.models).join(" | "))
    }

    function test_hidden_cards_follow_nothing() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const topics = ["engines", "diagnostics", "desktop", "telemetry", "jobs"]
        for (const topic of topics)
            verify(core.subscriberCount(topic) >= 1, topic + ": a card's")
        panel.visible = false
        tryVerify(() => !panel.shown, 5000)
        for (const topic of topics)
            compare(core.subscriberCount(topic), 0, topic + ": no card's")
        panel.visible = true
        tryVerify(() => panel.shown, 5000)
        for (const topic of topics)
            verify(core.subscriberCount(topic) >= 1, topic + " again")
    }

    function test_focus_moves_on_when_its_row_goes() { // spec: APP-156
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        const row = (code, job) => Object.assign({code: code, count: 1, first_at: "2026-10-30T09:00:00Z", last_at: "2026-10-30T10:00:00Z", last_message: "It failed."},
                                                 job ? {last_tool: "comfy.prompt", last_job_id: job} : {})
        load(core, {"diagnostics.recent": ok({errors: [row("comfyui.out_of_memory", "j_1"), row("store.io", "j_2")]})})
        tryVerify(() => panel.errors.rowsModel.count === 2, 5000)
        const win = panel.Window.window
        const inPanel = item => {
            for (let p = item; p; p = p.parent) {
                if (p === panel)
                    return true
            }
            return false
        }
        const focusOnRow = n => find(panel.errors, i => i.visible && i.text === "Show the job" && typeof i.click === "function"
                                                         && i.Accessible.name.indexOf(n) >= 0).forceActiveFocus(Qt.TabFocusReason)
        // Its row goes.
        focusOnRow(Words.findingTitle(core, "comfyui.out_of_memory"))
        core.emit("diagnostics", "resync_required", null)
        answer(core, isTool("diagnostics.recent"), ok({errors: [row("store.io", "j_2")]}))
        tryVerify(() => panel.errors.rowsModel.count === 1, 5000)
        verify(inPanel(win.activeFocusItem), "the focus stays in the panel: " + win.activeFocusItem)
        // Its row stays, with no job to show any more.
        focusOnRow(Words.findingTitle(core, "store.io"))
        wait(1100)
        core.emit("diagnostics", "resync_required", null)
        answer(core, isTool("diagnostics.recent"), ok({errors: [row("store.io", "")]}))
        tryVerify(() => button(panel.errors, "Show the job") === null, 5000)
        verify(inPanel(win.activeFocusItem), "the focus stays in the panel: " + win.activeFocusItem)
    }

    function test_engine_lines_say_what_is_wrong() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"engines.status": ok({engines: [comfy({state: "unreachable"})]}),
                    "engines.environment": ok({captures: [capture("2026-10-30T10:00:00Z"), capture("2026-10-29T10:00:00Z")],
                        changes: [{what: "node", name: "pack_a", change: "added"},
                                  {what: "node", name: "pack_b", change: "removed"},
                                  {what: "node", name: "pack_c", from: "1.0", change: "changed"}]})})
        tryVerify(() => shows(panel.engines, "pack_c"), 5000, texts(panel.engines).join(" | "))
        const head = find(panel.engines, i => typeof i.tone === "string" && i.text.indexOf("· unreachable") >= 0)
        verify(head, texts(panel.engines).join(" | "))
        compare(head.tone, "warning")
        verify(shows(panel.engines, "pack_a: added, version not known"), texts(panel.engines).join(" | "))
        verify(shows(panel.engines, "pack_b: removed, version not known"))
        verify(shows(panel.engines, "pack_c: 1.0 → version not known"))
        verify(!texts(panel.engines).some(t => /, $|→ $|was $/.test(t)), "no line ends on nothing")
    }

    // --- The notification path and the status lines ---------------------------------------------

    function test_notification_path_problems_are_named() { // spec: APP-146, APP-022
        const path = (over) => Object.assign({toasts: "ready", shortcut: "ok", handlers: "ok"}, over)
        const off = reason => path({toasts: "unavailable", toasts_reason: reason})
        const cases = [
            [off("disabled_for_app"), "Notifications are off for LILITH in Windows Settings"],
            [off("disabled_for_user"), "Notifications are off in Windows Settings"],
            [off("disabled_by_policy"), "A policy blocks notifications"],
            [off("elevated"), "The core runs as administrator, so Windows won't show its notifications"],
            [off("no_platform"), "Windows isn't showing LILITH's notifications on this PC"],
            [off("a_new_reason"), "Windows won't show LILITH's notifications (a_new_reason)"],
            [path({shortcut: "missing"}), "The Start-menu shortcut is missing"],
            [path({shortcut: "wrong"}), "The Start-menu shortcut isn't right for this LILITH"],
            [path({handlers: "missing"}), "This LILITH's lil: links aren't registered"],
            [path({handlers: "other_channel"}), "Another LILITH build or another program handles lil: links"]
        ]
        for (const [p, sentence] of cases) {
            const problems = NotificationText.problems(p)
            compare(problems.length, 1, sentence)
            verify(problems[0].indexOf(sentence) === 0, problems[0])
            verify(problems[0].indexOf("lil doctor") >= 0, "says what to do: " + problems[0])
        }
        // The Settings panel's "Set up" is offered only for what it can set up (Task 27).
        for (const p of [path({shortcut: "missing"}), path({shortcut: "wrong"}), path({handlers: "missing"})])
            verify(NotificationText.problems(p)[0].indexOf('"Set up"') >= 0, NotificationText.problems(p)[0])
        for (const p of [path({handlers: "other_channel"}), off("disabled_for_app"), off("elevated")])
            verify(NotificationText.problems(p)[0].indexOf("Set up") < 0, NotificationText.problems(p)[0])
        verify(NotificationText.problems(path({shortcut: "missing"}))[0].indexOf("Run lil doctor to fix") >= 0)
        // Reachable: not yet shown is no problem.
        compare(NotificationText.problems(path({})), [])
        compare(NotificationText.problems(path({toasts: "not_yet_shown"})), [])
        // Several parts: each its own sentence.
        compare(NotificationText.problems({toasts: "unavailable", toasts_reason: "elevated", shortcut: "wrong", handlers: "missing"}).length, 3)

        // On the card, as read and as it changes.
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"desktop.get": ok(desktop({notification_path: path({toasts: "not_yet_shown"})}))})
        tryVerify(() => shows(panel.notifications, NotificationText.reachable), 5000, texts(panel.notifications).join(" | "))
        core.emit("desktop", "event", {kind: "settings", settings: desktop()})
        answer(core, isTool("desktop.get"), ok(desktop({notification_path: path({toasts: "unavailable", toasts_reason: "disabled_for_user", shortcut: "wrong"})})))
        tryVerify(() => shows(panel.notifications, "Notifications are off in Windows Settings"), 5000)
        verify(shows(panel.notifications, "The Start-menu shortcut isn't right for this LILITH"))
        verify(!shows(panel.notifications, NotificationText.reachable))
    }

    function test_a_failed_desktop_read_is_said() { // spec: APP-146
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"desktop.get": failed({code: "core.bug", message: "The desktop can't be read."})})
        tryVerify(() => shows(panel.notifications, "The desktop can't be read."), 5000, texts(panel.notifications).join(" | "))
        verify(shows(panel.status, "Keep-awake: not known"), texts(panel.status).join(" | "))
    }

    function test_keep_awake_unavailable_is_said() { // spec: ARCH-127
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"desktop.get": ok(desktop({keep_awake_available: false}))})
        tryVerify(() => shows(panel.status, "This PC doesn't let LILITH keep it awake while GPU work runs"), 5000, texts(panel.status).join(" | "))
        const core2 = makeCore()
        const panel2 = makePanel(core2)
        answered = {}
        load(core2)
        tryVerify(() => shows(panel2.status, "Keep-awake is on"), 5000, texts(panel2.status).join(" | "))
        core2.emit("desktop", "event", {kind: "settings", settings: desktop({keep_awake_gpu: false})})
        answer(core2, isTool("desktop.get"), ok(desktop({keep_awake_gpu: false})))
        tryVerify(() => shows(panel2.status, "Keep-awake is off"), 5000, texts(panel2.status).join(" | "))
    }

    function test_start_times_are_shown() { // spec: APP-136
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        verify(shows(panel.status, "This start: not measured yet"), texts(panel.status).join(" | "))
        core.startTimes = {firstFrameMs: 377.4, interactiveMs: 1414.2}
        tryVerify(() => shows(panel.status, "This start: first frame in 377 ms, interactive in 1,414 ms"), 5000, texts(panel.status).join(" | "))
    }

    function test_a_core_that_didnt_prove_its_pipe_is_warned_of() { // spec: ARCH-027
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        verify(!shows(panel.status, "didn't prove"), texts(panel.status).join(" | "))
        const warning = "The LILITH core (pid 4242) didn't prove that it holds its pipe; LILITH carries on with it."
        core.proofWarning = warning
        tryVerify(() => shows(panel.status, warning), 5000, texts(panel.status).join(" | "))
        core.proofWarning = ""
        tryVerify(() => !shows(panel.status, "didn't prove"), 5000, texts(panel.status).join(" | "))
    }

    // The status card's backup line.
    function backupLine(panel) {
        return find(panel.status, i => i.objectName === "backupLine")
    }

    function test_backup_status_line_and_the_backups_panel_empty_state() { // spec: APP-133, APP-134
        const line = "No backups yet: your work exists only on this disk"
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core)
        tryVerify(() => shows(panel.status, line), 5000, texts(panel.status).join(" | "))
        verify(!shows(panel.status, "later version of LILITH"), "plan 4a's placeholder is gone")
        compare(backupLine(panel).tone, "warning")
        compare(texts(panel).filter(t => t === line).length, 1, "once in the whole panel")
        const open = button(panel.status, "Open Backups")
        verify(open, "the status line's button")
        open.click()
        compare(shell.opened, [{id: "backups", method: "", arg: "", focus: true}])

        // The Backups panel reads the core's own status line too (Appendix L; tst_backups has the rest).
        const host = createTemporaryObject(backupsComponent, tc, {core: core})
        answer(core, isTool("backup.status"), Shapes.backupStatus("none", line))
        tryVerify(() => shows(host.panel, line), 5000, texts(host.panel).join(" | "))
        compare(host.panel.Accessible.name, "Backups")
        compare(walk.report(host.panel), [])
    }

    // Each state's line as the core words it, read again on each `backup_changed`; `none`,
    // `warning` and `failed` in the warning tone.
    function test_the_backup_status_line_follows_each_state() { // spec: APP-134, OPS-085
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        tryVerify(() => shows(panel.status, "No backups yet: your work exists only on this disk"), 5000)
        const blue = Shapes.backupDestination("dst_aaaaaaaa", "Blue")
        for (const [state, line, warns] of [
                 ["ok", "Backed up 3 days ago", false],
                 ["running", "Backing up… 42%", false],
                 ["warning", "Not backed up for 9 days", true],
                 ["warning", "Backup drive not seen for 7 days", true],
                 ["failed", "Last backup failed: open the Backups panel to see why", true],
                 ["ok", "Backed up just now", false],
                 ["none", "No backups yet: your work exists only on this disk", true]]) {
            const reads = callsOf(core, "backup.status").length
            core.emit("backups", "event", Shapes.backupChanged(state, line, state === "none" ? null : "dst_aaaaaaaa"))
            tryVerify(() => callsOf(core, "backup.status").length === reads + 1, 5000, "an event reads again: " + line)
            answer(core, isTool("backup.status"), Shapes.backupStatus(state, line, state === "none" ? [] : [blue],
                   state === "running" ? {destination: "dst_aaaaaaaa", phase: "backup", percent: 42} : null))
            tryCompare(backupLine(panel), "text", line, 5000)
            compare(backupLine(panel).tone, warns ? "warning" : "", line)
            verify(Qt.colorEqual(backupLine(panel).color, warns ? Theme.warning : Theme.text), line)
        }
        // An integrity finding on the topic isn't a change of the line.
        const reads = callsOf(core, "backup.status").length
        core.emit("backups", "event", {kind: "integrity_mismatch", code: "integrity.mismatch", mismatch: "missing",
                                       at: "2026-12-19T10:00:00Z"})
        wait(1200)
        compare(callsOf(core, "backup.status").length, reads)
    }

    // --- The integrity pass ---------------------------------------------------------------------

    function integrityLine(panel) {
        return find(panel.status, i => i.objectName === "integrityLine")
    }

    // The line is the first that applies: mismatches (a warning), the last full check's local date,
    // the round's percent, else not checked yet; the online-only files skipped get a line of their own,
    // and so do the online-only records whose files weren't checked.
    function test_the_integrity_line_in_each_state() { // spec: OPS-109
        for (const [given, line, warns] of [
                 [integrity(), "Integrity: not checked yet", false],
                 [integrity({cursor_percent: 40}), "Integrity: checking, 40% of this round done", false],
                 [integrity({cursor_percent: 100, last_full: "2026-12-19T12:00:00Z"}),
                  "Integrity: everything matches its record (checked 19 December 2026)", false],
                 [integrity({last_full: "2026-12-19T12:00:00Z", findings_total: 1, findings: [
                      {ref: null, path: "<local>/state.db", kind: "database", found_at: "2026-12-19T12:00:00Z"}]}),
                  "Integrity: 1 mismatch found", true],
                 [integrity({findings_total: 2, findings: [
                      {ref: null, path: "<local>/state.db", kind: "database", found_at: "2026-12-19T12:00:00Z"},
                      {ref: null, path: "<workspace-local>/state.db", kind: "database", found_at: "2026-12-19T12:00:00Z"}]}),
                  "Integrity: 2 mismatches found", true],
                 [failed({code: "state.unavailable", message: "The suite's state database can't be read: locked"}),
                  "The suite's state database can't be read: locked", true],
                 [failed({code: "core.unreachable", message: ""}), "The core didn't answer.", true]]) {
            answered = {}
            const panel = makePanel(makeCore())
            load(panel.core, {"integrity.status": given.status ? given : ok(given)})
            tryCompare(integrityLine(panel), "text", line, 5000)
            compare(integrityLine(panel).tone, warns ? "warning" : "", line)
        }
        for (const [skipped, line] of [[1, "1 online-only file wasn't checked"], [3, "3 online-only files weren't checked"]]) {
            answered = {}
            const panel = makePanel(makeCore())
            load(panel.core, {"integrity.status": ok(integrity({skipped: skipped}))})
            tryVerify(() => shows(panel.status, line), 5000, texts(panel.status).join(" | "))
        }
        for (const [manifests, line] of [[1, "1 asset's record is online-only, so its files weren't checked"],
                                         [2, "2 assets' records are online-only, so their files weren't checked"]]) {
            answered = {}
            const panel = makePanel(makeCore())
            load(panel.core, {"integrity.status": ok(integrity({skipped_manifests: manifests}))})
            tryVerify(() => shows(panel.status, line), 5000, texts(panel.status).join(" | "))
        }
    }

    // The line names the oldest of the databases' last whole checks, or says not every database has
    // had one yet; a database not checked whole for 14 days gets a quiet note with "Check now", which
    // starts `integrity.run` and stays disabled until its job ends; none otherwise.
    function test_an_overdue_database_gets_a_note_and_check_now() { // spec: OPS-109
        const fresh = [{role: "workspace state", last_checked: "2026-12-18T12:00:00Z", overdue: false},
                       {role: "suite state", last_checked: "2026-12-10T12:00:00Z", overdue: false}]
        answered = {}
        let panel = makePanel(makeCore())
        load(panel.core, {"integrity.status": ok(integrity({cursor_percent: 100, last_full: "2026-12-19T12:00:00Z",
                                                            databases: fresh}))})
        tryCompare(integrityLine(panel), "text",
                   "Integrity: everything matches its record (checked 19 December 2026; "
                   + "databases fully checked 10 December 2026)", 5000)
        verify(!shows(panel.status, "hasn't been fully checked"), texts(panel.status).join(" | "))
        verify(!button(panel.status, "Check now"), "no button while nothing is overdue")

        // One never checked whole: the line says so rather than name the other's date.
        const unchecked = [{role: "workspace state", last_checked: "2026-12-18T12:00:00Z", overdue: false},
                           {role: "suite state", last_checked: null, overdue: false}]
        answered = {}
        panel = makePanel(makeCore())
        load(panel.core, {"integrity.status": ok(integrity({cursor_percent: 100, last_full: "2026-12-19T12:00:00Z",
                                                            databases: unchecked}))})
        tryCompare(integrityLine(panel), "text",
                   "Integrity: everything matches its record (checked 19 December 2026; "
                   + "not every database fully checked yet)", 5000)

        answered = {}
        const core = makeCore()
        panel = makePanel(core)
        const overdue = [{role: "workspace state", last_checked: "2026-12-18T12:00:00Z", overdue: false},
                         {role: "suite state", last_checked: null, overdue: true}]
        load(core, {"integrity.status": ok(integrity({cursor_percent: 30, databases: overdue}))})
        tryCompare(integrityLine(panel), "text",
                   "Integrity: checking, 30% of this round done (not every database fully checked yet)", 5000)
        tryVerify(() => shows(panel.status, "The suite's state database hasn't been fully checked for 14 days; "
                                            + "LILITH checks it when the PC is quiet."), 5000,
                  texts(panel.status).join(" | "))
        verify(!shows(panel.status, "This workspace's state database hasn't"))
        const check = button(panel.status, "Check now")
        verify(check, "Check now")
        check.click()
        const call = nextCall(core, isTool("integrity.run"))
        compare(call.args, {})
        verify(!button(panel.status, "Check now").enabled, "one at a time")
        answered[call.id] = true
        const job = "j_0000000000000001"
        verify(core.respond(call.id, ok({job: {job_id: job, status: "queued"}})))
        // The job is followed: "Check now" waits while it runs.
        tryVerify(() => core.subscribed.indexOf("job:" + job) >= 0, 5000, "the job is followed")
        answer(core, isTool("integrity.status"), ok(integrity({cursor_percent: 30, databases: overdue})))
        core.emit("job:" + job, "event", Shapes.jobStatusEvent({job_id: job, status: "running"}))
        wait(50)
        verify(!button(panel.status, "Check now").enabled, "disabled while its job runs")
        // Its end reads the line again and frees the button.
        const reads = callsOf(core, "integrity.status").length
        core.emit("job:" + job, "event", Shapes.jobStatusEvent({job_id: job, status: "succeeded"}))
        tryVerify(() => button(panel.status, "Check now").enabled, 5000)
        compare(core.subscriberCount("job:" + job), 0, "the job is no longer followed")
        tryVerify(() => callsOf(core, "integrity.status").length === reads + 1, 5000, "read again at the end")
        answer(core, isTool("integrity.status"), ok(integrity({cursor_percent: 100, last_full: "2026-12-20T12:00:00Z",
                                                                databases: fresh})))
        tryCompare(integrityLine(panel), "text",
                   "Integrity: everything matches its record (checked 20 December 2026; "
                   + "databases fully checked 10 December 2026)", 5000)

        // A job that fails says why, and frees the button.
        answered = {}
        const failing = makeCore()
        panel = makePanel(failing)
        load(failing, {"integrity.status": ok(integrity({cursor_percent: 30, databases: overdue}))})
        tryVerify(() => button(panel.status, "Check now"), 5000)
        button(panel.status, "Check now").click()
        const again = nextCall(failing, isTool("integrity.run"))
        answered[again.id] = true
        const other = "j_0000000000000002"
        verify(failing.respond(again.id, ok({job: {job_id: other, status: "queued"}})))
        tryVerify(() => failing.subscribed.indexOf("job:" + other) >= 0, 5000)
        failing.emit("job:" + other, "event", Shapes.jobStatusEvent({job_id: other, status: "failed",
            error: {code: "state.unavailable", message: "The suite's state database can't be read: locked"}}))
        tryVerify(() => button(panel.status, "Check now").enabled, 5000)
        tryVerify(() => shows(panel.status, "The suite's state database can't be read: locked"), 5000,
                  texts(panel.status).join(" | "))
    }

    // Each finding in words with "Restore from backup", which opens Restore with its file, or the
    // whole workspace for a database; past 100, "and <n> more"; each `integrity_mismatch` reads again.
    function test_the_findings_and_their_restore() { // spec: OPS-109, OPS-087
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        const lamp = "projects/sketchbook/assets/prop_signal_lamp/v1.0.0/"
        const at = "2026-12-19T12:00:00Z"
        const ref = "lil://0123456789abcdef/sketchbook/prop_signal_lamp@1.0.0"
        load(core, {"integrity.status": ok(integrity({findings_total: 104, findings_cut: true, findings: [
            {ref: ref, path: lamp + "signal_lamp_a.png", kind: "missing", found_at: at},
            {ref: ref, path: lamp + "notes.txt", kind: "changed", found_at: at},
            {ref: ref, path: lamp + "signal_lamp_b.png", kind: "damaged", found_at: at},
            {ref: null, path: "<workspace-local>/state.db", kind: "database", found_at: at}]}))})
        tryCompare(integrityLine(panel), "text", "Integrity: 104 mismatches found", 5000)
        for (const line of ["Missing: " + lamp + "signal_lamp_a.png", "Changed since it was sealed: " + lamp + "notes.txt",
                            "Damaged: " + lamp + "signal_lamp_b.png", "Failed its check: this workspace's state database",
                            "and 100 more"])
            verify(shows(panel.status, line), line + ": " + texts(panel.status).join(" | "))
        const rows = find(panel.status, i => i.objectName === "integrityFindings")
        compare(rows.count, 4)
        compare(texts(panel).filter(t => t === "Integrity: 104 mismatches found").length, 1, "once in the whole panel")
        // No row can be put away: only the pass takes a mismatch off the list.
        for (const label of ["Mark as fixed", "Dismiss", "Snooze"])
            verify(!button(rows.itemAt(2), label), label)
        button(rows.itemAt(1), "Restore from backup").click()
        compare(shell.opened, [{id: "backups", method: "showRestore", arg: {kind: "file", path: lamp + "notes.txt"}, focus: true}])
        button(rows.itemAt(3), "Restore from backup").click()
        compare(shell.opened[1], {id: "backups", method: "showRestore", arg: {kind: "workspace"}, focus: true})
        // A new finding reads the list again; a backup's change doesn't.
        const reads = callsOf(core, "integrity.status").length
        core.emit("backups", "event", {kind: "integrity_mismatch", code: "integrity.mismatch", mismatch: "missing", at: at})
        tryVerify(() => callsOf(core, "integrity.status").length === reads + 1, 5000, "the event reads again")
        answer(core, isTool("integrity.status"), ok(integrity({cursor_percent: 100, last_full: at})))
        tryCompare(integrityLine(panel), "text", "Integrity: everything matches its record (checked 19 December 2026)", 5000)
        compare(rows.count, 0)
        verify(!shows(panel.status, "and 100 more"))
        core.emit("backups", "event", Shapes.backupChanged("ok", "Backed up just now"))
        answer(core, isTool("backup.status"), Shapes.backupStatus("ok", "Backed up just now"))
        wait(300)
        compare(callsOf(core, "integrity.status").length, reads + 1)
        // A hostile path is plain text.
        core.emit("backups", "event", {kind: "integrity_mismatch", code: "integrity.mismatch", mismatch: "missing", at: at})
        answer(core, isTool("integrity.status"), ok(integrity({findings_total: 1, findings: [
            {ref: ref, path: "<b>bold</b>.png", kind: "missing", found_at: at}]})))
        tryVerify(() => shows(panel.status, "Missing: <b>bold</b>.png"), 5000, texts(panel.status).join(" | "))
        compare(walk.report(panel.status), [])
    }

    // A read that fails says so in a short line in the warning tone: the core's message,
    // "The core didn't answer." with none, and an old core with no backup tools that it is too old.
    function test_the_backup_status_line_when_the_read_fails() { // spec: APP-134
        const cases = [
            [Shapes.refusal("backup.tool", "The backup tool failed: it stopped."), "The backup tool failed: it stopped."],
            [failed({code: "core.unreachable", message: ""}), "The core didn't answer."],
            [failed({code: "tool.unknown", message: "There is no tool called \"backup.status\"."}),
             "This LILITH core is too old for backups. Update LILITH."]]
        for (const [error, line] of cases) {
            // A new core numbers its calls from the start again.
            answered = {}
            const failing = makePanel(makeCore())
            load(failing.core, {"backup.status": error})
            tryCompare(backupLine(failing), "text", line, 5000)
            compare(backupLine(failing).tone, "warning", line)
            verify(button(failing.status, "Open Backups"), "the button stays")
        }
        // A later failure leaves the last line read.
        answered = {}
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"backup.status": Shapes.backupStatus("ok", "Backed up 2 hours ago")})
        tryCompare(backupLine(panel), "text", "Backed up 2 hours ago", 5000)
        core.emit("backups", "event", Shapes.backupChanged("ok", "Backed up 2 hours ago"))
        answer(core, isTool("backup.status"), failed({code: "core.unreachable", message: "Not connected."}))
        tryVerify(() => panel.status.backupRead.error !== null, 5000, "the read failed")
        compare(backupLine(panel).text, "Backed up 2 hours ago")
        compare(backupLine(panel).tone, "", "the tone of the last line read")
    }

    // While shown, the line is read again on the hour (here shortened), so its age moves on; hidden,
    // nothing is read.
    function test_the_backup_status_line_is_read_again_while_shown() { // spec: APP-134, OPS-085
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"backup.status": Shapes.backupStatus("ok", "Backed up 6 days ago")})
        tryCompare(backupLine(panel), "text", "Backed up 6 days ago", 5000)
        panel.status.backupRefreshMs = 300
        answer(core, isTool("backup.status"), Shapes.backupStatus("warning", "Not backed up for 7 days"))
        tryCompare(backupLine(panel), "text", "Not backed up for 7 days", 5000)
        compare(backupLine(panel).tone, "warning")
        panel.visible = false
        tryVerify(() => !panel.shown, 5000)
        verify(!panel.status.backupRefresh.running, "the timer stops while hidden")
        const reads = callsOf(core, "backup.status").length
        wait(700)
        compare(callsOf(core, "backup.status").length, reads, "nothing is read while hidden")
    }

    // While a backup runs, the line is read again every few seconds (here shortened) for its percent,
    // which no event carries; the run's end reads the final line, and then nothing more is read.
    function test_a_running_backups_percent_moves_on() { // spec: APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        tryVerify(() => shows(panel.status, "No backups yet"), 5000)
        panel.status.backupRunningRefreshMs = 300
        verify(!panel.status.backupRunningRefresh.running, "no backup runs")
        const blue = Shapes.backupDestination("dst_aaaaaaaa", "Blue")
        const running = n => Shapes.backupStatus("running", "Backing up… " + n + "%", [blue],
                                                 {destination: "dst_aaaaaaaa", phase: "backup", percent: n})
        core.emit("backups", "event", Shapes.backupChanged("running", "Backing up…", "dst_aaaaaaaa", "staging",
                                                           "job_000000000001"))
        answer(core, isTool("backup.status"), running(7))
        tryCompare(backupLine(panel), "text", "Backing up… 7%", 5000)
        verify(panel.status.backupRunningRefresh.running, "it runs while the backup does")
        // No event comes: the timer reads it again.
        answer(core, isTool("backup.status"), running(42))
        tryCompare(backupLine(panel), "text", "Backing up… 42%", 5000)
        // The run's end: its event reads the final line (and a read that was out ends the same way).
        const done = Shapes.backupStatus("ok", "Backed up just now", [blue])
        const answerAll = () => {
            for (const c of core.calls.filter(c => c.name === "backup.status" && !answered[c.id])) {
                answered[c.id] = true
                core.respond(c.id, done)
            }
        }
        core.emit("backups", "event", Shapes.backupChanged("ok", "Backed up just now"))
        tryVerify(() => {
            answerAll()
            return backupLine(panel).text === "Backed up just now" && !panel.status.backupRunningRefresh.running
        }, 5000, "the final line, and the timer stops")
        // A read asked for while it ran may still come once its one-second gate opens: settled when
        // none is out, none is due and the gate is shut. After that, none.
        tryVerify(() => {
            answerAll()
            const r = panel.status.backupRead
            return !r._reading && !r._due && !r._gate.running
        }, 5000, "the reads settle")
        const reads = callsOf(core, "backup.status").length
        wait(1000)
        compare(callsOf(core, "backup.status").length, reads, "nothing is read once no backup runs")
        compare(backupLine(panel).text, "Backed up just now")
    }

    function test_open_backups_opens_the_closed_panel_in_the_shell() { // spec: APP-008, APP-133
        const core = makeCore()
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        const dock = shell.docks.diagnostics
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000, "the docks are laid out")
        tryVerify(() => dock.content && dock.content.core === core, 5000)
        // The Default layout closes every open dock as it is applied: open Backups after it.
        tryVerify(() => shell.layoutSettled, 5000, "the layout is settled")
        verify(dock.content.Accessible.name === "Diagnostics")
        compare(dock.content.shell, shell, "the shell reaches the panel")
        verify(!shell.docks.backups.isOpen, "Backups stays closed in the Default layout")
        verify(shell.docks.backups.content.Accessible.name === "Backups")
        dock.content.status.openBackups()
        tryVerify(() => shell.docks.backups.isOpen, 5000)
        // Shown, it reads the backup status through the shell's core.
        tryVerify(() => shell.docks.backups.content.shown, 5000, shell.docks.backups.onScreenTerms())
        // The Diagnostics panel may read it too: every read is answered until the Backups panel shows it.
        tryVerify(() => {
            for (const c of core.calls.filter(c => c.name === "backup.status" && !answered[c.id])) {
                answered[c.id] = true
                core.respond(c.id, Shapes.backupStatus("ok", "Backed up 2 hours ago"))
            }
            return shows(shell.docks.backups.content, "Backed up 2 hours ago")
        }, 5000, "it reads the status")
        tryVerify(() => shows(shell.docks.backups.content, "Add a backup drive"), 5000, "its buttons")
    }

    // --- Reads ----------------------------------------------------------------------------------

    function test_reads_follow_the_session() { // spec: ARCH-100, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        for (const topic of ["engines", "diagnostics", "desktop", "telemetry", "jobs", "backups"])
            verify(core.subscriberCount(topic) >= 1, topic)
        const reads = name => callsOf(core, name).length
        const before = reads("engines.status")
        // Never on `ready`.
        core.connection = "reconnecting"
        core.connection = "ready"
        wait(50)
        compare(reads("engines.status"), before)
        // On `resync_required` and on a snapshot.
        core.emit("engines", "resync_required", null)
        answer(core, isTool("engines.status"), ok({engines: [comfy()]}))
        compare(reads("engines.status"), before + 1)
        wait(1100)
        core.emit("engines", "snapshot", {engines: [comfy()]})
        answer(core, isTool("engines.status"), ok({engines: [comfy()]}))
        compare(reads("engines.status"), before + 2)
        const recent = reads("diagnostics.recent")
        core.emit("diagnostics", "resync_required", null)
        compare(reads("diagnostics.recent"), recent + 1)
        // A reload of a card's first tool reads the tool beside it too: neither keeps the old answer.
        const open = name => core.calls.filter(c => c.name === name && !answered[c.id])
        // The reloads above read it already, each as the gate let it: answer those until none is left.
        for (let turn = 0; turn < 3; ++turn) {
            wait(1100)
            for (const c of open("engines.environment")) {
                answered[c.id] = true
                core.respond(c.id, ok({captures: [], changes: []}))
            }
        }
        compare(open("engines.environment"), [], "no read open")
        const environments = reads("engines.environment")
        core.emit("engines", "resync_required", null)
        answer(core, isTool("engines.status"), ok({engines: [comfy()]}))
        tryVerify(() => reads("engines.environment") === environments + 1, 5000, "the environment reads again")
        const queued = () => core.calls.filter(c => c.name === "jobs.list" && c.args.status === "queued").length
        const lists = queued()
        core.emit("jobs", "resync_required", null)
        tryVerify(() => queued() === lists + 1, 5000, "the queued list reads again")
    }

    // The top bar follows `telemetry` at a sample a second: 17 minutes of them, and more, must leave
    // what came before Diagnostics was opened in the shell's log.
    function test_the_shells_log_keeps_the_events_from_before_the_panel_opened() { // spec: APP-134
        const core = makeCore()
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        core.emit("diagnostics", "event", {kind: "error", code: "store.io", tool: "asset.get", at: "2026-10-30T10:00:00.000Z"})
        core.emit("engines", "event", {kind: "status", engine: comfy()})
        const kept = shell.eventLog.rowCount()
        for (let i = 0; i < 1100; ++i)
            core.emit("telemetry", "event", {kind: "sample", snapshot: snapshot()})
        compare(shell.eventLog.rowCount(), kept, "no sample takes a row")
        const texts = []
        for (let i = 0; i < kept; ++i)
            texts.push(shell.eventLog.get(i).text)
        verify(texts.some(t => t.indexOf("store.io") >= 0), "the error is there")
        // A sample's own alert is an event of its own, and stays.
        core.emit("telemetry", "event", {kind: "alert", alert: {id: "gpu_temperature", kind: "temperature", value: 88, since: "2026-10-30T10:00:05.000Z"}})
        compare(shell.eventLog.rowCount(), kept + 1)
        // Opened now, the panel shows them.
        const dock = shell.docks.diagnostics
        dock.setAsCurrentTab()
        const panel = dock.content
        tryVerify(() => panel.visible && panel.log.view.count === kept + 1, 5000, "the panel shows the shell's rows")
    }

    function test_a_panel_behind_a_tab_reads_nothing() { // spec: ARCH-121, APP-136
        const core = makeCore()
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        const dock = shell.docks.diagnostics
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        const panel = dock.content
        verify(!panel.visible, "a tab behind")
        wait(200)
        const own = ["diagnostics.recent", "desktop.get", "models.report", "engines.environment"]
        // The panel's own: the top bar reads `desktop.get` too, never fresh.
        const panelCalls = name => callsOf(core, name).filter(c => name !== "desktop.get" || c.args.fresh === true)
        for (const name of own)
            compare(panelCalls(name), [], name + " isn't read behind a tab")
        // The shell's log follows every topic, whatever is shown, and it is the panel's.
        compare(core.subscriberCount("*"), 1)
        verify(shell.docks.diagnostics.content.eventLog === shell.eventLog, "the panel shows the shell's log")
        compare(panel.log.model, shell.eventLog)
        // A job's change behind the tab costs no read of its own.
        const lists = callsOf(core, "jobs.list").filter(c => c.args.limit === 100 && c.args.status === "queued").length
        // First shown, it reads.
        dock.setAsCurrentTab()
        tryVerify(() => panel.visible && panel.width > 0, 5000)
        for (const name of own.slice(0, 2))
            tryVerify(() => panelCalls(name).length === 1, 5000, name)
        compare(callsOf(core, "jobs.list").filter(c => c.args.limit === 100 && c.args.status === "queued").length, lists + 1)
        // And behind a tab again it follows no more, but for the log.
        shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !panel.visible, 5000)
        tryVerify(() => !panel.shown, 5000)
        const reads = callsOf(core, "diagnostics.recent").length
        core.emit("diagnostics", "event", {kind: "error", code: "x", at: "2026-10-30T10:00:00Z"})
        wait(1100)
        compare(callsOf(core, "diagnostics.recent").length, reads)
        shell.destroy()
        wait(100)
    }

    // The first visible item under `item` whose accessible name starts with `prefix`, as
    // UI Automation finds it, or null.
    function namedStarting(item, prefix) {
        if (!item || !item.visible)
            return null
        if (item.Accessible && String(item.Accessible.name || "").startsWith(prefix))
            return item
        for (let n = 0; n < item.children.length; ++n) {
            const found = namedStarting(item.children[n], prefix)
            if (found)
                return found
        }
        return null
    }

    // The Sandbox runner's check of the panel in the real app (tools/sandbox/diagnostics-check.ps1,
    // Open-DiagnosticsPanel), offscreen: Diagnostics brought in front through its dock tab reads
    // `desktop.get` only then, and its keep-awake line is there by its accessible name, "Keep-awake
    // is …", or "This PC doesn't let LILITH …" where this PC can't hold it.
    function test_the_keep_awake_line_is_named_once_diagnostics_is_opened() { // spec: ARCH-127, ARCH-121
        for (const available of [true, false]) {
            answered = {}
            const core = makeCore()
            const shell = createTemporaryObject(shellComponent, tc, {core: core})
            shell.visible = true
            tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
            const dock = shell.docks.diagnostics
            const panel = dock.content
            verify(!panel.visible, "a tab behind")
            const fresh = c => c.name === "desktop.get" && c.args.fresh === true
            compare(core.calls.filter(fresh), [], "not read behind a tab")
            verify(namedStarting(shell.contentItem, "Keep-awake is ") === null, "no line behind a tab")

            dock.setAsCurrentTab()
            tryVerify(() => panel.visible && panel.width > 0, 5000)
            answer(core, fresh, ok(desktop({keep_awake_available: available})))
            const prefix = available ? "Keep-awake is " : "This PC doesn't let LILITH"
            tryVerify(() => namedStarting(shell.contentItem, prefix) !== null, 5000,
                      "the keep-awake line: " + texts(panel.status).join(" | "))
            const line = namedStarting(shell.contentItem, prefix)
            compare(line.Accessible.name, line.text, "named as it reads")
            shell.destroy()
            wait(100)
        }
    }

    function test_shown_again_it_reads_afresh() { // spec: APP-146, CORE-164
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"desktop.get": ok(desktop({notification_path: {toasts: "ready", shortcut: "missing", handlers: "ok"}}))})
        tryVerify(() => shows(panel.notifications, "The Start-menu shortcut is missing"), 5000)
        compare(callsOf(core, "desktop.get")[0].args.fresh, true, "never the 10 s cache")
        wait(2100)
        // You run lil doctor, and come back.
        panel.visible = false
        tryVerify(() => !panel.shown, 5000)
        panel.visible = true
        const call = answer(core, isTool("desktop.get"), ok(desktop()))
        compare(call.args.fresh, true)
        tryVerify(() => shows(panel.notifications, NotificationText.reachable), 5000, texts(panel.notifications).join(" | "))
        for (const name of ["models.report", "engines.environment", "engines.status", "diagnostics.recent", "telemetry.snapshot"])
            answer(core, isTool(name), ok(name === "models.report" ? report() : name === "engines.environment" ? {captures: [], changes: []}
                                          : name === "engines.status" ? {engines: [comfy()]} : name === "diagnostics.recent" ? {errors: []} : snapshot()))
        // Back and forth: at most once in 2 s, the last answer still fresh at the end.
        const reads = callsOf(core, "desktop.get").length
        panel.visible = false
        tryVerify(() => !panel.shown, 5000)
        panel.visible = true
        wait(100)
        compare(callsOf(core, "desktop.get").length, reads, "within 2 s of the last read")
        tryVerify(() => callsOf(core, "desktop.get").length === reads + 1, 5000, "the read held back")
    }

    function test_a_short_flicker_of_the_panel_reads_nothing() { // spec: ARCH-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        wait(2100)
        const calls = core.calls.length
        panel.visible = false
        wait(20)
        panel.visible = true
        wait(800)
        compare(core.calls.length, calls)
        verify(panel.shown)
    }

    function test_a_first_read_open_when_ready_comes_is_retried() { // spec: APP-033
        const core = makeCore()
        core.connection = "connecting"
        const panel = makePanel(core)
        const open = nextCall(core, isTool("engines.environment"))
        core.connection = "ready"
        answered[open.id] = true
        core.respond(open.id, failed({code: "core.unreachable", message: "Not connected."}))
        answer(core, isTool("engines.environment"), ok({captures: [capture("2026-10-30T10:00:00Z")], changes: []}))
        tryVerify(() => shows(panel.engines, "Engine environment recorded"), 5000, texts(panel.engines).join(" | "))
    }

    function test_a_re_read_keeps_the_focus_on_a_rows_button() { // spec: APP-156
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        const row = (count, message) => ({code: "comfyui.out_of_memory", count: count, first_at: "2026-10-30T09:00:00Z", last_at: "2026-10-30T10:00:00Z",
                                          last_message: message, last_tool: "comfy.prompt", last_job_id: "j_0123"})
        load(core, {"diagnostics.recent": ok({errors: [row(2, "First.")]})})
        tryVerify(() => button(panel.errors, "Show the job") !== null, 5000)
        const show = button(panel.errors, "Show the job")
        show.forceActiveFocus(Qt.TabFocusReason)
        verify(show.activeFocus)
        core.emit("diagnostics", "event", {kind: "error", code: "comfyui.out_of_memory", at: "2026-10-30T10:00:00Z"})
        answer(core, isTool("diagnostics.recent"), ok({errors: [{code: "new.one", count: 1, first_at: "2026-10-30T10:00:00Z", last_at: "2026-10-30T10:00:00Z", last_message: "New."}, row(3, "Second.")]}))
        tryVerify(() => shows(panel.errors, "Second."), 5000, texts(panel.errors).join(" | "))
        verify(shows(panel.errors, "3 times"))
        verify(button(panel.errors, "Show the job") === show, "the same button")
        verify(show.activeFocus, "the focus stays on it")
        compare(panel.errors.rowsModel.count, 2)
    }

    function test_cards_recover_when_the_core_comes_back() { // spec: APP-033
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        tryVerify(() => shows(panel.queue, "0 running, 0 queued"), 5000)
        wait(1100)
        // The reads a reload starts fail: the core has gone.
        core.connection = "reconnecting"
        const away = failed({code: "core.unreachable", message: "The core isn't there."})
        core.emit("jobs", "resync_required", null)
        answer(core, c => c.name === "jobs.list" && c.args.status === "running", away)
        answer(core, c => c.name === "jobs.list" && c.args.status === "queued", away)
        core.emit("engines", "resync_required", null)
        answer(core, isTool("engines.status"), away)
        answer(core, isTool("engines.environment"), away)
        tryVerify(() => shows(panel.queue, "The core isn't there."), 5000, texts(panel.queue).join(" | "))
        tryVerify(() => shows(panel.engines, "The core isn't there."), 5000, texts(panel.engines).join(" | "))
        // It is back, with no reload mark of its own (the same core, its cursor kept).
        core.connection = "ready"
        answer(core, c => c.name === "jobs.list" && c.args.status === "running", ok({jobs: [{job_id: "j_1", status: "running"}], next_cursor: null, lanes: []}))
        answer(core, c => c.name === "jobs.list" && c.args.status === "queued", ok({jobs: [], next_cursor: null, lanes: []}))
        answer(core, isTool("engines.status"), ok({engines: [comfy()]}))
        answer(core, isTool("engines.environment"), ok({captures: [], changes: []}))
        tryVerify(() => shows(panel.queue, "1 running, 0 queued"), 5000, texts(panel.queue).join(" | "))
        verify(!shows(panel.queue, "The core isn't there."), texts(panel.queue).join(" | "))
        tryVerify(() => !shows(panel.engines, "The core isn't there."), 5000, texts(panel.engines).join(" | "))
    }

    function test_a_first_read_that_failed_reads_again_when_ready() { // spec: APP-033
        const core = makeCore()
        core.connection = "connecting"
        const panel = makePanel(core)
        load(core, {"engines.status": failed({code: "core.unreachable", message: "The core isn't there."})})
        tryVerify(() => shows(panel.engines, "The core isn't there."), 5000, texts(panel.engines).join(" | "))
        core.connection = "ready"
        answer(core, isTool("engines.status"), ok({engines: [comfy()]}))
        tryVerify(() => shows(panel.engines, "ComfyUI 0.42.1 · owned · ready"), 5000)
        verify(!shows(panel.engines, "The core isn't there."))
    }

    function test_outside_text_is_plain_and_cut() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const hostile = "<img src=\"http://127.0.0.1:9/x\"><b>x</b>" + "y".repeat(5000)
        load(core, {
            "engines.status": ok({engines: [comfy({version: hostile, url: hostile})]}),
            "engines.environment": ok({captures: [{captured: hostile}], changes: [{what: "node", name: hostile, to: hostile, change: "added"}]}),
            "diagnostics.recent": ok({errors: [{code: hostile, count: 1, first_at: hostile, last_at: hostile, last_message: hostile, last_tool: hostile, last_job_id: hostile}]}),
            "models.report": ok(report({root: hostile, models: [{path: hostile, size: 1, sha256: null, family: hostile, states: [hostile], untrusted: true}], missing: [{model_id: hostile, model_name: hostile, sha256: hostile}]})),
            "telemetry.snapshot": ok(snapshot({gpu: Object.assign(snapshot().gpu, {name: hostile, driver: hostile})}))
        })
        core.emit(hostile, "event", {text: hostile})
        tryVerify(() => panel.models.view.itemAtIndex(0) !== null && panel.errors.rows.length === 1, 5000)
        wait(100)
        const checked = []
        const walkItem = i => {
            if (typeof i.text === "string" && typeof i.lineCount === "number") {
                checked.push(i.text)
                compare(i.textFormat, Text.PlainText, "plain text: " + i.text.slice(0, 80))
                verify(i.text.length <= 1200, "cut: " + i.text.length + ": " + i.text.slice(0, 80))
            }
            for (let n = 0; n < i.children.length; ++n)
                walkItem(i.children[n])
        }
        walkItem(panel)
        verify(checked.some(t => t.indexOf("<img src=") >= 0), "the markup reached a Text as text")
        compare(TestFiles.networkRequests(), 0, "and loaded nothing")
    }

    function test_providers_and_claude_code_say_when_they_come() { // spec: QA-083
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        // What plan 4a delivers of QA-083, each on the panel...
        tryVerify(() => shows(panel.engines, "ComfyUI 0.42.1 · owned · ready"), 5000)
        verify(shows(panel.versions, "Core 0.0.0+fakecore"))
        verify(shows(panel.errors, "No errors"))
        verify(shows(panel.telemetry, "Test GPU"))
        verify(shows(panel.queue, "running"))
        verify(shows(panel.status, "No backups yet"))
        // ...and what it doesn't says so.
        verify(shows(panel.providers, "Provider health"), texts(panel.providers).join(" | "))
        verify(shows(panel.providers, "Claude Code"))
        verify(shows(panel.providers, "later version of LILITH"))
        compare(panel.providers.title, "Providers and Claude Code")
    }

    // --- Floating, and the gate -----------------------------------------------------------------

    // Set up publishes no event, so a card beside a floating Settings would go on saying "use Set up".
    function test_a_set_up_makes_the_card_read_again() { // spec: APP-146, APP-022
        const core = makeCore()
        const panel = makePanel(core)
        const setup = fakeSetupComponent.createObject(tc)
        panel.setup = setup
        load(core, {"desktop.get": ok(desktop({notification_path: {toasts: "ready", shortcut: "missing", handlers: "ok"}}))})
        tryVerify(() => shows(panel.notifications, "The Start-menu shortcut is missing"), 5000)
        wait(1100)
        const reads = callsOf(core, "desktop.get").length
        setup.finished("{}")
        tryVerify(() => callsOf(core, "desktop.get").length === reads + 1, 5000, "it reads again")
        answer(core, isTool("desktop.get"), ok(desktop()))
        tryVerify(() => shows(panel.notifications, NotificationText.reachable), 5000)
    }

    function test_float_and_redock_keeps_diagnostics_state() { // spec: ARCH-116
        const core = makeCore()
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        const dock = shell.docks.diagnostics
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000, "the docks are laid out")
        tryVerify(() => dock.content && dock.content.core === core, 5000)
        const panel = dock.content
        wait(50)
        dock.setAsCurrentTab()
        tryVerify(() => panel.visible && panel.width > 0, 5000, "the diagnostics tab is in front")
        // The other panels ask the same tools here, so the panel's state comes from an event.
        tryVerify(() => panel.shown, 5000)
        core.emit("engines", "event", {kind: "status", engine: comfy()})
        tryVerify(() => shows(panel.engines, "ComfyUI 0.42.1 · owned · ready"), 5000)
        core.emit("things", "event", {n: 1})
        const logged = panel.log.view.count
        verify(logged >= 1)
        panel.scroller.contentY = 40
        const calls = core.calls.length
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell, 5000,
                  "the panel floats in its own window")
        verify(dock.content === panel, "the same panel item")
        verify(shows(panel.engines, "ComfyUI 0.42.1 · owned · ready"))
        compare(panel.log.view.count, logged)
        dock.isFloating = false
        tryVerify(() => !dock.isFloating && panel.Window.window === shell, 5000, "docked again")
        wait(50)
        verify(dock.content === panel)
        verify(shows(panel.engines, "ComfyUI 0.42.1 · owned · ready"))
        compare(panel.log.view.count, logged)
        compare(core.calls.filter(c => ["engines.status", "diagnostics.recent", "models.report"].indexOf(c.name) >= 0
                                       && core.calls.indexOf(c) >= calls), [],
                "moving it reads nothing again")
    }

    function test_the_keyboard_reaches_what_is_scrolled_away() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"models.report": ok(report({models: Array.from({length: 40}, (x, n) => (
            {path: "m" + n + ".safetensors", size: 1, sha256: "a", family: "x", states: [], untrusted: true}))}))})
        tryVerify(() => panel.models.view.count === 40, 5000)
        panel.Window.window.height = 300
        // The status line and the findings make the figures taller than 800 px already: wait for the resize.
        tryVerify(() => panel.scroller.height < 300 && panel.scroller.contentHeight > panel.scroller.height, 5000)
        panel.scroller.contentY = 0
        panel.log.view.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.scroller.contentY > 0, 5000, "the event log scrolled into view")
    }

    function test_a11y_walk_passes() { // spec: APP-156
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core, {
            "diagnostics.recent": ok({errors: [{code: "a.b", count: 2, first_at: "2026-10-30T09:00:00Z", last_at: "2026-10-30T10:00:00Z",
                                                last_message: "It failed.", last_tool: "comfy.prompt", last_job_id: "j_1"}]}),
            "models.report": ok(report({models: [{path: "a.safetensors", size: 1, sha256: "a", family: "x", states: ["orphan"], untrusted: true}],
                                        missing: [{model_id: "m", sha256: "b"}]}))
        })
        core.emit("things", "event", {n: 1})
        tryVerify(() => panel.models.view.count === 2 && panel.errors.rows.length === 1 && panel.log.view.count >= 1, 5000)
        const dir = TestFiles.newDir("bundle-a11y")
        // The preview open, with a hit of its search: its own walk.
        const preview = previewed(core, panel, previewOf(dir))
        preview.searchField.text = "sample"
        preview.searchField.accepted()
        tryVerify(() => preview.hitList.count === 1, 5000)
        wait(100)
        compare(walk.report(preview), [])
        for (const view of [preview.fileList, preview.lineView, preview.hitList]) {
            compare(LilShim.accessibleOf(view).role, Accessible.List)
            verify(view.activeFocusOnTab)
            const row = view.itemAtIndex(0)
            verify(row, "a row")
            compare(LilShim.accessibleOf(row).role, Accessible.ListItem)
            verify(LilShim.accessibleOf(row).name !== "", "a row's name")
        }
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: true}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        wait(100)
        compare(walk.report(preview), [])
        preview.confirmSaveButton.click()
        answer(core, isTool("diagnostics.bundle_save"), ok({path: dir + "/picked.zip", bytes: 1, files: [], redactions: 0}))
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => panel.explorerButton.visible, 5000)
        wait(100)
        compare(walk.report(panel), [])
        verify(walk.interactiveCount(panel) >= 8,
               "the banner, export, Explorer, the figures, the lists and the buttons: " + walk.interactiveCount(panel))
        for (const view of [panel.models.view, panel.log.view]) {
            compare(LilShim.accessibleOf(view).role, Accessible.List)
            verify(view.activeFocusOnTab)
            const row = view.itemAtIndex(0)
            verify(row, "a row")
            compare(LilShim.accessibleOf(row).role, Accessible.ListItem)
            verify(LilShim.accessibleOf(row).name !== "", "a row's name")
        }
    }

    // --- The quiet panel: status line, findings, fixes, pages, suggested setup -----------------

    // Answers the panel's reads of Diagnostics' own: the findings, its health and the checks.
    function loadDiagnostics(core, findings, health, checks) {
        answer(core, isTool("diagnostics.findings"), ok({findings: findings || []}))
        answer(core, isTool("diagnostics.health"), ok(health || Shapes.diagnosticsHealth()))
        answer(core, isTool("diagnostics.checks"), ok({checks: checks || [Shapes.checkInfo()]}))
    }

    // The finding's page's texts but its id line, the one place an id is shown: that line is there
    // once and says exactly the finding's id.
    function detailTexts(panel) {
        const line = "Finding ID: " + panel.findingDetail.findingId
        const all = texts(panel.findingDetail)
        compare(all.filter(t => t === line).length, 1, "the id line: " + all.join(" | "))
        return all.filter(t => t !== line)
    }

    // The panel's texts that are Diagnostics' own: the status line, the findings, the opened
    // finding, the suggested setup and the health card.
    function ownTexts(panel) {
        return [].concat(texts(panel.statusLine), texts(panel.findingsList), detailTexts(panel),
                         texts(panel.suggestedSetup), texts(panel.healthCard))
    }

    // Nothing the owner reads names a code, a raw place or an id.
    function verifyPlainWords(list, codes) {
        for (const t of list) {
            // A raw place is its kind and a colon with its value right after it ("workspace:0123");
            // a colon and a space is words ("Orphans in the workspace: files no asset uses.").
            for (const raw of ["workspace:", "process:", "check:", "engine:"])
                verify(!new RegExp(raw + "\\S").test(t), raw + " in: " + t)
            for (const raw of ["F-0", "fr_", "claude_rules", "claude.rules"])
                verify(t.indexOf(raw) < 0, raw + " in: " + t)
            for (const code of codes)
                verify(t.indexOf(code) < 0, code + " in: " + t)
        }
    }

    // The rows of the findings list, as shown, in order.
    function findingRows(panel) {
        const rows = []
        for (let i = 0; i < panel.findingsList.repeater.count; ++i)
            rows.push(panel.findingsList.repeater.itemAt(i))
        return rows
    }

    function test_the_status_line_says_one_of_three_things() { // spec: QA-116, QA-117
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        compare(panel.statusLine.line, "Diagnostics hasn't answered yet")
        loadDiagnostics(core, [])
        tryCompare(panel.statusLine, "line", "All checks pass", 5000)
        verify(shows(panel.statusLine, "All checks pass"))
        const reread = findings => {
            core.emit("diagnostics", "event", {kind: "finding_changed", finding: "F-0a1b2c", state: "new", was: null})
            answer(core, isTool("diagnostics.findings"), ok({findings: findings}))
        }
        // One needs you; a verifying one, a quiet one and one its open cause caused don't count.
        const cause = Shapes.finding()
        reread([cause,
                Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210", state: "verifying"}),
                Shapes.finding({id: "F-0a1b2e", code: "confirm.denied", place: "process:lil-core", needs_you: false}),
                Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans", caused_by: cause.id})])
        tryCompare(panel.statusLine, "line", "1 thing needs you", 5000)
        // Snoozed and came back count.
        wait(1100)
        reread([cause, Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210", state: "snoozed",
                                       snoozed_until: "2026-12-21T10:00:00.000Z"}),
                Shapes.finding({id: "F-0a1b30", code: "comfyui.out_of_memory", place: "engine:comfyui", state: "came_back"})])
        tryCompare(panel.statusLine, "line", "3 things need you", 5000)
        // Diagnostics' own store keeps this run in memory.
        core.emit("diagnostics", "event", Object.assign({kind: "health"}, Shapes.diagnosticsHealth({store: "memory_only"})))
        tryCompare(panel.statusLine, "line", "Diagnostics itself has a problem", 5000)
        verify(panel.healthCard.warning, "the health card follows the event")
        for (const t of texts(panel.statusLine))
            verify(!/score|%|\d+ ?\/ ?\d+/i.test(t), "no score: " + t)
    }

    function test_the_findings_are_grouped_needs_you_first() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const cause = Shapes.finding({place: "workspace:fedcba9876543210"})
        const findings = [
            Shapes.finding({id: "F-0a1b2e", code: "confirm.denied", place: "process:lil-core", needs_you: false}),
            Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans", caused_by: cause.id}),
            cause,
            Shapes.finding({id: "F-0a1b2d", place: "workspace:0123456789abcdef", state: "ongoing", occurrences: 3}),
            Shapes.finding({id: "F-0a1b31", state: "verified_fixed"})
        ]
        loadDiagnostics(core, findings)
        tryVerify(() => panel.findingsList.repeater.count === 4, 5000, "the open ones")
        const order = findingRows(panel).map(r => r.findingId)
        compare(order, ["F-0a1b2d", "F-0a1b2c", "F-0a1b2f", "F-0a1b2e"],
                "those that need you first, by code and place, a caused one after its cause")
        const headings = findingRows(panel).filter(r => r.startsGroup).map(r => r.finding.code)
        compare(headings, ["store.orphan", "confirm.denied"], "a heading per code of the roots")
        verify(shows(panel.findingsList, Words.findingTitle(core, "store.orphan")))
        // A caused finding sits under its cause and says its own title on its row: the workspace's
        // orphans read apart from the orphan that causes them.
        verify(shows(findingRows(panel)[2], "Orphans in the workspace: files no asset uses."),
               texts(findingRows(panel)[2]).join(" | "))
        verify(shows(panel.findingsList, "3 times, last"))
        // It counts with its cause, so it points to it and doesn't say it needs you; a reader
        // hears the cause's title.
        const caused = findingRows(panel)[2]
        const causeTitle = Words.findingTitle(core, "store.orphan").replace(/[.!?]$/, "")
        verify(shows(caused, "Comes with the finding above. Once, last"), texts(caused).join(" | "))
        verify(!shows(caused, "Comes from:"), "the cause's title isn't drawn again")
        compare(caused.button.Accessible.description, "Comes from: " + causeTitle)
        verify(!shows(caused, "Needs you"), texts(caused).join(" | "))
        verify(shows(findingRows(panel)[1], "Needs you"), "its cause needs you")
        verifyPlainWords(texts(panel.findingsList), ["store.orphan", "confirm.denied", "check.workspace.orphans"])
        for (const row of findingRows(panel))
            verifyPlainWords([LilShim.accessibleOf(row.button).name], ["store.orphan", "confirm.denied", "check.workspace.orphans"])
    }

    // The findings LILITH doesn't check any more are the last group, under a heading and a line of
    // its own: listed as any other, without "Needs you" and out of the count, which is the core's own
    // of the same list (diagnostics_notify.rs, the_core_and_the_panel_count_the_same_list). A
    // page says why, offers Dismiss alone and no fix; checked again, it is as before.
    function test_what_isnt_checked_any_more_is_the_last_group() { // spec: QA-113, QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const path = Qt.resolvedUrl("../../../crates/lil-core/tests/fixtures/findings_counted.json").toString()
        const counted = JSON.parse(TestFiles.read(path.replace("file:///", "")))
        loadDiagnostics(core, counted.findings)
        answer(core, isTool("workspaces.list"), ok({workspaces: Shapes.workspacesWithAnOldOne(), next_cursor: null}))
        tryVerify(() => panel.findingsList.repeater.count === counted.findings.length, 5000)
        compare(panel.statusLine.line, counted.needs_you + " things need you")
        const rows = findingRows(panel)
        const away = counted.findings.filter(f => f.not_checked)
        verify(away.length > 1 && away.length < rows.length)
        const first = rows.length - away.length
        compare(rows.slice(first).map(r => r.finding.not_checked), away.map(() => true), "last")
        const heading = r => find(r, i => i.objectName === "notCheckedHeading")
        compare(rows.map((r, i) => heading(r).visible ? i : -1).filter(i => i >= 0), [first], "one heading")
        compare(heading(rows[first]).text, "Not checked any more")
        verify(shows(rows[first], Words.notCheckedLine))
        verify(shows(rows[0], "Needs you"), "the others are as before")
        for (const r of rows.slice(first)) {
            verify(r.startsGroup && shows(r, Words.findingTitle(core, r.finding.code)), "its own title")
            verify(!shows(r, "Needs you") && LilShim.accessibleOf(r.button).name.endsWith("not checked any more"),
                   LilShim.accessibleOf(r.button).name)
        }

        const f = away.find(f => f.code === "store.orphan")
        const detail = panel.findingDetail
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryVerify(() => shows(detail, Words.notCheckedText(f)), 5000, texts(detail).join(" | "))
        verify(Words.notCheckedText(f).indexOf("this workspace isn't open and isn't the default") > 0)
        verify(Words.notCheckedText(Shapes.notCheckedFindings()[1]).indexOf("doesn't use this drive any more") > 0)
        // The way back stands right under "What to do", and nothing else speaks of buttons.
        const page = find(detail, i => i.objectName === "findingPage")
        const note = find(page, i => i.objectName === "todoNote")
        const todo = find(page, i => i.objectName === "todo")
        compare(note.text, "The buttons this page names come back once LILITH checks there again: make this workspace the default first.")
        verify(note.visible && note.parent === todo.parent)
        tryVerify(() => note.y > todo.y, 5000)
        verify(!shows(detail, "No button fixes this: do what the page says under What to do."))
        const offered = ["fedcba9876543210"]
        compare(Words.notCheckedTodo(core, Shapes.finding({code: "manifest.needs_repair", place: f.place, not_checked: true}),
                                     offered), "To have LILITH check this again, make this workspace the default.")
        compare(Words.notCheckedTodo(core, Shapes.notCheckedFindings()[1], offered), "", "a full drive's page names no button")
        compare(Words.notCheckedTodo(core, f, []), "", "not listed, or the list isn't read")
        const removed = Shapes.notCheckedFindings()[2]
        verify(Words.notCheckedText(removed).indexOf("this backup drive was removed") > 0)
        verify(Words.notCheckedTodo(core, removed, []).indexOf("there is nothing to do: dismiss this") > 0)
        compare(Words.placeText(core, removed.place, {}), "a backup drive")
        compare(Words.placeText(core, "check:backup.restic", {}), "a setup check")
        const actions = [0, 1, 2, 3, 4].map(i => detail.actionRepeater.itemAt(i)).filter(b => b.visible)
        compare(actions.map(b => b.text), ["Dismiss"])
        verifyPlainWords(ownTexts(panel), counted.findings.map(f => f.code))

        // With its folder gone the app can't make it the default, so the page doesn't say to.
        wait(1100)
        core.emit("diagnostics", "event", Object.assign({kind: "health"}, Shapes.diagnosticsHealth()))
        const gone = Shapes.workspacesWithAnOldOne().map(w => Object.assign({}, w, {missing: !w.default}))
        answer(core, isTool("workspaces.list"), ok({workspaces: gone, next_cursor: null}))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        answer(core, isTool("diagnostics.findings"), ok({findings: counted.findings}))
        tryVerify(() => !note.visible, 5000)
        verify(shows(detail, Words.notCheckedText(f)))

        wait(1100)
        const back = Object.assign({}, f, {not_checked: undefined})
        // The core has no event for the move: its `health` brings both reads.
        core.emit("diagnostics", "event", Object.assign({kind: "health"}, Shapes.diagnosticsHealth()))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(back, [])))
        answer(core, isTool("diagnostics.findings"), ok({findings: counted.findings.map(o => o.id === f.id ? back : o)}))
        tryCompare(panel.statusLine, "line", (counted.needs_you + 1) + " things need you", 5000)
        tryVerify(() => !shows(detail, Words.notCheckedText(f)) && button(detail, "Mark as fixed") !== null, 5000)
        verify(!note.visible)
    }

    // Faults of different operations of the core's own code read apart: by what the core was doing
    // where that has words, else by the operation's id in small print; a reader hears both.
    function test_two_core_faults_read_apart() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const places = ["process:lil-core:server.shutdown", "process:lil-core:tools.dispatch",
                        "process:lil-core:transport.connection", "workspace:0123456789abcdef:index.actor"]
        const findings = places.map((p, i) => Shapes.finding({id: "F-0a1b2" + i, code: "core.bug", place: p, needs_you: true}))
        loadDiagnostics(core, findings)
        tryVerify(() => panel.findingsList.repeater.count === 4, 5000)
        const rows = findingRows(panel)
        verify(shows(rows[0], "The core, while shutting down") || shows(rows[0], "the core, while shutting down"),
               texts(rows[0]).join(" | "))
        verify(!find(rows[0], i => i.objectName === "operationLine").visible)
        const small = find(rows[1], i => i.objectName === "operationLine")
        compare(small.text, "Operation: tools.dispatch")
        verify(small.visible && small.font.pixelSize < Theme.fontSize)
        verify(shows(rows[3], "while using the index"), texts(rows[3]).join(" | "))
        const said = rows.map(r => LilShim.accessibleOf(r.button).name)
        compare(new Set(said).size, 4, said.join(" | "))
        verify(said[1].indexOf("Operation: tools.dispatch") > 0, said[1])
        // The page tells them apart as the list does.
        panel.findingsList.selected(findings[1].id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(findings[1], [])))
        tryVerify(() => shows(panel.findingDetail, "Operation: tools.dispatch"), 5000, texts(panel.findingDetail).join(" | "))
    }

    // What a finding's page says of its claim and of what can test it: `over` its fields, `line` the
    // claim's, `marks` whether "Mark as fixed" is offered.
    function test_a_page_says_what_its_good_runs_prove_data() { // spec: QA-114
        const verifying = (code, place, claim) => ({code: code, place: place, state: "verifying",
                                                    claim: Object.assign({by: "you", at: "2026-12-20T10:00:00.000Z"}, claim)})
        const render = "process:lil-core:thumbs.render"
        const next = " good sessions. A session counts the next time you open LILITH."
        return [
            {tag: "other files only", over: Object.assign(verifying("core.bug", render, {good_runs: 5}), {state: "verified_fixed"}),
             line: "It worked 5 times since, but not yet with the file that failed.", marks: false},
            {tag: "the file too", over: verifying("core.bug", render, {good_runs: 1, failed_ran: true}),
             line: "It worked once since.", marks: false},
            {tag: "no run yet", over: verifying("core.bug", render, {}), line: "", marks: false},
            {tag: "frozen", over: verifying("ui.frozen", "process:lil-image", {}), line: "0 of 5" + next, marks: false},
            {tag: "warning", over: verifying("ui.qt_warning", "qml:apps/lil-ui-kit/qml/Main.qml:3 (qml)", {good_runs: 4}),
             line: "4 of 5" + next, marks: false},
            {tag: "silent core", over: verifying("core.not_answering", "process:lil-image", {good_runs: 1}),
             line: "1 of 5" + next, marks: false},
            {tag: "other runs", over: verifying("store.file_unusable", "file:suite.toml", {good_runs: 3}), line: "", marks: false},
            {tag: "not claimed", over: {code: "ui.qt_warning", place: "qml:apps/lil-ui-kit/qml/Main.qml:3 (qml)", state: "new"},
             line: "", marks: true},
            {tag: "no file", over: {code: "ui.qt_warning", place: "qt:lil.shim", state: "new"}, line: "", untestable: true, marks: false},
            // Claimed by a commit or an agent: nothing on its page or its row says it is checked.
            {tag: "no file, claimed", over: verifying("ui.qt_warning", "qt:lil.shim", {}), line: "", untestable: true, marks: false}
        ]
    }

    function test_a_page_says_what_its_good_runs_prove(row) { // spec: QA-114, QA-118
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding(row.over)
        loadDiagnostics(core, [f])
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        const detail = panel.findingDetail
        tryVerify(() => detail.finding !== null, 5000)
        const line = find(detail, i => i.objectName === "claimLine" && i.visible)
        compare(line ? line.text : "", row.line)
        const untested = find(detail, i => i.objectName === "onlyDismissedLine" && i.visible)
        compare(untested !== null, row.untestable === true)
        const checked = Words.stateText(core, Shapes.finding({state: "verifying"}))
        compare(shows(detail, checked), f.state === "verifying" && !row.untestable, texts(detail).join(" | "))
        compare(shows(panel.findingsList, checked), f.state === "verifying" && !row.untestable)
        if (untested && f.claim)
            verify(untested.text.startsWith("It was marked as fixed, but"), untested.text)
        const open = f.state !== "verified_fixed"
        compare(find(detail, i => i.objectName === "markFixed").visible, row.marks)
        compare(find(detail, i => i.objectName === "dismiss").visible, open)
    }

    // The workspace's orphans standing alone (no orphan finding above them): the same short title
    // heads their group and their page, and the page's "What happened" keeps its whole sentence.
    function test_the_workspace_orphans_title_reads_alone() { // spec: QA-111, QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const title = "Orphans in the workspace: files no asset uses."
        const f = Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans",
                                  state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const row = findingRows(panel)[0]
        verify(row.startsGroup, "a group of its own")
        verify(shows(row, title), texts(row).join(" | "))
        verify(shows(row, "Needs you"), "it needs you, with no cause above it")
        compare(Words.findingTitle(core, f.code), title)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryCompare(panel.findingDetail, "title", title, 5000)
        const page = core.explanationPage("check.workspace.orphans")
        verify(page.happened.indexOf(title) < 0, "the page keeps its own sentence")
        tryVerify(() => shows(panel.findingDetail, "What happened: " + page.happened), 5000,
                  texts(panel.findingDetail).join(" | "))
    }

    // Two projects' files of one name are one finding: its page says which project each time was,
    // from the occurrence's data, and names them all together, also those too old to be listed.
    function test_a_findings_page_names_the_projects_it_happened_in() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({code: "store.file_unusable", place: "file:project.yaml", state: "ongoing", occurrences: 7})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const at = (n, data) => ({finding: f.id, at: "2026-12-20T10:0" + n + ":00.000Z", seq: n, repeats: 1,
                                  message: "It doesn't parse.", data: data})
        const occurrences = [at(1, {project: "harbor", path: "<path>"})]
        for (let n = 2; n < 8; ++n)
            occurrences.push(at(n, {project: "sketchbook", asset_id: "crane"}))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [], {occurrences: occurrences})))
        const detail = panel.findingDetail
        tryVerify(() => shows(detail, "It happened in more than one place: Asset sketchbook/crane, Project harbor"), 5000,
                  texts(detail).join(" | "))
        verify(shows(detail, ": Asset sketchbook/crane: It doesn't parse."), texts(detail).join(" | "))
        compare(Words.aboutText(core, {job_id: "j_1", project: 7}), "")
        compare(Words.aboutLine(core, occurrences.slice(1)), "", "one asset is on each line already")
        const many = ["a", "b", "c", "d", "e", "f", "g"].map(p => at(1, {project: p}))
        compare(Words.aboutLine(core, many), "It happened in more than one place: Project a, Project b, Project c, "
                + "Project d, Project e and at least 2 more")
    }

    function test_a_fix_button_runs_the_cores_fix_and_offers_undo() { // spec: QA-114, QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const putBack = Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")
        const trash = Shapes.fixOffer("orphan_trash", "Move the orphan to the trash", true, "undoable")
        const read = answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [putBack, trash])))
        compare(read.args, {id: f.id})
        tryCompare(panel.findingDetail.fixRepeater, "count", 2, 5000)
        compare(panel.findingDetail.fixRepeater.itemAt(0).text, "Put the orphan back")
        compare(panel.findingDetail.fixRepeater.itemAt(1).text, "Move the orphan to the trash")
        // Opening a new finding marks it seen.
        const seen = nextCall(core, isTool("diagnostics.seen"))
        compare(seen.args, {ids: [f.id]})
        // A fix that changes nothing first runs at once.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        const fix = answer(core, isTool("diagnostics.fix"), ok(Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done")))
        compare(fix.args, {finding: f.id, fix: "orphan_put_back"})
        tryVerify(() => shows(panel.findingDetail, "Done: Put the orphan back."), 5000, texts(panel.findingDetail).join(" | "))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "verifying"}), [putBack, trash],
            {fix_runs: [Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done")]})))
        tryCompare(panel.findingDetail.undoRepeater, "count", 1, 5000)
        const undo = panel.findingDetail.undoRepeater.itemAt(0)
        compare(undo.text, "Undo: Put the orphan back")
        undo.click()
        const undone = answer(core, isTool("diagnostics.undo"), ok(Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "undone")))
        compare(undone.args, {fix_run: "fr_0123456789abcdef"})
        tryVerify(() => shows(panel.findingDetail, "Undone: Put the orphan back."), 5000)
        // A fix that asks first waits for your answer.
        panel.findingDetail.fixRepeater.itemAt(1).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_1", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        tryVerify(() => shows(panel.findingDetail, "Waiting for your answer in Confirmations: 'Move the orphan to the trash' runs only if you approve it."), 5000,
                  texts(panel.findingDetail).join(" | "))
        verifyPlainWords(detailTexts(panel), ["store.orphan"])
    }

    function clipboardText() {
        const a = new Uint8Array(Clipboard.clipboardBytes("text/plain"))
        let s = ""
        for (let i = 0; i < a.length; ++i)
            s += String.fromCharCode(a[i])
        return s
    }

    // The finding's id is one small line at the bottom of its page, open or closed, and Copy puts
    // the id alone on the clipboard (the offscreen platform's own, never this PC's).
    function test_a_findings_id_can_be_copied_from_its_page() { // spec: QA-113, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const detail = panel.findingDetail
        verify(!detail.idLine.visible, "no finding opened")
        panel.findingsList.selected(f.id)
        verify(!detail.idLine.visible, "its page isn't read yet")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        for (const state of ["ongoing", "verified_fixed"]) {
            if (state !== "ongoing") {
                wait(1100)
                core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: state, was: "ongoing"})
                answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: state}), [])))
            }
            tryVerify(() => detail.finding && detail.finding.state === state, 5000)
            tryVerify(() => detail.idLine.visible, 5000, state)
            compare(detail.idLine.text, "Finding ID: F-0a1b2c")
            const last = texts(detail).slice(-2)
            compare(last, ["Finding ID: F-0a1b2c", "Copy"], state + ": at the bottom")
            compare(LilShim.accessibleOf(detail.copyIdButton).name, "Copy the finding ID")
            Clipboard.copyText("something else")
            detail.copyIdButton.forceActiveFocus(Qt.TabFocusReason)
            verify(detail.copyIdButton.activeFocus, "the keyboard reaches it")
            keyClick(Qt.Key_Space)
            compare(clipboardText(), "F-0a1b2c", state)
            verify(shows(detail, "Copied the finding ID."), texts(detail).join(" | "))
            detail.said("")
        }
    }

    function test_fix_buttons_are_only_the_cores() { // spec: QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        // A late heartbeat at an app's place: the core offers no fix, so there is no Restart.
        const late = Shapes.finding({code: "diagnostics.heartbeat_missed", place: "process:lil-image", state: "ongoing"})
        loadDiagnostics(core, [late])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(late.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(late, [])))
        tryVerify(() => shows(panel.findingDetail, "No button fixes this: do what the page says under What to do."), 5000)
        compare(panel.findingDetail.fixRepeater.count, 0)
        verify(button(panel, "Restart the core") === null)
        compare(callsOf(core, "diagnostics.seen"), [], "an ongoing finding is seen already")
    }

    function test_a_finding_shows_its_codes_page_and_a_failed_fix_its_errors() { // spec: QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"diagnostics.recent": ok({errors: [{code: "comfyui.out_of_memory", count: 1, first_at: "2026-12-20T09:00:00Z",
                                                        last_at: "2026-12-20T09:00:00Z", last_message: "Out of memory."}]})})
        const f = Shapes.finding({code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(f, [Shapes.fixOffer("run_check_again", "Run the check again", false, "nothing")],
                                       {known_issue: {id: "KI-1", title: "Git is too old.", fix: "Update Git for Windows.", state: "confirmed"},
                                        what_changed: {against: {kind: "core_start", key: "s", ended: "2026-12-19T10:00:00.000Z"},
                                                       fields: [{field: "git", change: "changed", was: "2.47.0", now: "2.40.0"}]}})))
        const page = core.explanationPage("check.git_floor")
        verify(page && page.happened !== "", "the page the suite ships")
        const section = find(panel.findingDetail, i => i.objectName === "findingPage")
        verify(section.visible && section.expanded, "shown, unfolded")
        // The card's title is the page's first sentence; "What happened" says only the rest.
        const title = Words.findingTitle(core, "check.git_floor")
        tryCompare(panel.findingDetail, "title", title, 5000)
        const rest = page.happened.slice(title.length).trim()
        tryVerify(() => shows(panel.findingDetail, "Why it matters: " + page.matters), 5000, texts(panel.findingDetail).join(" | "))
        if (rest !== "")
            verify(shows(panel.findingDetail, "What happened: " + rest))
        else
            verify(!shows(panel.findingDetail, "What happened:"), "nothing said twice")
        verify(shows(panel.findingDetail, "What to do: " + page.todo))
        verify(shows(panel.findingDetail, "Known issue (confirmed, not fixed yet): Git is too old. Update Git for Windows."))
        verify(shows(panel.findingDetail, "Git changed: 2.47.0 → 2.40.0"))
        // A fix that fails shows its error's page the same way.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), failed({code: "diagnostics.fix_failed", message: "The check couldn't run."}))
        const errorPage = find(panel.findingDetail.fixError, i => i.objectName === "errorPage")
        tryVerify(() => errorPage.visible, 5000)
        verify(shows(panel.findingDetail, "\"Run the check again\" didn't run: The check couldn't run."))
        errorPage.header.click()
        tryVerify(() => shows(panel.findingDetail, "What happened: " + core.explanationPage("diagnostics.fix_failed").happened), 5000)
        // A recent error opens its code's page too.
        const errorRowPage = find(panel.errors, i => i.objectName === "errorPage" && i.visible)
        verify(errorRowPage, "a recent error's page")
        verify(!errorRowPage.expanded)
        errorRowPage.header.click()
        tryVerify(() => shows(panel.errors, "What happened: " + core.explanationPage("comfyui.out_of_memory").happened), 5000)
    }

    // PDF-R22, PDF-R23: "Run the check again" goes out as `diagnostics.fix` with the fix id
    // `run_check_again`, the key the app's runtime keeps out of the oldest call's 15 s (with
    // `diagnostics.check_run`: runtime.rs `a_check_is_long_and_a_quick_fix_is_aged`). With no
    // answer after the slow-call wait the card says so, and "Stop waiting" drops the call, gives
    // the buttons back and reads the finding again. A quick fix is timed as any call: it gets no
    // line, however long it waits.
    function test_a_slow_check_run_says_so_and_a_quick_fix_is_timed() { // spec: APP-034, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const detail = panel.findingDetail
        detail.slowWaitMs = 300
        const f = Shapes.finding({code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const fixes = [Shapes.fixOffer("run_check_again", "Run the check again", false, "nothing"),
                       Shapes.fixOffer("show_job", "Show the job", false, "nothing")]
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes)))
        tryVerify(() => detail.fixRepeater.count === 2, 5000)

        // The quick fix: no line, a full second past the slow-call wait.
        detail.fixRepeater.itemAt(1).click()
        const quick = nextCall(core, isTool("diagnostics.fix"))
        compare(quick.args.fix, "show_job")
        wait(detail.slowWaitMs + 1000)
        verify(!detail.slow && !detail.slowLine.visible, "a quick fix is timed, not slow")
        answered[quick.id] = true
        verify(core.respond(quick.id, ok({result: "done"})))
        tryVerify(() => !detail.running, 2000)
        // Its outcome reads the finding again.
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes)))

        // The check run: keyed by its fix id.
        detail.fixRepeater.itemAt(0).click()
        // Before anything runs the event loop: the timer can't have fired.
        verify(!detail.slowLine.visible, "no line before the slow-call wait")
        const check = nextCall(core, c => c.name === "diagnostics.fix" && c.args.fix === "run_check_again")
        compare(check.args, {finding: f.id, fix: "run_check_again"})
        verify(!detail.fixRepeater.itemAt(1).enabled, "the buttons wait for its answer")
        tryVerify(() => detail.slowLine.visible, detail.slowWaitMs + 2000)
        compare(detail.slowLine.text, "This is taking longer than usual.")
        compare(detail.slowLine.button.text, "Stop waiting")
        verify(shows(detail, "This is taking longer than usual."), texts(detail).join(" | "))
        const reads = callsOf(core, "diagnostics.finding").length

        // A click lands where the line is laid out: the line shows as `slow` turns true, and the
        // window places it at its next polish, so a click sent before that misses the button.
        verify(waitForPolish(detail.Window.window), "laid out")
        mouseClick(detail.slowLine.button)
        verify(core.cancelled.indexOf(check.id) >= 0, "the check's call is dropped here")
        answered[check.id] = true
        verify(!detail.running && detail.fixRepeater.itemAt(0).enabled, "the buttons are back")
        verify(!detail.slowLine.visible)
        tryVerify(() => callsOf(core, "diagnostics.finding").length > reads, 3000, "the finding is read again")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes)))

        // An answer in time: no line.
        detail.slowWaitMs = 5000
        detail.fixRepeater.itemAt(0).click()
        answer(core, c => c.name === "diagnostics.fix" && c.args.fix === "run_check_again", ok({result: "done"}))
        tryVerify(() => shows(detail, "Done: Run the check again."), 2000, texts(detail).join(" | "))
        verify(!detail.slowLine.visible)
    }

    // A check left running on finding A, then B opened and A again: the old call is its own.
    // Its slow wait shows no line on A, the buttons work, and its late answer changes nothing:
    // it neither ends a newer check started on A nor says its outcome. The newer check's line
    // and its "Stop waiting" are that check's.
    function test_a_check_left_running_belongs_to_its_own_call() { // spec: APP-034, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const detail = panel.findingDetail
        const a = Shapes.finding({code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        const b = Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui", state: "ongoing"})
        loadDiagnostics(core, [a, b])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        const fixes = [Shapes.fixOffer("run_check_again", "Run the check again", false, "nothing")]
        const checks = () => core.calls.filter(c => c.name === "diagnostics.fix" && c.args.fix === "run_check_again")

        panel.findingsList.selected(a.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(a, fixes)))
        tryVerify(() => detail.fixRepeater.count === 1, 5000)
        detail.slowWaitMs = 4000
        detail.fixRepeater.itemAt(0).click()
        tryVerify(() => checks().length === 1, 2000)
        const first = checks()[0]

        // B, then A again, well inside the first check's slow wait.
        panel.findingsList.selected(b.id)
        answer(core, c => c.name === "diagnostics.finding" && c.args.id === b.id, ok(Shapes.findingDetail(b, [])))
        panel.findingsList.selected(a.id)
        answer(core, c => c.name === "diagnostics.finding" && c.args.id === a.id, ok(Shapes.findingDetail(a, fixes)))
        tryVerify(() => detail.answer !== null && detail.fixRepeater.count === 1, 5000)
        verify(!detail.running && detail.fixRepeater.itemAt(0).enabled, "the buttons work")
        // Past the first check's slow wait: no line for a call this page no longer waits for.
        wait(4000 + 1000)
        verify(!detail.slow && !detail.slowLine.visible, "no slow line for the old call")
        compare(core.cancelled.indexOf(first.id), -1, "the old check goes on in the core")

        // A newer check on A.
        detail.slowWaitMs = 300
        detail.fixRepeater.itemAt(0).click()
        tryVerify(() => checks().length === 2, 2000)
        const second = checks()[1]
        verify(detail.running)
        // The old call's late answer: nothing changes.
        answered[first.id] = true
        verify(core.respond(first.id, ok({result: "done"})))
        wait(200)
        verify(detail.running, "the newer check still waits")
        verify(!shows(detail, "Done: Run the check again."), texts(detail).join(" | "))
        // The newer check's own line, and its Stop waiting drops it.
        tryVerify(() => detail.slowLine.visible, 300 + 2000)
        verify(waitForPolish(detail.Window.window), "laid out")
        mouseClick(detail.slowLine.button)
        verify(core.cancelled.indexOf(second.id) >= 0, "Stop waiting drops the newer check")
        verify(!detail.running && !detail.slowLine.visible)
    }

    // QA-120: the finding page makes a bundle from its finding: "Make a bundle for this finding"
    // (a tab stop, named) asks for a preview with the finding's id and opens it as the export
    // does, with a line naming the finding by its title; a switch to the full form asks again
    // with the same finding. The panel's own export names no finding, even after one. By
    // keyboard: the preview takes the focus as it opens, and gives it back as it closes to the
    // button that opened it, or to the findings list when that button is gone.
    function test_a_finding_makes_a_bundle_of_its_own() { // spec: QA-120, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.quietDetail(f)))
        const action = panel.findingDetail.bundleButton
        tryVerify(() => action.visible, 5000)
        compare(action.text, Words.findingBundleLabel)
        compare(action.Accessible.name, "Make a bundle for this finding")
        compare(action.focusPolicy, Qt.StrongFocus, "a tab stop")
        verify(action.enabled)
        const preview = panel.bundlePreview
        const dir = TestFiles.newDir("bundle-finding")
        const win = action.Window.window
        win.requestActivate()
        // Space on `button`, once it has the keyboard focus.
        const press = button => {
            button.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => win.active && button.activeFocus, 2000, button.text + " has the focus")
            keyClick(Qt.Key_Space)
        }
        const findingLine = () => find(preview, i => i.objectName === "findingLine")

        press(action)
        const made = answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        compare(made.args, {preview: true, finding: f.id})
        tryVerify(() => preview.visible && preview.lineView.count > 0, 5000)
        verify(!action.enabled, "one bundle at a time")
        tryVerify(() => preview.fileList.activeFocus, 2000, "the preview takes the focus")
        const line = findingLine()
        verify(line.visible)
        compare(line.text, Words.findingBundleLine(Words.findingTitle(core, f.code)))
        compare(line.text, "Made from one finding, with the logs of its time: "
                + "The suite found an orphan: output files on disk that no asset lists, probably left by a crash "
                + "while they were being saved.")
        verify(line.text.indexOf(f.id) < 0, "no id")

        preview.fullForm.click()
        const full = answer(core, isTool("diagnostics.bundle"),
                            ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"})))
        compare(full.args, {preview: true, form: "full", finding: f.id}, "the full form keeps the finding")
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => preview.form === "full", 5000)
        verify(findingLine().visible, "and still says so")
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && action.enabled, 5000)
        tryVerify(() => action.activeFocus, 2000, "the focus is back on the finding's button")

        // The panel's export: no finding, no line, and the focus back on Export.
        press(panel.exportButton)
        compare(answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir))).args, {preview: true})
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000, "the preview takes the focus")
        verify(!findingLine().visible, "no finding named")
        preview.fullForm.click()
        compare(answer(core, isTool("diagnostics.bundle"),
                       ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"}))).args,
                {preview: true, form: "full"})
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => preview.form === "full", 5000)
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && panel.exportButton.activeFocus, 5000, "the focus is back on Export")

        // The finding's button gone meanwhile (no finding open): the findings list takes it.
        press(action)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000)
        panel.selectedFinding = ""
        tryVerify(() => !action.visible, 2000)
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        const row = panel.findingsList.repeater.itemAt(0)
        tryVerify(() => !preview.visible && row.button.activeFocus, 5000, "the focus is on the findings list")

        // The opener gone and no finding listed: "Export diagnostics bundle" takes it.
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.quietDetail(f)))
        tryVerify(() => action.visible && action.enabled, 5000)
        press(action)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id})
        answer(core, isTool("diagnostics.findings"), ok({findings: []}))
        tryVerify(() => panel.findingsList.repeater.count === 0, 5000)
        panel.selectedFinding = ""
        tryVerify(() => !action.visible, 2000)
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && panel.exportButton.activeFocus, 5000, "the focus is on Export")

        // And with Export off too: the panel itself, never a hidden item.
        press(panel.exportButton)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000)
        panel.exporting = true
        verify(!panel.exportButton.enabled, "Export is off")
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && panel.activeFocus, 5000, "the focus is on the panel")
        verify(win.activeFocusItem === panel, "the panel itself, shown: " + win.activeFocusItem)
        panel.exporting = false
    }

    // --- The bundle preview never takes the keyboard from someone typing elsewhere -------------

    // The shell with Diagnostics in front at the bottom and the Asset browser in front in the
    // centre, its search field the field typed in; the window active.
    function shellOnDiagnostics() {
        const core = makeCore()
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        shell.requestActivate()
        tryVerify(() => shell.active, 5000, "the window is active")
        const dock = shell.docks.diagnostics
        dock.setAsCurrentTab()
        const panel = dock.content
        tryVerify(() => panel.isOnScreen, 5000, "Diagnostics in front")
        shell.docks.browser.setAsCurrentTab()
        const field = shell.docks.browser.content.toolbar.searchField
        tryVerify(() => field.visible && field.width > 0, 5000, "the browser's search field")
        return {core: core, shell: shell, dock: dock, panel: panel, field: field}
    }

    // The field typed in: it has the focus, and the next key reaches it.
    function verifyTypingReaches(t, ch, why) {
        verify(t.field.activeFocus, why + ": the field keeps the focus, not " + t.shell.activeFocusItem)
        const before = t.field.text
        keyClick(ch)
        compare(t.field.text, before + ch, why + ": the key reaches the field")
    }

    function focusField(t) {
        t.field.forceActiveFocus(Qt.MouseFocusReason)
        tryVerify(() => t.field.activeFocus, 2000, "typing in the browser")
    }

    // Export, Diagnostics put behind a tab, typing in another panel, then the answer comes: the
    // preview opens without the focus, and doesn't take it when Diagnostics is shown again.
    function test_a_bundle_answer_behind_a_tab_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        focusField(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-behind")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        verifyTypingReaches(t, "x", "the answer behind a tab")
        t.dock.setAsCurrentTab()
        tryVerify(() => t.panel.isOnScreen && t.panel.bundlePreview.visible, 5000)
        verifyTypingReaches(t, "y", "Diagnostics shown again")
        t.shell.destroy()
        wait(100)
    }

    // Save, Diagnostics put behind a tab, typing in another panel, then the save finishes with
    // findings listed: the focus stays in the field, not on a hidden row.
    function test_a_bundle_saved_behind_a_tab_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        loadDiagnostics(t.core, [Shapes.finding()])
        tryVerify(() => t.panel.findingsList.repeater.count === 1, 5000)
        const dir = TestFiles.newDir("bundle-save-behind")
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        preview.saveButton.click()
        answer(t.core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        preview.confirmSaveButton.click()
        const save = nextCall(t.core, isTool("diagnostics.bundle_save"))
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        focusField(t)
        answered[save.id] = true
        verify(t.core.respond(save.id, ok({path: dir + "/lilith.zip", bytes: 5, files: [], redactions: 0})))
        answer(t.core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.opened, 5000)
        verifyTypingReaches(t, "x", "the save behind a tab")
        t.shell.destroy()
        wait(100)
    }

    // Diagnostics on screen, the focus in another docked panel: neither the preview's opening
    // nor its closing takes it. A close comes by itself when a save finishes (a click on Discard
    // or Save puts the focus in the panel first, so that one is yours): the save is sent, then
    // you type in the other panel while it runs.
    function test_a_bundle_beside_another_panel_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        const dir = TestFiles.newDir("bundle-beside")
        t.panel.exportButton.click()
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        focusField(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(dir))))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.visible, 5000)
        verify(t.panel.isOnScreen)
        verifyTypingReaches(t, "x", "the preview opened beside")
        preview.saveButton.click()
        answer(t.core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        preview.confirmSaveButton.click()
        const save = nextCall(t.core, isTool("diagnostics.bundle_save"))
        focusField(t)
        answered[save.id] = true
        verify(t.core.respond(save.id, ok({path: dir + "/lilith.zip", bytes: 5, files: [], redactions: 0})))
        answer(t.core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible, 5000)
        verify(t.panel.isOnScreen)
        verifyTypingReaches(t, "y", "the preview closed beside")
        t.shell.destroy()
        wait(100)
    }

    // Another window of the desktop (another program, or a floating window), for the shell's
    // window to stop being the active one.
    Component {
        id: otherWindowComponent
        Window { width: 200; height: 100; visible: true }
    }

    // The shell's window loses the keyboard to another window: Qt then says it has no focus item.
    function leaveWindow(t) {
        const other = createTemporaryObject(otherWindowComponent, tc)
        other.requestActivate()
        tryVerify(() => t.shell.activeFocusItem === null, 5000, "another window has the keyboard")
        return other
    }

    // And back: the window gives the keyboard to the item it had.
    function comeBack(t) {
        t.shell.requestActivate()
        tryVerify(() => t.shell.activeFocusItem !== null, 5000, "the window has the keyboard again")
    }

    // Typing in another panel, then off to another window while the bundle is made: the answer
    // comes meanwhile, and back in the window the field still has the keyboard.
    function test_a_bundle_answer_while_away_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.click()
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        focusField(t)
        leaveWindow(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-away")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        verifyTypingReaches(t, "x", "the answer while away")
        t.shell.destroy()
        wait(100)
    }

    // The same with a save that finishes while away: Export doesn't take the keyboard.
    function test_a_bundle_saved_while_away_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        const dir = TestFiles.newDir("bundle-save-away")
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        preview.saveButton.click()
        answer(t.core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        preview.confirmSaveButton.click()
        const save = nextCall(t.core, isTool("diagnostics.bundle_save"))
        focusField(t)
        leaveWindow(t)
        answered[save.id] = true
        verify(t.core.respond(save.id, ok({path: dir + "/lilith.zip", bytes: 5, files: [], redactions: 0})))
        answer(t.core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.opened, 5000)
        comeBack(t)
        verifyTypingReaches(t, "x", "the save while away")
        t.shell.destroy()
        wait(100)
    }

    // The focus in Diagnostics when the window went inactive: the preview still takes it, and has
    // it back in the window.
    function test_a_bundle_answer_while_away_from_diagnostics_takes_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        leaveWindow(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-away-own")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        tryVerify(() => t.panel.bundlePreview.fileList.activeFocus, 5000,
                  "the preview has the keyboard: " + t.shell.activeFocusItem)
        t.shell.destroy()
        wait(100)
    }

    // Diagnostics behind a tab with the focus nowhere: the window inactive, and the item it last
    // had (Export) hidden with the panel. Only the panel being off screen stops the answer from
    // moving the focus here: back in the window, nothing of the hidden preview has it. (A tab
    // switch in an active window gives the focus to the new tab's dock, another panel's, so that
    // path never reaches the check.)
    function test_a_bundle_answer_behind_a_tab_takes_no_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        leaveWindow(t)
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        verify(!t.panel.exportButton.visible, "the item the window had is hidden")
        compare(t.shell.activeFocusItem, null, "the window is still inactive")
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-behind-nowhere")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        // The window gives the keyboard back where its own tab switch left it (the hidden dock's
        // scope); nothing of the preview's has it.
        let inPreview = false
        for (let i = t.shell.activeFocusItem; i; i = i.parent)
            inPreview = inPreview || i === t.panel.bundlePreview
        verify(!inPreview, "the hidden preview hasn't the focus: " + t.shell.activeFocusItem)
        t.shell.destroy()
        wait(100)
    }

    // Diagnostics floats, and is docked into the main window, active and with a field of another
    // panel typed in, while the bundle is made; then off to another window. Back in the window,
    // the field still has the keyboard: the panel knows its new window's last focus item, though
    // that never changed there.
    function test_a_bundle_answer_after_docking_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.dock.isFloating = true
        tryVerify(() => t.panel.Window.window && t.panel.Window.window !== t.shell && t.panel.isOnScreen, 5000, "floating")
        t.panel.Window.window.requestActivate()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 5000, "the keyboard is in the floating panel")
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        t.shell.requestActivate()
        tryVerify(() => t.shell.active, 5000)
        focusField(t)
        t.dock.isFloating = false
        tryVerify(() => !t.dock.isFloating && t.panel.Window.window === t.shell && t.panel.isOnScreen, 5000, "docked again")
        verifyTypingReaches(t, "w", "docked")
        leaveWindow(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-docked")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        verifyTypingReaches(t, "x", "the answer after docking")
        t.shell.destroy()
        wait(100)
    }

    // --- A link that opens a finding (`diagnostics/`: a notification's click, or any program's) --

    // The shell's activate, recorded.
    Component {
        id: activateShimComponent
        QtObject {
            property var activations: []
            function activate(window, takeFocus) {
                activations = activations.concat([takeFocus])
            }
        }
    }

    function link(shell, finding, over) {
        shell.handleLaunchJson(JSON.stringify(Object.assign({kind: "diagnostics", finding: finding, intent: "open",
                                                             focus: true, activate: true}, over || {})))
    }

    function holds(item, inner) {
        for (let i = inner; i; i = i.parent) {
            if (i === item)
                return true
        }
        return false
    }

    // Whether the top of `item` is in the figures' view.
    function inView(panel, item) {
        const y = item.mapToItem(panel.scroller, 0, 0).y
        return item.visible && y >= -1 && y < panel.scroller.height
    }

    // The app started by the link: it waits for the layout, then for the core. With Diagnostics
    // closed or floated, a link opens it there and brings its window forward.
    function test_a_link_opens_diagnostics_on_its_finding() { // spec: APP-020, APP-022
        const core = makeCore()
        core.applyState({connection: "connecting"})
        const shim = activateShimComponent.createObject(tc)
        const shell = createTemporaryObject(shellComponent, tc, {core: core, shim: shim})
        shell.visible = true
        verify(!shell.layoutSettled)
        link(shell, "F-0a1b2c", {activate: false})
        verify(!shell.docks.diagnostics || !shell.docks.diagnostics.content
               || shell.docks.diagnostics.content.selectedFinding === "", "it waits for the layout")
        tryVerify(() => shell.layoutSettled, 5000)
        const dock = shell.docks.diagnostics
        const panel = dock.content
        tryCompare(panel, "selectedFinding", "F-0a1b2c", 5000)
        tryVerify(() => panel.isOnScreen, 5000, "Diagnostics is in front")
        const refused = nextCall(core, isTool("diagnostics.finding"))
        answered[refused.id] = true
        core.respond(refused.id, {status: "error", error: Shapes.unreachable("notConnected")})
        core.applyState({connection: "ready"})
        const f = Shapes.finding()
        const read = answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        compare(read.args, {id: f.id})
        tryVerify(() => panel.findingDetail.finding !== null, 5000, "opened once the core is there")
        compare(answer(core, isTool("diagnostics.seen"), ok({})).args, {ids: [f.id]}, "its page shows in the window in front")
        compare(shim.activations, [], "a start of its own comes forward by itself")

        // Closed.
        dock.forceClose()
        tryVerify(() => !dock.isOpen, 5000)
        const other = Shapes.finding({id: "F-0a1b2d", state: "verified_fixed"})
        link(shell, other.id)
        tryVerify(() => dock.isOpen && panel.isOnScreen, 5000, "Diagnostics opens")
        compare(panel.selectedFinding, other.id)
        compare(shim.activations, [true], "the window comes forward")
        compare(answer(core, c => c.name === "diagnostics.finding" && c.args.id === other.id,
                       ok(Shapes.findingDetail(other, []))).args, {id: other.id})
        tryVerify(() => shows(panel.findingDetail, " · Fixed · "), 5000, texts(panel.findingDetail).join(" | "))

        // Floated.
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell && panel.isOnScreen, 5000)
        link(shell, f.id)
        compare(panel.selectedFinding, f.id)
        verify(dock.isFloating && panel.isOnScreen, "where it floats")
        tryVerify(() => panel.Window.window.active && holds(panel, panel.Window.window.activeFocusItem), 5000,
                  "with the keyboard, as the other links")
        dock.isFloating = false
        tryVerify(() => !dock.isFloating && panel.Window.window === shell, 5000)
        shell.destroy()
        wait(100)
    }

    // With no focus asked (`--no-activate`), a link leaves the keyboard in the field typed in.
    function test_a_link_without_focus_leaves_the_keyboard() { // spec: APP-065, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        focusField(t)
        link(t.shell, "F-0a1b2c", {focus: false})
        compare(t.panel.selectedFinding, "F-0a1b2c")
        verifyTypingReaches(t, "x", "the link")
        answer(t.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Shapes.finding(), [])))
        tryVerify(() => t.panel.findingDetail.finding !== null, 5000)
        verifyTypingReaches(t, "y", "the finding read")
        compare(t.shell.shim.activations, [false])
        t.shell.destroy()
        wait(100)
    }

    // A link's finding is seen as any other, once its page shows in the window in front; the link
    // runs, answers and closes nothing: its page is read and marked seen, and the finding stays
    // open and listed.
    function test_a_link_marks_its_finding_seen_and_does_nothing_else() { // spec: QA-113, APP-020
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210"})])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        answer(core, isTool("workspaces.list"), ok({workspaces: [], next_cursor: null}))
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        wait(50)
        compare(callsOf(core, "diagnostics.seen"), [], "the panel and its list mark nothing")
        const before = core.calls.length
        panel.showFinding(f.id)
        answer(core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")])))
        compare(answer(core, isTool("diagnostics.seen"), ok({})).args, {ids: [f.id]})
        const ongoing = Object.assign({}, f, {state: "ongoing"})
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "ongoing", was: "new"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(ongoing, [])))
        answer(core, isTool("diagnostics.findings"), ok({findings: [ongoing]}))
        tryVerify(() => panel.findingDetail.finding.state === "ongoing", 5000)
        compare(core.calls.slice(before).map(c => c.name)
                .filter(n => !/^diagnostics\.(finding|findings|recent|seen)$/.test(n)), [], "it reads, and marks seen")
        compare(callsOf(core, "diagnostics.seen").length, 1)
        verify(panel.findingDetail.findingOpen, "still open")
        verify(findingRows(panel).some(r => r.findingId === f.id), "and listed")
    }

    // A link to the list opens no finding and marks none; one you left open stays open, and is
    // seen when it comes back while its page is up.
    function test_a_link_to_the_list_shows_the_list() { // spec: APP-020, QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210"})])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        panel.showFinding("")
        tryVerify(() => inView(panel, panel.findingsList), 5000)
        compare(callsOf(core, "diagnostics.finding"), [])
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryVerify(() => panel.findingDetail.finding !== null, 5000)
        panel.showFinding("")
        compare(panel.selectedFinding, f.id, "it stays open")
        wait(1100)
        compare(callsOf(core, "diagnostics.seen"), [], "a new one only listed isn't seen")
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "ongoing"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back"}), [])))
        compare(answer(core, isTool("diagnostics.seen"), ok({})).args, {ids: [f.id]})
    }

    // A finding no longer kept, or an id somebody made up: the list, and one plain line without
    // the id. Only its read was sent. The line goes with the next finding opened.
    function test_a_link_to_a_finding_no_longer_kept_says_so() { // spec: APP-020, QA-113, QA-050
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const before = core.calls.length
        panel.showFinding("F-0fffff")
        const unknown = failed({code: "diagnostics.finding_unknown", message: "Diagnostics holds no finding with that id"})
        answer(core, isTool("diagnostics.finding"), unknown)
        const line = "The finding you opened is no longer kept."
        tryVerify(() => shows(panel.findingsList, line), 5000, texts(panel.findingsList).join(" | "))
        verify(!panel.findingDetail.visible, "no empty page")
        tryVerify(() => inView(panel, panel.findingsList), 5000)
        verifyPlainWords(texts(panel.findingsList).concat(texts(panel.statusLine)), ["finding_unknown"])
        compare(core.calls.slice(before).map(c => c.name), ["diagnostics.finding"])
        panel.findingsList.selected(f.id)
        verify(!shows(panel.findingsList, line), "you opened another")
        verify(!shows(panel.findingDetail, "F-0fffff"), texts(panel.findingDetail).join(" | "))

        // An answer that comes late says nothing of the finding open by then.
        const late = nextCall(core, isTool("diagnostics.finding"))
        panel.showFinding("F-0a1b2d")
        answered[late.id] = true
        core.respond(late.id, unknown)
        wait(0)
        compare(panel.selectedFinding, "F-0a1b2d")
        verify(!shows(panel.findingsList, line) && !shows(panel.findingDetail, "F-0fffff"), texts(panel).join(" | "))
    }

    // The line that a finding is no longer kept goes when the panel stops being shown; a link that
    // opens the hidden panel on such a finding still says it.
    function test_the_no_longer_kept_line_goes_with_the_panel() { // spec: APP-020, QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [Shapes.finding({state: "ongoing"})])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const unknown = failed({code: "diagnostics.finding_unknown", message: "Diagnostics holds no finding with that id"})
        const line = "The finding you opened is no longer kept."
        panel.showFinding("F-0fffff")
        answer(core, isTool("diagnostics.finding"), unknown)
        tryVerify(() => shows(panel.findingsList, line), 5000, texts(panel.findingsList).join(" | "))
        panel.visible = false
        tryVerify(() => !panel.shown, 5000, "hidden")
        panel.visible = true
        tryVerify(() => panel.shown, 5000, "shown again")
        verify(!shows(panel.findingsList, line), "it went with the panel")

        panel.visible = false
        tryVerify(() => !panel.shown, 5000, "hidden again")
        panel.visible = true
        panel.showFinding("F-0ffffe")
        answer(core, isTool("diagnostics.finding"), unknown)
        tryVerify(() => panel.shown && shows(panel.findingsList, line), 5000, "a link says it")
    }

    // Marking it seen failed: it is sent again once when the core is back, and after another failure
    // by the next read, never over and over by itself; marked, nothing more is sent.
    function test_a_seen_that_failed_is_sent_again() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        panel.findingsList.selected(f.id)
        const read = nextCall(core, isTool("diagnostics.finding"))
        answered[read.id] = true
        core.respond(read.id, ok(Shapes.findingDetail(f, [])))
        const seen = () => callsOf(core, "diagnostics.seen").length
        core.applyState({connection: "reconnecting"})
        answer(core, isTool("diagnostics.seen"), {status: "error", error: Shapes.unreachable("notConnected")})
        wait(200)
        compare(seen(), 1, "not while the core is away")
        core.applyState({connection: "ready"})
        tryVerify(() => seen() === 2, 5000, "the core is back")
        answer(core, isTool("diagnostics.seen"), failed({code: "state.unavailable", message: "The store is busy."}))
        wait(1100)
        compare(seen(), 2, "not by itself")
        const again = () => {
            core.emit("diagnostics", "event", {kind: "failure", finding: f.id})
            answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        }
        again()
        tryVerify(() => seen() === 3, 5000, "the next read")
        answer(core, isTool("diagnostics.seen"), ok({}))
        wait(1100)
        again()
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready"})
        wait(50)
        compare(seen(), 3, "marked")
    }

    // A link under the open bundle preview: the keyboard ends in the preview, never in the
    // figures it covers, wherever it was.
    function test_a_link_under_the_preview_keeps_the_keyboard_in_it() { // spec: APP-020, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-link"))))
        const preview = t.panel.bundlePreview
        const inPreview = why => tryVerify(() => holds(preview, t.panel.Window.window.activeFocusItem), 5000,
                                           why + ": " + t.panel.Window.window.activeFocusItem)
        tryVerify(() => preview.opened, 5000)
        inPreview("opened")
        for (const id of ["F-0a1b2c", "F-0a1b2c", ""]) {
            link(t.shell, id)
            inPreview("a link to \"" + id + "\"")
        }
        focusField(t)
        link(t.shell, "F-0a1b2d")
        inPreview("from another panel")
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        link(t.shell, "")
        inPreview("from behind a tab")
        t.dock.isFloating = true
        tryVerify(() => t.panel.Window.window && t.panel.Window.window !== t.shell && t.panel.isOnScreen, 5000, "floating")
        t.shell.requestActivate()
        tryVerify(() => t.shell.active, 5000)
        link(t.shell, "F-0a1b2c")
        tryVerify(() => t.panel.Window.window.active, 5000)
        inPreview("floating")
        t.dock.isFloating = false
        tryVerify(() => !t.dock.isFloating && t.panel.Window.window === t.shell, 5000)
        t.shell.destroy()
        wait(100)
    }

    // The same with the window left while typing in another panel, as when a notification is
    // clicked over another program: back in the window, the preview has the keyboard, with
    // Diagnostics beside the field or behind a tab.
    function test_a_link_while_away_gives_the_preview_the_keyboard() { // spec: APP-020, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-link-away"))))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        for (const behind of [false, true]) {
            for (const id of ["F-0a1b2c", ""]) {
                const why = "a link to \"" + id + "\"" + (behind ? ", behind a tab" : "")
                if (behind) {
                    t.shell.docks.hardware.setAsCurrentTab()
                    tryVerify(() => !t.panel.isOnScreen, 5000, why)
                }
                focusField(t)
                const other = leaveWindow(t)
                link(t.shell, id)
                comeBack(t)
                verify(t.panel.isOnScreen, why)
                tryVerify(() => holds(preview, t.shell.activeFocusItem), 5000, why + ": " + t.shell.activeFocusItem)
                other.destroy()
            }
        }
        t.shell.destroy()
        wait(100)
    }

    // With no focus asked, a link under the preview moves none.
    function test_a_link_under_the_preview_takes_no_keyboard() { // spec: APP-065, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-link-quiet"))))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        preview.discardButton.forceActiveFocus(Qt.TabFocusReason)
        for (const id of ["F-0a1b2c", ""]) {
            link(t.shell, id, {focus: false})
            verify(preview.discardButton.activeFocus, "it stays where it is in the preview: " + t.shell.activeFocusItem)
        }
        focusField(t)
        for (const id of ["F-0a1b2d", ""]) {
            link(t.shell, id, {focus: false})
            verifyTypingReaches(t, "x", "no focus asked")
        }
        t.shell.destroy()
        wait(100)
    }

    // However it was opened, a finding is marked seen only while its page shows in the window in
    // front, and else when it next does: not by a read answered behind a tab, in a minimised or
    // inactive window, under a confirmation or under the bundle's preview.
    function test_a_finding_is_seen_only_in_front() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        findingRows(panel)[0].button.click()
        const call = nextCall(core, isTool("diagnostics.finding"))
        const seen = () => callsOf(core, "diagnostics.seen").length
        panel.visible = false
        answered[call.id] = true
        core.respond(call.id, ok(Shapes.findingDetail(f, [])))
        tryVerify(() => panel.findingDetail.finding !== null, 5000)
        wait(0)
        compare(seen(), 0, "behind a tab")
        panel.visible = true
        tryVerify(() => seen() === 1, 5000, "shown again")

        const cameBack = at => {
            wait(1100)
            core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "dismissed"})
            answer(core, isTool("diagnostics.finding"),
                   ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back", last_at: at}), [])))
            tryVerify(() => panel.findingDetail.finding.last_at === at, 5000)
            wait(0)
        }
        host.visibility = Window.Minimized
        cameBack("2026-12-20T12:00:00.000Z")
        compare(seen(), 1, "minimised")
        host.visibility = Window.Windowed
        host.requestActivate()
        tryVerify(() => seen() === 2, 5000, "the window is back")

        const other = createTemporaryObject(otherWindowComponent, tc)
        other.requestActivate()
        tryVerify(() => host.activeFocusItem === null, 5000)
        cameBack("2026-12-20T12:10:00.000Z")
        compare(seen(), 2, "another window in front")
        host.requestActivate()
        tryVerify(() => seen() === 3, 5000, "this window in front again")

        OpenPrompts.count += 1
        cameBack("2026-12-20T12:20:00.000Z")
        compare(seen(), 3, "a confirmation open")
        OpenPrompts.count -= 1
        tryVerify(() => seen() === 4, 5000, "the confirmation is answered")

        cameBack("2026-12-20T12:30:00.000Z")
        tryVerify(() => seen() === 5, 5000, "it came back while its page was up")

        panel.exportButton.click()
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-over-finding"))))
        tryVerify(() => panel.bundlePreview.opened, 5000)
        cameBack("2026-12-20T13:00:00.000Z")
        compare(seen(), 5, "under the preview")
        panel.bundlePreview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => seen() === 6, 5000, "the preview is gone")

        // Back on screen by a link to another finding: that marks nothing.
        wait(1100)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "dismissed"})
        const late = nextCall(core, isTool("diagnostics.finding"))
        panel.visible = false
        answered[late.id] = true
        core.respond(late.id, ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back", last_at: "2026-12-20T14:00:00.000Z"}), [])))
        tryVerify(() => panel.findingDetail.finding.last_at === "2026-12-20T14:00:00.000Z", 5000)
        panel.visible = true
        panel.showFinding("F-0a1b2d")
        wait(50)
        compare(seen(), 6, "a link brought the panel back on another finding")
    }

    // Twenty findings, more than the view holds.
    function manyFindings() {
        return Array.from({length: 20}, (_, i) => Shapes.finding({id: "F-0b00" + (10 + i)}))
    }

    // A page scrolled out of the view, under it or over it, isn't shown: a finding that comes back
    // meanwhile is marked once its page is scrolled to.
    function test_a_finding_scrolled_out_of_view_isnt_seen() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 400
        load(core)
        const all = manyFindings()
        const f = all[0]
        loadDiagnostics(core, all)
        tryVerify(() => panel.findingsList.repeater.count === 20, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        const scroller = panel.scroller
        const seen = () => callsOf(core, "diagnostics.seen").length
        panel.showFinding(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryVerify(() => seen() === 1, 5000, "its page is in view")
        for (const [where, y, at] of [["over the view", () => scroller.contentHeight - scroller.height, "2026-12-20T12:00:00.000Z"],
                                      ["under the view", () => 0, "2026-12-20T12:10:00.000Z"]]) {
            const before = seen()
            scroller.contentY = y()
            verify(!inView(panel, panel.findingDetail), where)
            wait(1100)
            core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "dismissed"})
            answer(core, isTool("diagnostics.finding"),
                   ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back", last_at: at}), [])))
            tryVerify(() => panel.findingDetail.finding.last_at === at, 5000)
            wait(50)
            compare(seen(), before, where)
            scroller.contentY = panel.findingDetail.y - 100
            tryVerify(() => seen() === before + 1, 5000, where + ", then scrolled to")
        }
    }

    // Space on row `n`, which gets the keyboard focus first, once the list is laid out: nobody can
    // press a row that isn't drawn yet, and a press goes by where the page is.
    function pressRow(panel, n) {
        const rows = findingRows(panel)
        const row = rows[n]
        tryVerify(() => rows.every((r, i) => r.height > 0 && r.height >= r.button.height
                                             && (i === 0 || r.y >= rows[i - 1].y + rows[i - 1].height))
                        && panel.findingsList.height > rows[rows.length - 1].y + rows[rows.length - 1].height,
                  5000, "the list is laid out")
        row.button.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => row.button.activeFocus, 2000)
        keyClick(Qt.Key_Space)
    }

    // A long list: the page of the row pressed comes into view, as a link's does, and the keyboard
    // goes with it, so the next Tab goes on from the page.
    function test_a_rows_page_comes_into_view() { // spec: QA-113, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 400
        load(core)
        loadDiagnostics(core, manyFindings())
        tryVerify(() => panel.findingsList.repeater.count === 20, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        const detail = panel.findingDetail
        const row = findingRows(panel)[0]
        pressRow(panel, 0)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(row.finding, [])))
        tryVerify(() => detail.y > panel.scroller.height, 5000, "laid out under the list")
        tryVerify(() => inView(panel, detail), 5000)
        const header = find(detail, i => i.objectName === "findingPage").header
        tryVerify(() => header.activeFocus, 5000, "the keyboard: " + host.activeFocusItem)
        verify(inView(panel, header))
        keyClick(Qt.Key_Tab)
        verify(holds(detail, host.activeFocusItem), "Tab goes on in the page: " + host.activeFocusItem)
        verify(inView(panel, host.activeFocusItem))
    }

    // A short list, its page under it in view: rows are pressed one after another, and neither the
    // list nor the keyboard moves.
    function test_a_page_in_view_leaves_the_list_where_it_is() { // spec: QA-113, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 700
        load(core)
        loadDiagnostics(core, manyFindings().slice(0, 3))
        tryVerify(() => panel.findingsList.repeater.count === 3, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        for (const n of [0, 1, 2]) {
            const row = findingRows(panel)[n]
            pressRow(panel, n)
            answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(row.finding, [])))
            tryVerify(() => panel.findingDetail.finding && panel.findingDetail.finding.id === row.findingId, 5000)
            wait(50)
            compare(panel.scroller.contentY, 0, "row " + n)
            verify(inView(panel, panel.findingDetail))
            verify(row.button.activeFocus, "row " + n + ", the keyboard: " + host.activeFocusItem)
        }
    }

    // The panel in the window in front with `count` findings, the first one's row pressed.
    function pressedFirstRow(count) {
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 400
        load(core)
        const all = manyFindings().slice(0, count)
        loadDiagnostics(core, all)
        tryVerify(() => panel.findingsList.repeater.count === count, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        const finding = findingRows(panel)[0].finding
        pressRow(panel, 0)
        return {core: core, panel: panel, host: host, all: all, finding: finding}
    }

    // The list read again: its rows are made anew, and the one that had the keyboard gets it back.
    function rereadList(s) {
        const old = findingRows(s.panel)[0].button
        verify(old.activeFocus, "the keyboard is on the row: " + s.host.activeFocusItem)
        const other = s.all.find(f => f.id !== s.finding.id)
        s.core.emit("diagnostics", "event", {kind: "finding_changed", finding: other.id, state: "ongoing", was: "new"})
        answer(s.core, isTool("diagnostics.findings"),
               ok({findings: s.all.map(f => f === other ? Object.assign({}, f, {state: "ongoing"}) : f)}))
        tryVerify(() => {
            const row = findingRows(s.panel).find(r => r && r.findingId === s.finding.id)
            return row && row.button !== old && row.button.activeFocus
        }, 5000, "the new row has the keyboard: " + s.host.activeFocusItem)
    }

    // You read down a page while the list is read again, as it is once the finding is marked seen:
    // the view stays. Tab then moves the focus, and the view with it.
    function test_a_list_read_again_leaves_the_view() { // spec: QA-113, APP-156
        const s = pressedFirstRow(3)
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(s.finding, [])))
        answer(s.core, isTool("diagnostics.seen"), ok({}))
        s.panel.scroller.contentY = 260
        rereadList(s)
        compare(s.panel.scroller.contentY, 260)
        verify(!inView(s.panel, s.host.activeFocusItem))
        keyClick(Qt.Key_Tab)
        verify(holds(s.panel.findingsList, s.host.activeFocusItem), "the next row: " + s.host.activeFocusItem)
        verify(inView(s.panel, s.host.activeFocusItem), "a move of the focus scrolls to it")
    }

    // The list read again before the pressed row's finding is there: its page stays in view, and
    // gets the keyboard as ever.
    function test_a_list_read_again_leaves_the_page_waited_for() { // spec: QA-113, APP-156
        const s = pressedFirstRow(20)
        const detail = s.panel.findingDetail
        tryVerify(() => detail.y > s.panel.scroller.height && inView(s.panel, detail), 5000)
        rereadList(s)
        verify(inView(s.panel, detail))
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(s.finding, [])))
        const header = find(detail, i => i.objectName === "findingPage").header
        tryVerify(() => header.activeFocus, 5000, "the keyboard: " + s.host.activeFocusItem)
    }

    // Another window in front and back again, before the pressed row's finding is there.
    function test_a_window_brought_back_leaves_the_view() { // spec: QA-113, APP-156
        const s = pressedFirstRow(20)
        const detail = s.panel.findingDetail
        tryVerify(() => detail.y > s.panel.scroller.height && inView(s.panel, detail), 5000)
        const other = createTemporaryObject(otherWindowComponent, tc)
        other.requestActivate()
        tryVerify(() => s.host.activeFocusItem === null, 5000)
        s.host.requestActivate()
        tryVerify(() => findingRows(s.panel)[0].button.activeFocus, 5000)
        verify(inView(s.panel, detail))
    }

    // A row pressed with the page's heading in view, whose finding is no longer kept: the line that
    // says so is at the top of the list, and comes into view.
    function test_a_row_no_longer_kept_says_so_in_view() { // spec: QA-113
        const s = pressedFirstRow(20)
        s.host.height = 700
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(s.finding, [])))
        const detail = s.panel.findingDetail
        tryVerify(() => detail.finding !== null && detail.y > s.panel.scroller.height, 5000)
        s.panel.scroller.contentY = detail.y - 300
        const y = s.panel.scroller.contentY
        pressRow(s.panel, 19)
        compare(s.panel.scroller.contentY, y, "the page is in view")
        answer(s.core, isTool("diagnostics.finding"),
               failed({code: "diagnostics.finding_unknown", message: "Diagnostics holds no finding with that id"}))
        const line = find(s.panel.findingsList, i => i.objectName === "goneLine")
        tryVerify(() => line.visible, 5000)
        tryVerify(() => inView(s.panel, line), 5000)
    }

    // The link's finding comes into view as the panel fills, until you scroll: then it stays
    // where you put it.
    function test_a_links_finding_stays_in_view_until_you_scroll() { // spec: APP-020
        const core = makeCore()
        const panel = makePanel(core)
        panel.Window.window.height = 400
        panel.showFinding("F-0a1b2c")
        load(core)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Shapes.finding(), [])))
        loadDiagnostics(core, Shapes.quietFindings())
        tryVerify(() => panel.findingsList.repeater.count === 5, 5000)
        tryVerify(() => inView(panel, panel.findingDetail), 5000, "under the list that came later")
        verify(panel.scroller.contentY > 0)
        panel.scroller.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Home)
        compare(panel.scroller.contentY, 0)
        wait(1100)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: "F-0a1b30", state: "dismissed", was: "came_back"})
        answer(core, isTool("diagnostics.findings"), ok({findings: Shapes.quietFindings().slice(2)}))
        tryVerify(() => panel.findingsList.repeater.count === 3, 5000)
        wait(50)
        compare(panel.scroller.contentY, 0, "where you scrolled to")
    }

    function test_no_score_anywhere() { // spec: QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui"})])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        for (const t of ownTexts(panel))
            verify(!/score|rating|health of \d|\d+ ?%|\d+ ?\/ ?(10|100)\b/i.test(t), "no score: " + t)
    }

    function test_findings_by_keyboard_with_their_names() { // spec: APP-156, QA-113
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core)
        const f = Shapes.finding()
        const info = Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui"})], null, [info])
        tryVerify(() => panel.findingsList.repeater.count === 2 && panel.suggestedSetup.visible, 5000)
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        const row = findingRows(panel).find(r => r.findingId === f.id)
        row.button.forceActiveFocus(Qt.TabFocusReason)
        verify(row.button.activeFocus)
        keyClick(Qt.Key_Return)
        compare(panel.selectedFinding, f.id, "Enter opens it")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        // A re-read keeps the keyboard on its row.
        core.emit("diagnostics", "event", {kind: "failure", code: "store.orphan", place: f.place, finding: f.id, message: "Again."})
        answer(core, isTool("diagnostics.findings"), ok({findings: [Object.assign({}, f, {occurrences: 2}),
                                                                     Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui"})]}))
        tryVerify(() => shows(panel.findingsList, "2 times"), 5000)
        tryVerify(() => findingRows(panel).find(r => r.findingId === f.id).button.activeFocus, 5000, "the focus stays on its row")
        const name = LilShim.accessibleOf(findingRows(panel).find(r => r.findingId === f.id).button).name
        verify(name.indexOf("needs you") >= 0 && name.indexOf("at a workspace") >= 0, name)
        wait(100)
        compare(walk.report(panel), [])
    }

    function test_suggested_setup_asks_first_and_hides_when_ok() { // spec: QA-112
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [], null, [Shapes.checkInfo({state: "ok"})])
        tryVerify(() => panel.checksRead.loaded, 5000)
        verify(!panel.suggestedSetup.visible, "hidden while the check is ok")
        core.emit("diagnostics", "event", {kind: "check_ran", check: "claude.rules", state: "info"})
        answer(core, isTool("diagnostics.checks"), ok({checks: [Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})]}))
        tryVerify(() => panel.suggestedSetup.visible, 5000)
        verify(shows(panel.suggestedSetup, Shapes.claudeRulesSuggestion().text))
        compare(panel.findingsList.repeater.count, 0, "no finding is opened")
        compare(panel.statusLine.line, "All checks pass")
        const add = button(panel.suggestedSetup, "Add the Claude Code rules")
        verify(add, "its one button")
        add.click()
        const call = answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_2", retry_token: "rt",
                                                                                        expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        compare(call.args, {check: "claude.rules", fix: "claude_rules"})
        tryVerify(() => shows(panel.suggestedSetup, "Waiting for your answer in Confirmations: the confirmation lists what 'Add the Claude Code rules' adds, and nothing is added unless you approve it."), 5000)
        verifyPlainWords(texts(panel.suggestedSetup), ["check.claude.rules"])
        // An expired confirmation: the line goes, and the suggestion stays.
        core.emit("confirmations", "event", {kind: "expired", confirmation: {id: "cf_2", state: "expired"}})
        tryVerify(() => !shows(panel.suggestedSetup, "Waiting for your answer"), 5000, texts(panel.suggestedSetup).join(" | "))
        verify(panel.suggestedSetup.visible)
        // Approved, the check runs again: ok, and the section goes.
        wait(1100)
        core.emit("diagnostics", "event", {kind: "check_ran", check: "claude.rules", state: "ok"})
        answer(core, isTool("diagnostics.checks"), ok({checks: [Shapes.checkInfo({state: "ok"})]}))
        tryVerify(() => !panel.suggestedSetup.visible, 5000)
    }

    function test_another_finding_opened_has_its_buttons_on() { // spec: QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        const g = Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210", state: "ongoing"})
        loadDiagnostics(core, [f, g])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        const putBack = Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [putBack])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        panel.findingDetail.fixRepeater.itemAt(0).click()
        const out = nextCall(core, isTool("diagnostics.fix"))
        verify(!panel.findingDetail.fixRepeater.itemAt(0).enabled, "off while its fix runs")
        // Another finding opened while that fix is still out.
        panel.findingsList.selected(g.id)
        answer(core, c => c.name === "diagnostics.finding" && c.args.id === g.id, ok(Shapes.findingDetail(g, [putBack])))
        tryVerify(() => panel.findingDetail.finding && panel.findingDetail.finding.id === g.id, 5000)
        tryVerify(() => panel.findingDetail.fixRepeater.count === 1 && panel.findingDetail.fixRepeater.itemAt(0).enabled, 5000,
                  "its buttons are on")
        // The first finding's fix ends: nothing of it shows on this one.
        answered[out.id] = true
        verify(core.respond(out.id, ok(Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done"))))
        wait(100)
        verify(!shows(panel.findingDetail, "Done: Put the orphan back."), texts(panel.findingDetail).join(" | "))
        verify(panel.findingDetail.fixRepeater.itemAt(0).enabled)
    }

    // --- Fix round 1: errors with their pages, plain words, answers that end ------------------

    // QA-111: a read the panel shows failing shows its error's page, folded: the status line's
    // findings read and a card's read alike.
    function test_a_read_error_shows_its_page() { // spec: QA-111, QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"telemetry.snapshot": failed({code: "state.unavailable", message: "The state database is busy."})})
        answer(core, isTool("diagnostics.findings"), failed({code: "state.unavailable", message: "The state database is busy."}))
        answer(core, isTool("diagnostics.health"), ok(Shapes.diagnosticsHealth()))
        answer(core, isTool("diagnostics.checks"), ok({checks: [Shapes.checkInfo()]}))
        const page = core.explanationPage("state.unavailable")
        verify(page && page.happened !== "", "the page the suite ships")
        const line = panel.statusLine.errorLine
        tryVerify(() => line.visible && line.text === "The state database is busy.", 5000, line.text)
        verify(line.page.visible && !line.page.expanded, "its page, folded")
        line.page.header.click()
        tryVerify(() => shows(panel.statusLine, "What happened: " + page.happened), 5000, texts(panel.statusLine).join(" | "))
        verifyPlainWords(texts(panel.statusLine), ["state.unavailable"])
        // A card's read: the telemetry summary's.
        const cardPage = find(panel.telemetry, i => i.objectName === "errorPage" && i.visible)
        verify(cardPage, "the card's error has its page")
        verify(shows(panel.telemetry, "The state database is busy."))
    }

    // The newest read of the findings failed: the line keeps its words (QA-116's three forms) but
    // isn't shown as good, the error says why, nothing claims that no finding is open, and the
    // panel reads again by itself.
    function test_a_failed_reread_isnt_shown_as_all_clear() { // spec: QA-116, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [])
        tryCompare(panel.statusLine, "line", "All checks pass", 5000)
        const line = find(panel.statusLine, i => i.objectName === "statusLine")
        verify(Qt.colorEqual(line.color, Theme.ok))
        const none = "Nothing is open: Diagnostics has found no problem."
        verify(shows(panel.findingsList, none))
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: "F-0a1b2c", state: "new", was: null})
        answer(core, isTool("diagnostics.findings"), failed({code: "state.unavailable", message: "The state database is busy."}))
        const error = panel.statusLine.errorLine
        tryVerify(() => error.visible && error.text.indexOf("The state database is busy.") >= 0, 5000, error.text)
        verify(error.page.visible, "its page")
        compare(panel.statusLine.line, "All checks pass")
        verify(!Qt.colorEqual(line.color, Theme.ok), "not in the good colour")
        verify(!shows(panel.findingsList, none), texts(panel.findingsList).join(" | "))
        // No event follows: it reads again once its wait is over.
        answer(core, isTool("diagnostics.findings"), ok({findings: []}))
        tryVerify(() => !error.visible && Qt.colorEqual(line.color, Theme.ok), 5000)
        verify(shows(panel.findingsList, none))
    }

    // Diagnostics' own health in plain words: a drop's reason as what happened, a late check
    // counted, never named by its id.
    function test_the_health_card_is_in_plain_words() { // spec: QA-117
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [], Shapes.diagnosticsHealth({
            dropped: {client_queue_full: 0, payload_too_large: 1, store_queue_full: 0},
            heartbeats: [{id: "git_floor", last_run: "2026-12-19T10:00:00.000Z", interval_s: 21600, late: true},
                         {id: "ui:image/frozen_interface", last_run: null, interval_s: 5, late: false}]}))
        tryVerify(() => panel.healthCard.health !== null, 5000)
        verify(shows(panel.healthCard, "Events dropped: 1 (1 too large to send)"), texts(panel.healthCard).join(" | "))
        verify(shows(panel.healthCard, "1 check is late"))
        verifyPlainWords(texts(panel.healthCard), ["client_queue_full", "payload_too_large", "store_queue_full", "git_floor",
                                                   "frozen_interface", "ui:image"])
    }

    // An open finding: what the panel says after an asked fix stays true whatever you answer, and
    // a fix you approved that then fails says so in words, with its error's page.
    function test_an_approved_fix_that_fails_says_why() { // spec: QA-112, QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const trash = Shapes.fixOffer("orphan_trash", "Move the orphan to the trash", true, "undoable")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [trash])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_1", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        const sent = "Waiting for your answer in Confirmations: 'Move the orphan to the trash' runs only if you approve it."
        tryVerify(() => shows(panel.findingDetail, sent), 5000, texts(panel.findingDetail).join(" | "))
        // Another fix's run, or an undo, says nothing of this one.
        core.emit("diagnostics", "event", {kind: "fix_ran", fix_run: "fr_0000000000000001", finding: f.id,
                                           fix: "orphan_put_back", result: "done"})
        wait(100)
        verify(shows(panel.findingDetail, sent))
        // Another confirmation's end says nothing of this one either.
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_9", state: "denied"}})
        wait(100)
        verify(shows(panel.findingDetail, sent))
        // Approved: the line that waited goes as the confirmation ends.
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_1", state: "approved"}})
        tryVerify(() => !shows(panel.findingDetail, sent), 5000, texts(panel.findingDetail).join(" | "))
        // It ran and failed.
        core.emit("diagnostics", "event", {kind: "fix_ran", fix_run: "fr_0000000000000002", finding: f.id,
                                           fix: "orphan_trash", result: "failed",
                                           error: {code: "diagnostics.fix_failed", message: "The trash can't be reached."}})
        const error = panel.findingDetail.fixError
        tryVerify(() => error.visible, 5000, texts(panel.findingDetail).join(" | "))
        compare(error.text, "\"Move the orphan to the trash\" didn't work. The trash can't be reached.")
        verify(!shows(panel.findingDetail, sent), "the line that waited is gone")
        verify(error.page.visible && !error.page.expanded)
        error.page.header.click()
        tryVerify(() => shows(error, "What happened: " + core.explanationPage("diagnostics.fix_failed").happened), 5000)
        // Approved again, it ran: done.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_2", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        tryVerify(() => shows(panel.findingDetail, sent) && !error.visible, 5000)
        // Denied: the line goes and nothing ran.
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_2", state: "denied"}})
        tryVerify(() => !shows(panel.findingDetail, sent), 5000, texts(panel.findingDetail).join(" | "))
        // Asked once more and approved: done.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_3", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        tryVerify(() => shows(panel.findingDetail, sent), 5000)
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_3", state: "approved"}})
        core.emit("diagnostics", "event", {kind: "fix_ran", fix_run: "fr_0000000000000003", finding: f.id,
                                           fix: "orphan_trash", result: "done"})
        tryVerify(() => shows(panel.findingDetail, "Done: Move the orphan to the trash."), 5000, texts(panel.findingDetail).join(" | "))
        verifyPlainWords(detailTexts(panel), ["store.orphan", "diagnostics.fix_failed"])
    }

    // The suggestion's button is off while its call is open: two presses ask once.
    function test_a_suggestion_is_asked_for_once() { // spec: QA-112
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [], null, [Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})])
        tryVerify(() => panel.suggestedSetup.visible, 5000)
        const add = button(panel.suggestedSetup, "Add the Claude Code rules")
        add.click()
        verify(!add.enabled, "off while it is asked")
        add.click()
        compare(callsOf(core, "diagnostics.fix").length, 1)
        answer(core, isTool("diagnostics.fix"), failed({code: "caller.not_allowed", message: "Only you can run it."}))
        verify(add.enabled, "and back")
    }

    // A suggestion you approved that didn't work says why, with its error's page; the line after
    // asking stays true whatever you answer.
    function test_a_failed_suggestion_says_why() { // spec: QA-112, QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const failedRun = {code: "diagnostics.fix_failed", message: ".claude/settings.json can't be written: it is read-only."}
        loadDiagnostics(core, [], null, [Shapes.checkInfo({state: "info",
            suggestion: Object.assign(Shapes.claudeRulesSuggestion(), {failed: failedRun})})])
        tryVerify(() => panel.suggestedSetup.visible, 5000)
        const failedLine = find(panel.suggestedSetup, i => i.objectName === "suggestionFailed")
        tryVerify(() => failedLine.visible, 5000)
        compare(failedLine.text, "The last time you approved it, \"Add the Claude Code rules\" didn't work: "
                                 + failedRun.message)
        verify(failedLine.page.visible, "its page")
        verifyPlainWords(texts(panel.suggestedSetup), ["check.claude.rules", "diagnostics.fix_failed"])
        // Refused outright: said with its page.
        button(panel.suggestedSetup, "Add the Claude Code rules").click()
        answer(core, isTool("diagnostics.fix"), failed({code: "caller.not_allowed", message: "Only you can run it."}))
        const error = find(panel.suggestedSetup, i => i.objectName === "suggestionError")
        tryVerify(() => error.visible, 5000)
        compare(error.text, "\"Add the Claude Code rules\" didn't run: Only you can run it.")
        verify(error.page.visible)
    }

    // Snooze, Dismiss and Mark as fixed: each calls its tool on the finding and says what it did.
    function test_snooze_dismiss_and_mark_as_fixed() { // spec: QA-113, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryCompare(panel.findingDetail.actionRepeater, "count", 5, 5000)
        compare([0, 1, 2, 3, 4].map(i => panel.findingDetail.actionRepeater.itemAt(i).text),
                ["Snooze for an hour", "Snooze for a day", "Snooze for a week", "Dismiss", "Mark as fixed"])
        const changed = ok({findings: [f]})
        // Snooze for a day: until a day from now, RFC 3339 UTC.
        const before = Date.now()
        button(panel.findingDetail, "Snooze for a day").click()
        const snooze = answer(core, isTool("diagnostics.snooze"), changed)
        compare(snooze.args.id, f.id)
        verify(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/.test(snooze.args.until), snooze.args.until)
        const until = new Date(snooze.args.until).getTime()
        verify(until >= before + 24 * 3600 * 1000 && until <= Date.now() + 24 * 3600 * 1000, snooze.args.until)
        tryVerify(() => shows(panel.findingDetail, "Snoozed until " + Words.when(core, snooze.args.until)
                                                   + ": it stays in the list and sends no notification until then."), 5000,
                  texts(panel.findingDetail).join(" | "))
        // Dismiss.
        button(panel.findingDetail, "Dismiss").click()
        compare(answer(core, isTool("diagnostics.dismiss"), changed).args, {id: f.id})
        tryVerify(() => shows(panel.findingDetail, "Dismissed: it comes back if it happens again."), 5000)
        // Mark as fixed.
        button(panel.findingDetail, "Mark as fixed").click()
        compare(answer(core, isTool("diagnostics.mark_fixed"), changed).args, {id: f.id})
        tryVerify(() => shows(panel.findingDetail, "Marked as fixed: Diagnostics checks that it stays fixed, "
                                                   + "and it comes back if it happens again."), 5000)
        // One that fails says so with its page.
        button(panel.findingDetail, "Dismiss").click()
        answer(core, isTool("diagnostics.dismiss"), failed({code: "params.invalid", message: "It is closed already."}))
        tryVerify(() => panel.findingDetail.fixError.visible, 5000)
        compare(panel.findingDetail.fixError.text, "It wasn't dismissed: It is closed already.")
        // A closed finding offers none of them; one being checked offers no Mark as fixed.
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "verifying", was: "ongoing"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "verifying"}), [])))
        tryVerify(() => button(panel.findingDetail, "Mark as fixed") === null, 5000)
        verify(button(panel.findingDetail, "Dismiss") !== null)
        wait(1100)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "dismissed", was: "verifying"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "dismissed"}), [])))
        tryVerify(() => button(panel.findingDetail, "Dismiss") === null, 5000)
    }

    // APP-034: what needs the core is off while it is away or doesn't answer, and back with it;
    // "Copy" and "Show in Explorer" don't need it.
    function test_the_cores_buttons_wait_for_the_core() { // spec: APP-034, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f], null, [Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})])
        tryVerify(() => panel.findingsList.repeater.count === 1 && panel.suggestedSetup.visible, 5000)
        panel.exportedPath = "C:/Users/Fake/b.zip"
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")],
                                       {fix_runs: [Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done")]})))
        const detail = panel.findingDetail
        tryVerify(() => detail.undoRepeater.count === 1, 5000)
        const needs = () => [panel.exportButton, detail.fixRepeater.itemAt(0), detail.undoRepeater.itemAt(0),
                             detail.bundleButton, button(panel.suggestedSetup, "Add the Claude Code rules")]
                            .concat([0, 1, 2, 3, 4].map(i => detail.actionRepeater.itemAt(i)))
        for (const away of ["not_answering", "reconnecting"]) {
            core.applyState({connection: away})
            for (const b of needs())
                verify(!b.enabled, away + ": " + b.text)
            verify(detail.copyIdButton.enabled && panel.explorerButton.enabled, away)
            core.applyState({connection: "ready"})
            for (const b of needs())
                verify(b.enabled, "ready: " + b.text)
        }
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-away-core")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        core.applyState({connection: "not_answering"})
        verify(!preview.confirmSaveButton.enabled && !preview.fullForm.enabled)
        verify(preview.backButton.enabled && preview.chooseButton.enabled)
        core.applyState({connection: "ready"})
        verify(preview.confirmSaveButton.enabled && preview.fullForm.enabled)
    }

    // A button that goes with what it did (Dismiss, Undo, a check's "Stop waiting") leaves the
    // keyboard on the page's heading, and what it did is told to a screen reader.
    function test_an_action_leaves_the_keyboard_on_the_page() { // spec: APP-156, QA-114
        const start = (over, fixes) => {
            answered = {}
            const core = makeCore()
            const panel = makePanel(core)
            load(core)
            const f = Shapes.finding({state: "ongoing"})
            loadDiagnostics(core, [f])
            tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
            const win = panel.Window.window
            win.requestActivate()
            tryVerify(() => win.active, 5000)
            panel.findingsList.selected(f.id)
            answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes, over)))
            tryVerify(() => panel.findingDetail.finding !== null && panel.findingDetail.fixRepeater.count === fixes.length, 5000)
            return {core: core, detail: panel.findingDetail, f: f, win: win}
        }
        const press = button => {
            button.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => button.activeFocus, 2000, button.text + " has the focus")
            keyClick(Qt.Key_Space)
        }
        const onHeading = (s, why) => {
            const header = find(s.detail, i => i.objectName === "findingPage").header
            tryVerify(() => header.activeFocus && header.visible, 5000, why + ": " + s.win.activeFocusItem)
        }
        const putBack = Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")

        let s = start({}, [])
        const told = []
        s.detail.announced.connect(text => told.push(text))
        press(button(s.detail, "Dismiss"))
        answer(s.core, isTool("diagnostics.dismiss"), failed({code: "params.invalid", message: "It is busy."}))
        tryVerify(() => button(s.detail, "Dismiss").activeFocus, 2000, "it stays, with the focus")
        keyClick(Qt.Key_Space)
        answer(s.core, isTool("diagnostics.dismiss"), ok({}))
        answer(s.core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(Object.assign({}, s.f, {state: "dismissed"}), [])))
        onHeading(s, "Dismiss is gone")
        compare(told, ["It wasn't dismissed: It is busy.", "Dismissed: it comes back if it happens again."])

        const run = Shapes.fixRun("fr_0123456789abcdef", "F-0a1b2c", "orphan_put_back", "done")
        s = start({fix_runs: [run]}, [putBack])
        press(s.detail.undoRepeater.itemAt(0))
        answer(s.core, isTool("diagnostics.undo"), ok({}))
        answer(s.core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(s.f, [putBack], {fix_runs: [Object.assign({}, run, {result: "undone"})]})))
        onHeading(s, "Undo is gone")

        s = start({}, [Shapes.fixOffer("run_check_again", "Run the check again", false, "none")])
        s.detail.slowWaitMs = 100
        press(s.detail.fixRepeater.itemAt(0))
        tryVerify(() => s.detail.slowLine.visible, 5000)
        press(s.detail.slowLine.button)
        onHeading(s, "Stop waiting is gone")
    }

    // A snoozed finding still counts (Appendix M "The status line"; QA-113: it waits behind the
    // count, sending no notification), and the outcome says just that: snooze one of two that
    // need you and the status line still says two.
    function test_a_snoozed_finding_still_counts_and_the_outcome_says_so() { // spec: QA-113, QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const a = Shapes.finding({state: "ongoing"})
        const b = Shapes.finding({id: "F-0a1b2d", code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        loadDiagnostics(core, [a, b])
        answer(core, isTool("workspaces.list"), ok({workspaces: [], next_cursor: null}))
        tryCompare(panel.statusLine, "line", "2 things need you", 5000)
        panel.findingsList.selected(a.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(a, [])))
        tryCompare(panel.findingDetail.actionRepeater, "count", 5, 5000)
        button(panel.findingDetail, "Snooze for a day").click()
        const until = "2026-12-21T10:00:00.000Z"
        const snoozed = Object.assign({}, a, {state: "snoozed", snoozed_until: until})
        const call = answer(core, isTool("diagnostics.snooze"), ok({findings: [snoozed]}))
        const said = "Snoozed until " + Words.when(core, call.args.until)
                     + ": it stays in the list and sends no notification until then."
        tryVerify(() => shows(panel.findingDetail, said), 5000, texts(panel.findingDetail).join(" | "))
        // The core says it changed; the list is read again with it snoozed.
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: a.id, state: "snoozed", was: "ongoing"})
        answer(core, isTool("diagnostics.findings"), ok({findings: [snoozed, b]}))
        tryVerify(() => shows(panel.findingsList, "Snoozed until"), 5000, texts(panel.findingsList).join(" | "))
        compare(panel.statusLine.line, "2 things need you")
        verify(shows(panel.findingDetail, said), "the outcome still stands: " + texts(panel.findingDetail).join(" | "))
    }

    // The list's details: one heading per group even with a caused finding of another code
    // between two of it, each workspace by its name, each row starting with a capital, the
    // opened finding's first sentence said once there, and a finding seen again each time it
    // comes back.
    function test_the_lists_words_read_well() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const a = Shapes.finding()
        const b = Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210"})
        const caused = Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans",
                                       caused_by: a.id})
        const quiet = Shapes.finding({id: "F-0a1b2e", code: "confirm.denied", place: "process:lil-core", needs_you: false,
                                      state: "ongoing"})
        loadDiagnostics(core, [quiet, b, caused, a])
        answer(core, isTool("workspaces.list"), ok({workspaces: [
            {id: "0123456789abcdef", path: "D:/art/sketchbook", name: "Sketchbook", default: true, served: true, missing: false},
            {id: "fedcba9876543210", path: "D:/art/harbor", name: "Harbor", default: false, served: false, missing: false}],
            next_cursor: null}))
        tryVerify(() => panel.findingsList.repeater.count === 4, 5000)
        compare(findingRows(panel).map(r => r.findingId), [a.id, caused.id, b.id, quiet.id])
        const shown = []
        const walkItem = i => {
            if (i.visible && i.objectName === "groupHeading")
                shown.push(i.text)
            for (let n = 0; n < i.children.length; ++n)
                walkItem(i.children[n])
        }
        walkItem(panel.findingsList)
        compare(shown, [Words.findingTitle(core, "store.orphan"), Words.findingTitle(core, "confirm.denied")],
                "store.orphan's heading once")
        tryVerify(() => shows(panel.findingsList, "Needs you · the Sketchbook workspace · New"), 5000,
                  texts(panel.findingsList).join(" | "))
        verify(shows(panel.findingsList, "the Harbor workspace"), texts(panel.findingsList).join(" | "))
        verify(shows(panel.findingsList, "The core · Ongoing"), "a row starts with a capital")
        // The opened finding: its first sentence once in the card.
        panel.findingsList.selected(a.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(a, [])))
        compare(nextCall(core, isTool("diagnostics.seen")).args, {ids: [a.id]})
        answered[nextCall(core, isTool("diagnostics.seen")).id] = true
        const title = Words.findingTitle(core, "store.orphan")
        tryCompare(panel.findingDetail, "title", title, 5000)
        compare(texts(panel.findingDetail).filter(t => t.indexOf(title) >= 0), [title], "said once, as the title")
        verify(shows(panel.findingDetail, "At the Sketchbook workspace"))
        // Seen, then back: seen again.
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: a.id, state: "ongoing", was: "new"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, a, {state: "ongoing"}), [])))
        wait(1100)
        const back = Object.assign({}, a, {state: "came_back", last_at: "2026-12-20T11:00:00.000Z", occurrences: 2})
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: a.id, state: "came_back", was: "ongoing"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(back, [])))
        compare(nextCall(core, isTool("diagnostics.seen")).args, {ids: [a.id]}, "seen again once it came back")
    }

    // Owner-facing words name no code (`x.y_z`), no raw place, no finding id and no tool, job or
    // fix id: the rule of `no_ask_names_a_code_a_place_or_an_id`, for everything the owner reads.
    // A path is a value the owner may need (a model file, a folder, an orphan's files): a word that
    // starts at a drive or at one of `pathRoots` is checked for ids only, as its folder names are the
    // owner's own. Any other word with a `/` or `\` is checked whole and part by part. A file name
    // with one of `fileTypes` is a value too. Exempt: a setting of suite.toml, a missing model's
    // name in the registry ("registered as '<name>' in registry/models.yaml"), and the event log's
    // raw rows, a log viewer folded under its label, skipped by `ownerWords` even when it is open.
    readonly property var fileTypes: ["json", "toml", "yaml", "png", "jpg", "zip", "safetensors", "ckpt", "gguf",
                                      "pt", "pth", "exe", "glb", "psd"]
    // A workspace's projects folder, and the models root's folders the models report lists under.
    readonly property var pathStart: /^[^A-Za-z0-9]*(?:[A-Za-z]:[\\\/]|(?:projects|checkpoints|loras|vae)[\\\/])/

    function verifyNoIds(list, state) {
        const hits = []
        for (const t0 of list) {
            const t = String(t0).replace(/[\u200E\u2068\u2069\uFEFF\u200B]/g, "")
            // A raw place: its kind and a colon with its value right after it (not a colon and a
            // space, as words have).
            for (const raw of ["workspace:", "process:", "check:", "qml:", "engine:", "volume:"]) {
                if (new RegExp(raw + "\\S").test(t))
                    hits.push(raw + " in: " + t)
            }
            if (/\bF-[0-9a-f]{6}\b/.test(t))
                hits.push("a finding id in: " + t)
            // A setting of suite.toml (`[section] key`) and a model's own name in the registry are
            // values you may need.
            const kept = t.replace(/\[[a-z_]+\] [a-z_]+ in suite\.toml/g, "")
                .replace(/registered as '[^']*' in registry\/models\.yaml/g, "")
                .split(/\s+/)
            // An id is matched inside every word, a path's parts included.
            if (/\b(fr|cf|j|ws)_[0-9a-z]{3,}\b/.test(kept.join(" ").replace(/[\/\\]/g, " ")))
                hits.push("an id in: " + t)
            // A path from a drive or from a known folder holds your own names (a workspace's
            // folders, a model's file): only its ids are checked. Any other word is checked whole
            // and part by part.
            const words = kept.filter(w => !pathStart.test(w)).join(" ").replace(/[\/\\]/g, " ")
            const named = (words.match(/\b[a-z][a-z0-9_]*(\.[a-z0-9_]+)+\b/g) || [])
                .concat(words.match(/\b[a-z][a-z0-9]*_[a-z0-9_]+\b/g) || [])
                .filter(m => fileTypes.indexOf(m.slice(m.lastIndexOf(".") + 1)) < 0)
            if (named.length > 0)
                hits.push(named.join(", ") + " in: " + t)
        }
        compare(hits, [], state + ": a code, a place or an id:\n" + hits.join("\n"))
    }

    // What the owner reads under `item`: every drawn text, and every accessible name and
    // description set on a visible item, and every tooltip's text; but for the items of `skip`.
    function ownerWords(item, skip) {
        const out = []
        const walkItem = i => {
            if (!i.visible || (skip && skip.indexOf(i) >= 0))
                return
            if (typeof i.text === "string" && typeof i.lineCount === "number" && i.text !== "")
                out.push(i.text)
            const a = LilShim.accessibleOf(i)
            if (a && a.name)
                out.push(String(a.name))
            // accessibleOf gives no description: the attached Accessible does.
            if (i.Accessible && i.Accessible.description)
                out.push(String(i.Accessible.description))
            if (i.ToolTip && i.ToolTip.text)
                out.push(String(i.ToolTip.text))
            for (let n = 0; n < i.children.length; ++n)
                walkItem(i.children[n])
        }
        walkItem(item)
        return out
    }

    // The whole panel as the owner reads it, the event log's raw rows aside (and folded), and the
    // opened finding's id line, which says its id and nothing else.
    function panelWords(panel) {
        verify(!panel.log.rawEvents.expanded, "the raw events are folded")
        const detail = panel.findingDetail
        if (detail.idLine.visible)
            compare(detail.idLine.text, "Finding ID: " + detail.findingId)
        return ownerWords(panel, [panel.log.rawEvents, detail.idLine])
    }

    // A confirmation `view` opened in the Confirmations panel: its card and dialog as you read them.
    function confirmationWords(view) {
        answered = {}
        const core = makeCore()
        const host = createTemporaryObject(confirmationsComponent, tc, {core: core})
        tryVerify(() => core.calls.some(c => c.kind === "appCall" && c.name === "app/confirmations.list"), 5000)
        Confirm.answerLists(core, [view], [])
        tryVerify(() => host.panel.list.loaded, 5000)
        const card = ownerWords(host.panel.cardRepeater.itemAt(0))
        host.panel.showConfirmation(view.id)
        tryVerify(() => host.panel.dialogPopup.opened, 5000)
        wait(100)
        return card.concat(ownerWords(host.panel.dialogPopup.contentItem))
    }

    // Every text the panel renders, in every state its grabs show (grab_diagnostics.qml), the Grid's
    // cards with them, and the confirmations its buttons ask: nothing names a code, a place or an id.
    function test_no_owner_text_names_a_code_a_place_or_an_id() { // spec: QA-111, QA-113, QA-116, APP-115
        const fresh = over => {
            // A new core numbers its calls from the start again.
            answered = {}
            const core = makeCore()
            const panel = makePanel(core, {shell: fakeShellComponent.createObject(tc)})
            load(core, over)
            for (let i = 0; i < 24; ++i)
                core.emit("diagnostics", "event", {kind: "error", code: "store.io", tool: "asset.get", job_id: "j_0000000000000004"})
            return {core: core, panel: panel}
        }
        // ok: every card of the Grid loaded, a model listed and one missing, and the event log full.
        let s = fresh({"models.report": ok(report({
            models: [{path: "checkpoints\\example-xl.safetensors", size: 6938000000, sha256: "aa", family: "sdxl", states: [],
                      model_id: "m_xl", model_name: "Example XL", untrusted: true}],
            missing: [{model_id: "m_gone", model_name: "Gone model", sha256: "cc"}]}))})
        loadDiagnostics(s.core, [])
        tryCompare(s.panel.statusLine, "line", "All checks pass", 5000)
        tryVerify(() => s.panel.log.view.count > 0 && shows(s.panel.models, "registered as 'm_gone' in registry/models.yaml"), 5000)
        verifyNoIds(panelWords(s.panel), "ok")
        // problems: recent errors and engine troubles, Diagnostics not answering yet.
        answered = {}
        const problems = makeCore()
        const panel = makePanel(problems, {shell: fakeShellComponent.createObject(tc)})
        load(problems, {
            "engines.status": ok({engines: [comfy({state: "unreachable"})]}),
            "diagnostics.recent": ok({errors: [
                {code: "comfyui.out_of_memory", count: 3, first_at: "2026-10-30T09:00:00Z", last_at: "2026-10-30T10:00:00Z",
                 last_message: "ComfyUI ran out of GPU memory, also on 2 retries.", last_tool: "comfy.prompt",
                 last_job_id: "j_0123456789abcdef"},
                {code: "store.io", count: 1, first_at: "2026-10-30T08:00:00Z", last_at: "2026-10-30T08:00:00Z",
                 last_message: "The file couldn't be written.", last_tool: "asset.get"}]})})
        tryVerify(() => panel.errors.rows.length === 2, 5000)
        verify(shows(panel.findingsList, "Diagnostics hasn't answered yet"), texts(panel.findingsList).join(" | "))
        verifyNoIds(panelWords(panel), "problems")
        // findings-some
        s = fresh()
        loadDiagnostics(s.core, Shapes.quietFindings())
        answer(s.core, isTool("workspaces.list"), ok({workspaces: Shapes.quietWorkspaces(), next_cursor: null}))
        tryVerify(() => s.panel.findingsList.repeater.count === 5 && shows(s.panel.findingsList, "Sketchbook"), 5000)
        verifyNoIds(panelWords(s.panel), "findings-some")
        // finding-open, its page unfolded
        const f = Shapes.quietFindings()[2]
        s.panel.findingsList.selected(f.id)
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.quietDetail(f)))
        tryVerify(() => s.panel.findingDetail.fixRepeater.count === 2, 5000)
        verifyNoIds(panelWords(s.panel), "finding-open")
        // health-card, every reason and a late check with its finding
        s = fresh()
        loadDiagnostics(s.core, [Shapes.finding({id: "F-0a1b31", code: "diagnostics.heartbeat_missed", place: "process:lil-core"})],
                        Shapes.diagnosticsHealth({
            dropped: {client_queue_full: 1, payload_too_large: 2, store_queue_full: 3}, clock_jumps: 1,
            heartbeats: [{id: "git_floor", last_run: "2026-12-19T10:00:00.000Z", interval_s: 21600, late: true}]}))
        tryVerify(() => s.panel.healthCard.health !== null, 5000)
        verifyNoIds(panelWords(s.panel), "health-card")
        // suggested-setup, and its failed run
        s = fresh()
        loadDiagnostics(s.core, [], null, [Shapes.checkInfo({state: "info", suggestion: Object.assign(Shapes.claudeRulesSuggestion(),
            {failed: {code: "diagnostics.fix_failed", message: ".claude/settings.json can't be written: it is read-only."}})})])
        tryVerify(() => s.panel.suggestedSetup.visible, 5000)
        verifyNoIds(panelWords(s.panel), "suggested-setup")
        // The confirmations the panel's buttons ask, as an app's own: the suggested setup's
        // `{will}`, and a finding fix's `{finding, fix, will}`.
        const asks = [
            {state: "claude_rules", view: Confirm.view({id: "cf_0000000000000301", tool: "diagnostics.fix", caller_kind: "ui:image",
                                                        arguments: {will: Shapes.claudeRulesWill()}})},
            {state: "orphan_trash", view: Confirm.view({id: "cf_0000000000000302", tool: "diagnostics.fix", caller_kind: "ui:image",
                                                        arguments: Shapes.fixAskArguments("F-0a1b2c", "orphan_trash", Shapes.orphanTrashWill())})},
            {state: "restart_core", view: Confirm.view({id: "cf_0000000000000303", tool: "diagnostics.fix", caller_kind: "ui:image",
                                                        arguments: Shapes.fixAskArguments("F-0a1b32", "restart_core", Shapes.restartCoreWill())})}
        ]
        for (const ask of asks) {
            const words = confirmationWords(ask.view)
            verify(words.some(t => t.replace(/[\u200E\u2068\u2069]/g, "") === "You asked for a Diagnostics fix"), words.join(" | "))
            verify(words.some(t => t.replace(/[\uFEFF\u200B]/g, "").indexOf(ask.view.arguments.will) >= 0),
                   ask.state + ": its will: " + words.join(" | "))
            verifyNoIds(words, ask.state + " confirmation")
        }
    }
}
