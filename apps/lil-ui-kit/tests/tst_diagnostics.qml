// The Diagnostics and Backups panels (ARCH-121, ARCH-126, ARCH-127, APP-133, APP-134, APP-136,
// CORE-164, QA-083, ARCH-116, APP-038) on FakeCore's scripted answers: versions, engines and their
// launch profile, the queue, errors by code, the event log, the model inventory, the thumbnail
// cache's size and "Clear", the notification path, the status lines, the bundle's export (into
// this process's temporary folder only, with a fake shim: no window of Explorer's opens), floating
// and re-docking, and the accessibility walk.
import QtQuick
import QtQuick.Dialogs
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "../qml/panels/diagnostics/NotificationText.js" as NotificationText
import "CoreShapes.js" as Shapes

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
                            director_decision: true, agent_activity: true},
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
        verify(shows(panel.errors, "comfyui.out_of_memory · 1,234 times"), texts(panel.errors).join(" | "))
        verify(shows(panel.errors, "store.io · once"), texts(panel.errors).join(" | "))
        verify(shows(panel.errors, "ComfyUI ran out of GPU memory."))
        verify(shows(panel.errors, "<img src=\"http://x/y\">"), "shown as its text")
        verify(shows(panel.errors, "from asset.get"))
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

    function test_event_log_says_what_it_leaves_out() { // spec: APP-134
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        verify(shows(panel.log, "Telemetry samples, job progress, a job's repeated status and preview frames aren't kept here"),
               texts(panel.log).join(" | "))
        verify(shows(panel.log, "It keeps the newest 1,000, about 100 jobs' worth, so a long batch pushes older rows out. Recent errors keep their own list."),
               texts(panel.log).join(" | "))
        core.emit("diagnostics", "event", {kind: "error", code: "store.io", tool: "asset.get", at: "2026-10-30T10:00:00Z"})
        for (let i = 0; i < 1000; ++i)
            core.emit("telemetry", "event", {kind: "sample", snapshot: snapshot()})
        tryVerify(() => shows(panel.log, "1 event"), 5000, texts(panel.log).join(" | "))
        compare(panel.log.view.count, 1, "1,000 samples push nothing out")
        verify(panel.log.model.get(0).text.indexOf("store.io") >= 0)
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

    // --- The bundle -----------------------------------------------------------------------------

    function bundleOf(dir) {
        // As the core names one.
        const source = dir + "/lilith-diagnostics-20261030T100000Z.zip"
        verify(TestFiles.write(source, "the bundle's bytes"))
        return {path: source, bytes: 18, files: ["manifest.json", "versions.json"], redactions: 12345}
    }

    function test_export_calls_diagnostics_bundle_and_shows_the_path() { // spec: ARCH-121, ARCH-122, APP-134
        const core = makeCore()
        const shim = makeShim()
        const panel = makePanel(core, {shim: shim})
        load(core)
        const dir = TestFiles.newDir("bundle-saved")
        const source = bundleOf(dir)
        verify(panel.exportButton.visible)
        compare(panel.exportButton.text, "Export diagnostics bundle")
        verify(!panel.explorerButton.visible, "nothing to show yet")
        panel.exportTo("file:///" + dir + "/picked.zip")
        verify(!panel.exportButton.enabled, "one at a time")
        const call = answer(core, isTool("diagnostics.bundle"), ok(source))
        compare(call.args, {}, "no job, and no path named by the panel")
        tryVerify(() => !panel.exporter.busy && panel.exportButton.enabled, 5000)
        compare(TestFiles.read(dir + "/picked.zip"), "the bundle's bytes")
        compare(panel.banner.kind, "ok")
        verify(panel.banner.text.indexOf(dir + "/picked.zip") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("12,345") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("leaves this PC only when you hand it on") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("It still names your folders, and any file a log or an error mentions (only the start of a path in your user folder is hidden), ComfyUI's folder and node packs, other programs, network adapters and your hardware, so look through it before you share it.") >= 0, panel.banner.text)

        verify(panel.explorerButton.visible)
        compare(panel.explorerButton.text, "Show in Explorer")
        panel.explorerButton.click()
        compare(shim.shown, [dir + "/picked.zip"])
    }

    // What diagnostics-check.ps1 can't read from the native dialog on every Windows build. The dialog
    // here is Qt's own, the offscreen platform's.
    function test_the_save_dialog_asks_for_a_zip() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        panel.exportButton.click()
        tryVerify(() => panel.saveDialog.item !== null, 5000, "the dialog is made")
        const dialog = panel.saveDialog.item
        compare(dialog.nameFilters, ["ZIP files (*.zip)"])
        compare(dialog.defaultSuffix, "zip")
        compare(dialog.fileMode, FileDialog.SaveFile)
        dialog.reject()
        wait(50)
        compare(callsOf(core, "diagnostics.bundle"), [], "a cancel makes no bundle")
    }

    function test_a_failed_copy_leaves_the_core_s_bundle_to_show() { // spec: ARCH-121
        const core = makeCore()
        const shim = makeShim()
        const panel = makePanel(core, {shim: shim})
        load(core)
        const dir = TestFiles.newDir("bundle-copy")
        const source = bundleOf(dir)
        // A folder where the file should go.
        const taken = dir + "/taken.zip"
        verify(TestFiles.mkpath(taken))
        panel.exportTo("file:///" + taken)
        answer(core, isTool("diagnostics.bundle"), ok(source))
        tryVerify(() => !panel.exporter.busy && panel.banner.visible, 5000)
        compare(panel.banner.kind, "danger")
        verify(panel.banner.text.indexOf("wasn't saved as") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf(source.path) >= 0, "where the bundle still is: " + panel.banner.text)
        panel.explorerButton.click()
        compare(shim.shown, [source.path])
    }

    function test_a_failed_bundle_says_why_and_its_fix() { // spec: ARCH-121
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core)
        const dir = TestFiles.newDir("bundle-failed")
        // An unknown action is shown by its label and does nothing else.
        panel.exportTo("file:///" + dir + "/a.zip")
        answer(core, isTool("diagnostics.bundle"), failed({code: "store.io", message: "The disk is <b>full</b>.",
            fix: {ui_action: {id: "free_disk", label: "Free some disk"}, user_hint: "Remove old files."}}))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.kind, "danger")
        for (const s of ["The disk is <b>full</b>.", "Remove old files.", "Free some disk"])
            verify(panel.banner.text.indexOf(s) >= 0, panel.banner.text)
        verify(!panel.fixButton.visible, "no button for an action this build doesn't know")
        verify(!panel.explorerButton.visible)
        compare(TestFiles.list(dir), [], "nothing was written")

        // show_job with its job: "Show the job", which opens Jobs on it through the shell.
        panel.exportTo("file:///" + dir + "/b.zip")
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
        const dir = TestFiles.newDir("bundle-fix")
        panel.exportTo("file:///" + dir + "/a.zip")
        answer(core, isTool("diagnostics.bundle"), failed({code: "x.y", message: "No bundle.", fix: fix}))
        tryVerify(() => panel.banner.visible, 5000)
        verify(!panel.fixButton.visible, "no job to open")
        verify(panel.banner.text.indexOf("Show the job") >= 0, panel.banner.text)
    }

    function test_a_file_explorer_cant_show_is_said() { // spec: ARCH-121
        const core = makeCore()
        const shim = makeShim()
        const panel = makePanel(core, {shim: shim})
        load(core)
        const dir = TestFiles.newDir("bundle-moved")
        const source = bundleOf(dir)
        panel.exportTo("file:///" + dir + "/picked.zip")
        answer(core, isTool("diagnostics.bundle"), ok(source))
        tryVerify(() => panel.explorerButton.visible, 5000)
        shim.accepts = false
        panel.explorerButton.click()
        compare(panel.banner.kind, "danger")
        verify(panel.banner.text.indexOf("Explorer can't show") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf(dir + "/picked.zip") >= 0, panel.banner.text)
    }

    function test_a_bundle_that_cant_be_read_isnt_called_still_there() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-gone")
        panel.exportTo("file:///" + dir + "/picked.zip")
        answer(core, isTool("diagnostics.bundle"), ok({path: dir + "/gone.zip", bytes: 1, files: [], redactions: 0}))
        tryVerify(() => !panel.exporter.busy && panel.banner.visible, 5000)
        compare(panel.banner.kind, "danger")
        verify(panel.banner.text.indexOf("couldn't be read") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("still at") < 0, panel.banner.text)
        verify(!panel.explorerButton.visible, "nothing to show")
        compare(TestFiles.list(dir), [], "nothing was written")
    }

    function test_a_second_export_says_it_is_under_way() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-second")
        const source = bundleOf(dir)
        panel.exportTo("file:///" + dir + "/one.zip")
        answer(core, isTool("diagnostics.bundle"), ok(source))
        tryVerify(() => panel.explorerButton.visible && panel.banner.visible, 5000)
        panel.exportTo("file:///" + dir + "/two.zip")
        verify(!panel.banner.visible, "the old banner goes")
        compare(panel.exportButton.text, "Exporting…")
        answer(core, isTool("diagnostics.bundle"), ok(source))
        tryVerify(() => panel.banner.visible && !panel.exporter.busy, 5000)
        compare(panel.exportButton.text, "Export diagnostics bundle")
        verify(panel.banner.text.indexOf("two.zip") >= 0, panel.banner.text)
    }

    // A whole process, as lil-image is: a copy started through the real shell's panel, then the end of
    // the event loop with the copy under way. Only the ended process's folder can say what it left.
    function test_closing_waits_for_an_export_under_way() { // spec: ARCH-121
        const dir = TestFiles.newDir("bundle-closing")
        const bytes = 1024 * 1024 * 1024
        verify(TestFiles.writeSized(dir + "/source.bin", bytes))
        compare(TestFiles.runQml(Qt.resolvedUrl("export_at_close_child.qml"), dir), 0)
        const names = TestFiles.list(dir)
        verify(names.indexOf("kept.zip") >= 0, "the file is there: " + names.join(", "))
        compare(TestFiles.size(dir + "/kept.zip"), bytes, "whole")
        verify(!names.some(n => n.indexOf("lil-tmp") >= 0), "no temporary file: " + names.join(", "))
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
        load(core, {"diagnostics.recent": ok({errors: [row("a.one", "j_1"), row("b.two", "j_2")]})})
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
        focusOnRow("a.one")
        core.emit("diagnostics", "resync_required", null)
        answer(core, isTool("diagnostics.recent"), ok({errors: [row("b.two", "j_2")]}))
        tryVerify(() => panel.errors.rowsModel.count === 1, 5000)
        verify(inPanel(win.activeFocusItem), "the focus stays in the panel: " + win.activeFocusItem)
        // Its row stays, with no job to show any more.
        focusOnRow("b.two")
        wait(1100)
        core.emit("diagnostics", "resync_required", null)
        answer(core, isTool("diagnostics.recent"), ok({errors: [row("b.two", "")]}))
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
        // The shell keeps the log's topics followed, whatever is shown, and its log is the panel's.
        for (const topic of shell.eventLogTopics)
            verify(core.subscriberCount(topic) >= 1, topic)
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
        tryVerify(() => panel.scroller.contentHeight > panel.scroller.height, 5000)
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
        const source = bundleOf(dir)
        panel.exportTo("file:///" + dir + "/picked.zip")
        answer(core, isTool("diagnostics.bundle"), ok(source))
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
}
