// The Diagnostics panel (ARCH-121, ARCH-126, APP-134, CORE-164, QA-083, ARCH-116, APP-038) on
// FakeCore's scripted answers: versions, engines and their launch profile, the queue, errors by
// code, the event log, the model inventory, the thumbnail cache's size and "Clear", its reads,
// floating and re-docking, and the accessibility walk. DiagnosticsCase.qml holds what this file
// and the other tst_diagnostics_*.qml files share.
import QtQuick
import Lilith.Shim
import "../qml/panels/diagnostics/NotificationText.js" as NotificationText
import "../qml/panels/diagnostics/DiagnosticsText.js" as Words

DiagnosticsCase {
    id: tc
    name: "Diagnostics"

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

    // A refused session's read is recorded as an error, which is an event, which read again.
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
}
