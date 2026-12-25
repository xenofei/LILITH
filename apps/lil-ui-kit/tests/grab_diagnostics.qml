// grab_diagnostics: the Diagnostics and Backups panels offscreen, saved as
// <grab dir>/diagnostics-<state>.png (LIL_GRAB_DIR, else CMake's build/<preset>/grabs) for the
// reviewer, on FakeCore's scripted answers: the panel alone at the shell's 1280 x 800 with
// everything in order (Diagnostics' checks all passing), the same with problems on each card and
// findings that need you, scrolled to its end, the panel docked in the shell's Default layout,
// each with Diagnostics answered, and the Backups panel's empty state; and the quiet panel's states
// (findings-none, findings-some, findings-not-checked, finding-not-checked, finding-open, finding-open-end with its id line, health-card and
// suggested-setup) with the
// confirmations its buttons ask (suggested-setup-confirmation, orphan-trash-confirmation and
// restart-core-confirmation); and the bundle's preview (bundle-preview, bundle-save-step) and the
// bundle saved (bundle-saved). Each grab must have the window's size and not be one flat colour.
import QtQuick
import QtTest
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ConfirmShapes.js" as Confirm

TestCase {
    id: tc
    name: "GrabDiagnostics"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            // The core's protocol now (PROTOCOL in lil-protocol's session.rs).
            coreProtocol: "1.5"
            startTimes: ({firstFrameMs: 377.4, interactiveMs: 414.2})
        }
    }

    Component {
        id: fakeShellComponent
        QtObject {
            function openPanelOn(id, method, arg, focus) {}
        }
    }

    Component {
        id: panelComponent
        Window {
            id: host
            required property var core
            required property var shell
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
                shell: host.shell
            }
        }
    }

    Component {
        id: backupsComponent
        Window {
            id: host
            required property var core
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            BackupsPanel {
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

    property var answered: ({})

    function init() {
        answered = {}
        wait(100)
    }

    function ok(structured) {
        return {status: "ok", structured: structured, artifacts: [], summary_text: ""}
    }

    function answer(core, pred, structured) {
        let call = null
        tryVerify(() => (call = core.calls.find(c => pred(c) && !answered[c.id]) || null) !== null, 5000)
        answered[call.id] = true
        verify(core.respond(call.id, ok(structured)))
    }

    function isTool(name) {
        return c => c.name === name
    }

    function engine(over) {
        return Object.assign({
            engine: "comfyui", class: "owned", state: "ready", url: "http://127.0.0.1:8188", pid: 4242, version: "0.42.1",
            listen: "loopback", outside_jobs: {running: 0, queued: 0}, restart_needed: false, models_root_set: true,
            inventory: {models: 412, refreshed: "2026-10-30T10:00:00Z"},
            launch_profile: {reserve_vram_gb: "1.5", preview_method: "taesd", manager: false, dynamic_vram: true,
                             flags: ["--reserve-vram", "1.5", "--preview-method", "taesd"]},
            asset_catalogue: "off"
        }, over || {})
    }

    function capture(at) {
        return {system_stats: {system: {comfyui_version: "0.42.1"}, devices: []}, driver: "999.10", comfyui: "abc1234", nodes: [], captured: at}
    }

    function snapshot() {
        return {ts: "2026-10-30T10:00:00Z",
                gpu: {name: "Example GPU", driver: "999.10", util_pct: 42, power_mw: 180000, temp_c: 63, sm_clock_mhz: 2000,
                      mem_clock_mhz: 9000, throttle: [], vram_total_mib: 16384, vram_used_mib: 9728, measured: true},
                processes: [], cpu: {util_permille: 125, per_core_permille: [], package_power_mw: 0, measured: false},
                ram: {total_mib: 65536, used_mib: 32768}, disks: [], sizes: {}, net: [], system_power_mw: 240000,
                system_parts: [], alerts: [], gpu_users: []}
    }

    function load(core, over) {
        const o = over || {}
        answer(core, isTool("engines.status"), {engines: [o.engine || engine()]})
        answer(core, isTool("engines.environment"), o.environment || {captures: [capture("2026-10-30T10:00:00Z")], changes: []})
        answer(core, isTool("diagnostics.recent"), {errors: o.errors || []})
        answer(core, isTool("desktop.get"), {notifications: {}, quiet_while_fullscreen: true, fullscreen_autopause: true,
            keep_awake_gpu: true, keep_awake_available: o.keepAwake !== false,
            notification_path: o.path || {toasts: "ready", shortcut: "ok", handlers: "ok"}})
        // Everything in order: every model file recorded and every recorded one there. No check or
        // detector covers the model inventory (Appendix M's lists name none), so a missing model
        // or an orphan model file is no finding: Diagnostics shows the states (CORE-164) and
        // `lil doctor` counts them as info. The "All checks pass" grabs show none of them.
        answer(core, isTool("models.report"), o.report || {root: "D:\\comfy", refreshed: "2026-10-30T10:00:00Z", registry: "ok", models: [
            {path: "checkpoints\\example-xl.safetensors", size: 6938000000, sha256: "aa", family: "sdxl", states: [], model_id: "m_xl", model_name: "Example XL", untrusted: true},
            {path: "loras\\style.safetensors", size: 144000000, sha256: "bb", family: null, states: ["duplicate", "unknown_family"], model_id: "m_style", model_name: "Example style", untrusted: true},
            {path: "loras\\style copy.safetensors", size: 144000000, sha256: "bb", family: null, states: ["duplicate", "unknown_family"], model_id: "m_style", model_name: "Example style", untrusted: true},
            {path: "vae\\example-vae.safetensors", size: 335000000, sha256: "dd", family: "flux", states: [], model_id: "m_vae", model_name: "Example VAE", untrusted: true}],
            missing: []})
        answer(core, isTool("telemetry.snapshot"), snapshot())
        const lanes = [{lane: "gpu-heavy", paused: !!o.paused, reasons: o.paused ? ["manual"] : [], held: o.paused ? 3 : 0, restart_held: 0, withdrawn: 0},
                       {lane: "cpu", paused: false, reasons: [], held: 0, restart_held: 0, withdrawn: 0}]
        answer(core, c => c.name === "jobs.list" && c.args.status === "running", {jobs: [{job_id: "j_1"}], next_cursor: null, lanes: lanes})
        answer(core, c => c.name === "jobs.list" && c.args.status === "queued", {jobs: [{job_id: "j_2"}, {job_id: "j_3"}], next_cursor: null, lanes: lanes})
        // What the log really holds: events of the followed topics, as the core publishes them.
        for (let i = 0; i < 8; ++i) {
            core.emit("jobs", "event", {kind: "job", job: {job_id: "j_000000000000000" + i, kind: "comfy.prompt", status: "running"}})
            core.emit("engines", "event", {kind: "status", engine: engine()})
            core.emit("diagnostics", "event", {kind: "error", code: "store.io", tool: "asset.get", at: "2026-10-30T10:00:0" + i + ".000Z"})
        }
    }

    function problems() {
        return {
            engine: engine({version: undefined, class: "attached", launch_profile: null, listen: "all_interfaces",
                            url: "http://0.0.0.0:8188", restart_needed: true, asset_catalogue: "on",
                            outside_jobs: {running: 1, queued: 2}, suite_job: "j_0123456789abcdef"}),
            environment: {captures: [capture("2026-10-30T10:00:00Z"), capture("2026-10-29T10:00:00Z")],
                          changes: [{what: "driver", from: "998.20", to: "999.10", change: "changed"},
                                    {what: "node", name: "ComfyUI-Example", to: "1.2 (abc1234)", change: "added"}]},
            errors: [{code: "comfyui.out_of_memory", count: 3, first_at: "2026-10-30T09:00:00Z", last_at: "2026-10-30T10:00:00Z",
                      last_message: "ComfyUI ran out of GPU memory, also on 2 retries.", last_tool: "comfy.prompt", last_job_id: "j_0123456789abcdef"},
                     {code: "store.io", count: 1, first_at: "2026-10-30T08:00:00Z", last_at: "2026-10-30T08:00:00Z",
                      last_message: "The file couldn't be written: <b>%USERPROFILE%</b>\\pictures\\a.png", last_tool: "asset.get"}],
            path: {toasts: "unavailable", toasts_reason: "disabled_for_app", shortcut: "wrong", handlers: "other_channel"},
            keepAwake: false,
            paused: true,
            report: {root: "D:\\comfy", refreshed: "2026-10-30T10:00:00Z", registry: "unreadable", missing: [], models: [
                {path: "checkpoints\\a.safetensors", size: 6938000000, sha256: "aa", family: "sdxl", states: [], untrusted: true}]}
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

    function save(win, state) {
        wait(300)
        compare(win.width, 1280)
        const img = grabImage(win.contentItem)
        const dpr = win.devicePixelRatio
        compare(img.width, Math.round(win.width * dpr))
        compare(img.height, Math.round(win.height * dpr))
        verify(distinctColours(img) >= 3, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/diagnostics-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("diagnostics-" + state + ".png") >= 0)
    }

    function makeHost(core) {
        return createTemporaryObject(panelComponent, tc, {core: core, shell: fakeShellComponent.createObject(tc)})
    }

    function test_grab_all_in_order() { // spec: ARCH-121, APP-134
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        loadDiagnostics(core, [])
        answer(core, isTool("diagnostics.thumbs"), {bytes: 151000000, entries: 1240, cap_bytes: 524288000})
        tryVerify(() => host.panel.models.view.count === 4 && host.panel.log.view.count === 24, 5000)
        tryCompare(host.panel.statusLine, "line", "All checks pass", 5000)
        save(host, "ok")
        host.panel.scroller.contentY = Math.max(0, host.panel.scroller.contentHeight - host.panel.scroller.height)
        save(host, "ok-end")
    }

    function test_grab_problems() { // spec: ARCH-121, ARCH-127, CORE-164, APP-146
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core, problems())
        loadQuietFindings(core)
        tryVerify(() => host.panel.errors.rows.length === 2 && host.panel.models.view.count === 1, 5000)
        tryVerify(() => host.panel.findingsList.repeater.count === 5, 5000)
        tryCompare(host.panel.statusLine, "line", "3 things need you", 5000)
        save(host, "problems")
    }

    // The bundle's preview (QA-121): its files with what was removed, a log opened with its marks
    // and a line the full form holds otherwise, a search; the save step with its warnings; and the
    // banner once it is saved.
    function test_grab_bundle_preview() { // spec: ARCH-121, QA-121, PDF-R18
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        loadDiagnostics(core, [])
        tryCompare(host.panel.statusLine, "line", "All checks pass", 5000)
        const dir = TestFiles.newDir("grab-bundle")
        const files = dir + "/bp_0123456789abcdef/files"
        verify(TestFiles.mkpath(files + "/logs") && TestFiles.mkpath(dir + "/bp_0123456789abcdef/full/logs"))
        const log = "{\"timestamp\":\"2027-01-15T08:00:00.000000Z\",\"level\":\"INFO\",\"fields\":{\"message\":\"logging started\"}}\n"
                    + "{\"timestamp\":\"2027-01-15T08:00:01.000000Z\",\"level\":\"WARN\",\"fields\":{\"message\":\"could not open <path> as <user>\"}}\n"
                    + "{\"timestamp\":\"2027-01-15T08:00:02.000000Z\",\"level\":\"INFO\",\"fields\":{\"message\":\"Requested to load model 1.safetensors\"}}\n"
        const full = log.replace("model 1.safetensors", "Sample.safetensors")
        verify(TestFiles.write(files + "/health.json", "{\n  \"dropped\": {}\n}\n"))
        verify(TestFiles.write(files + "/logs/lil-core.2027-01-15.log", log))
        verify(TestFiles.write(dir + "/bp_0123456789abcdef/full/logs/lil-core.2027-01-15.log", full))
        const at = s => log.indexOf(s)
        verify(TestFiles.write(dir + "/bp_0123456789abcdef/index.json", JSON.stringify({created: 1, files: [
            {name: "health.json", redactions: 0},
            {name: "logs/lil-core.2027-01-15.log", redactions: 3,
             marks: [{kind: "path", start: at("<path>"), len: 6}, {kind: "user", start: at("<user>"), len: 6},
                     {kind: "model", start: at("model 1.safetensors"), len: 19}]}
        ]})))
        host.panel.exportButton.click()
        answer(core, isTool("diagnostics.bundle"), {
            preview: "bp_0123456789abcdef", dir: files, form: "shareable",
            files: [
                {name: "health.json", bytes: 20, redactions: {}},
                {name: "logs/lil-core.2027-01-15.log", bytes: log.length,
                 redactions: {path: 1, user: 1, model: 1}}
            ]})
        const preview = host.panel.bundlePreview
        tryVerify(() => preview.visible && preview.lineView.count > 0, 5000)
        preview.fileList.currentIndex = 1
        tryVerify(() => preview.lineView.count === 3, 5000)
        preview.searchField.text = "requested"
        preview.searchField.accepted()
        tryVerify(() => preview.hitList.count === 1, 5000)
        save(host, "bundle-preview")
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), {synced: true})
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        save(host, "bundle-save-step")
        preview.confirmSaveButton.click()
        answer(core, isTool("diagnostics.bundle_save"), {path: dir + "/lilith.zip", bytes: 5, files: ["health.json", "logs/lil-core.2027-01-15.log"], redactions: 3})
        answer(core, isTool("diagnostics.bundle_discard"), {})
        tryVerify(() => host.panel.explorerButton.visible, 5000)
        // A grab can end up on a PR: this process's temporary folder names the account.
        host.panel.banner.text = host.panel.banner.text.split(dir).join("%TEMP%")
        save(host, "bundle-saved")
    }

    function test_grab_docked() { // spec: APP-004, ARCH-121
        const core = fakeComponent.createObject(tc)
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.visible = true
        tryVerify(() => shell.docks.diagnostics.content && shell.docks.home.content && shell.docks.home.content.width > 0, 5000)
        wait(50)
        shell.docks.diagnostics.setAsCurrentTab()
        tryVerify(() => shell.docks.diagnostics.content.visible && shell.docks.diagnostics.content.width > 0, 5000)
        core.emit("engines", "event", {kind: "status", engine: engine()})
        // What the docked panel shows: Diagnostics' own reads answered, every check passing.
        loadDiagnostics(core, [])
        tryCompare(shell.docks.diagnostics.content.statusLine, "line", "All checks pass", 5000)
        save(shell, "docked")
        shell.destroy()
        wait(100)
    }

    function test_grab_backups() { // spec: APP-133
        const core = fakeComponent.createObject(tc)
        const host = createTemporaryObject(backupsComponent, tc, {core: core})
        save(host, "backups")
    }

    // --- The quiet panel ------------------------------------------------------------------------

    // Answers the panel's reads of Diagnostics' own.
    function loadDiagnostics(core, findings, health, checks) {
        answer(core, isTool("diagnostics.findings"), {findings: findings || []})
        answer(core, isTool("diagnostics.health"), health || Shapes.diagnosticsHealth())
        answer(core, isTool("diagnostics.checks"), {checks: checks || [Shapes.checkInfo()]})
    }

    // The quiet findings, and their workspace's name, which the panel reads for a finding at one.
    function loadQuietFindings(core) {
        loadDiagnostics(core, Shapes.quietFindings())
        answer(core, isTool("workspaces.list"), {workspaces: Shapes.quietWorkspaces(), next_cursor: null})
    }

    function test_grab_findings_none() { // spec: QA-116, QA-113
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        loadDiagnostics(core, [])
        tryVerify(() => host.panel.statusLine.line === "All checks pass", 5000)
        save(host, "findings-none")
    }

    function test_grab_findings_some() { // spec: QA-116, QA-113
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        loadQuietFindings(core)
        tryVerify(() => host.panel.findingsList.repeater.count === 5, 5000)
        save(host, "findings-some")
    }

    // The last group, findings LILITH doesn't check any more, and the page of one of them.
    function test_grab_findings_not_checked() { // spec: QA-113, QA-116
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        const findings = Shapes.quietFindings().concat(Shapes.notCheckedFindings())
        loadDiagnostics(core, findings)
        answer(core, isTool("workspaces.list"), {workspaces: Shapes.workspacesWithAnOldOne(), next_cursor: null})
        tryVerify(() => host.panel.findingsList.repeater.count === findings.length, 5000)
        host.panel.scroller.contentY = host.panel.findingsList.y
        save(host, "findings-not-checked")
        const f = Shapes.notCheckedFindings()[0]
        host.panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), Shapes.findingDetail(f, []))
        tryVerify(() => host.panel.findingDetail.finding !== null, 5000)
        wait(300)
        host.panel.scroller.contentY = host.panel.findingDetail.y
        save(host, "finding-not-checked")
    }

    function test_grab_finding_open() { // spec: QA-111, QA-114
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        loadQuietFindings(core)
        tryVerify(() => host.panel.findingsList.repeater.count === 5, 5000)
        const f = Shapes.quietFindings()[2]
        host.panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), Shapes.quietDetail(f))
        tryVerify(() => host.panel.findingDetail.fixRepeater.count === 2 && host.panel.findingDetail.actionRepeater.count === 5, 5000)
        save(host, "finding-open")
        // Snooze, Dismiss, Mark as fixed and the finding's bundle: in the window in the grab of the
        // opened finding.
        const actions = host.panel.findingDetail.actionRepeater
        const buttons = [host.panel.findingDetail.bundleButton]
        for (let i = 0; i < actions.count; ++i)
            buttons.push(actions.itemAt(i))
        for (const b of buttons) {
            const at = b.mapToItem(host.contentItem, 0, 0)
            verify(b.visible && at.y >= 0 && at.y + b.height <= host.height, b.text + " is in the grab: " + at.y)
        }
        // Its last line, the id with Copy.
        host.panel.scroller.contentY = host.panel.findingDetail.y
        const id = host.panel.findingDetail.idLine
        const end = id.mapToItem(host.contentItem, 0, id.height).y
        verify(id.visible && end <= host.height, "the id line is in the grab: " + end)
        save(host, "finding-open-end")
    }

    function test_grab_health_card() { // spec: QA-117
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        const late = {id: "git_floor", last_run: "2026-12-19T10:00:00.000Z", interval_s: 21600, late: true}
        // A late heartbeat comes with its finding, as the core reports it.
        const missed = Shapes.finding({id: "F-0a1b31", code: "diagnostics.heartbeat_missed", place: "process:lil-core"})
        loadDiagnostics(core, [missed], Shapes.diagnosticsHealth({
            dropped: {client_queue_full: 0, payload_too_large: 2, store_queue_full: 0}, clock_jumps: 1,
            heartbeats: [{id: "disk_filling", last_run: "2026-12-20T10:00:00.000Z", interval_s: 60, late: false}, late]}))
        tryVerify(() => host.panel.healthCard.health !== null, 5000)
        save(host, "health-card")
    }

    function test_grab_suggested_setup() { // spec: QA-112
        const core = fakeComponent.createObject(tc)
        const host = makeHost(core)
        load(core)
        loadDiagnostics(core, [], null, [Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})])
        tryVerify(() => host.panel.suggestedSetup.visible, 5000)
        save(host, "suggested-setup")
    }

    // A confirmation the panel's button asks, as an app's own, opened in the Confirmations panel.
    function grabConfirmation(view, state) {
        const core = fakeComponent.createObject(tc)
        const host = createTemporaryObject(confirmationsComponent, tc, {core: core})
        tryVerify(() => core.calls.some(c => c.kind === "appCall" && c.name === "app/confirmations.list"), 5000)
        Confirm.answerLists(core, [view], [])
        tryVerify(() => host.panel.list.loaded, 5000)
        host.panel.showConfirmation(view.id)
        tryVerify(() => host.panel.dialogPopup.opened, 5000)
        save(host, state)
    }

    function test_grab_suggested_setup_confirmation() { // spec: QA-112, APP-115
        grabConfirmation(Confirm.view({id: "cf_0000000000000301", tool: "diagnostics.fix", caller_kind: "ui:image",
                                       arguments: {will: Shapes.claudeRulesWill()}}), "suggested-setup-confirmation")
    }

    function test_grab_orphan_trash_confirmation() { // spec: QA-112, APP-115
        grabConfirmation(Confirm.view({id: "cf_0000000000000302", tool: "diagnostics.fix", caller_kind: "ui:image",
                                       arguments: Shapes.fixAskArguments("F-0a1b2c", "orphan_trash", Shapes.orphanTrashWill())}),
                         "orphan-trash-confirmation")
    }

    function test_grab_restart_core_confirmation() { // spec: QA-112, APP-115, ARCH-100
        grabConfirmation(Confirm.view({id: "cf_0000000000000303", tool: "diagnostics.fix", caller_kind: "ui:image",
                                       arguments: Shapes.fixAskArguments("F-0a1b32", "restart_core", Shapes.restartCoreWill())}),
                         "restart-core-confirmation")
    }
}
