// What the Diagnostics tests share (tst_diagnostics.qml, tst_diagnostics_status.qml,
// tst_diagnostics_bundle.qml, tst_diagnostics_findings.qml and tst_diagnostics_links.qml): the
// panels on FakeCore's scripted answers, the answers themselves, and what reads a panel. Each of
// those files has this as its root and gives it a name; no test stands here.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    when: windowShown
    width: 200
    height: 100

    // An id is seen in its own file only: the tests reach these through their aliases.
    readonly property alias fakeShellComponent: fakeShellComponent
    readonly property alias logComponent: logComponent
    readonly property alias backupsComponent: backupsComponent
    readonly property alias shellComponent: shellComponent
    readonly property alias fakeSetupComponent: fakeSetupComponent
    readonly property alias confirmationsComponent: confirmationsComponent
    readonly property alias walk: walk
    readonly property alias otherWindowComponent: otherWindowComponent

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

    // Answers the panel's reads of Diagnostics' own: the findings, its health and the checks.
    function loadDiagnostics(core, findings, health, checks) {
        answer(core, isTool("diagnostics.findings"), ok({findings: findings || []}))
        answer(core, isTool("diagnostics.health"), ok(health || Shapes.diagnosticsHealth()))
        answer(core, isTool("diagnostics.checks"), ok({checks: checks || [Shapes.checkInfo()]}))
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

    function holds(item, inner) {
        for (let i = inner; i; i = i.parent) {
            if (i === item)
                return true
        }
        return false
    }
}
