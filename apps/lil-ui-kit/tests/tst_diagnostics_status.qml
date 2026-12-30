// The Diagnostics panel's notification path, its status lines, the backup line with the Backups
// panel, and the integrity pass (APP-133, APP-134, APP-136, APP-146, ARCH-127, OPS-109).
import QtQuick
import Lilith.UiKit
import "../qml/panels/diagnostics/NotificationText.js" as NotificationText
import "CoreShapes.js" as Shapes

DiagnosticsCase {
    id: tc
    name: "DiagnosticsStatus"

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
}
