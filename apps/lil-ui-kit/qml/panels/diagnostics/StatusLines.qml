// The status lines: the backups (APP-134: `backup.status`' line, with the button that opens the
// Backups panel), the integrity pass (OPS-109: `integrity.status`' line and its findings, each with
// "Restore from backup"), the keep-awake (ARCH-127, which says so when this PC can't hold it), this start's
// times (APP-136, `Core.startTimes`) and, when the app carried on with a core that didn't prove it
// holds its pipe, that warning (ARCH-027, `Core.proofWarning`).
//
// The backup line is read each time the panel is shown and follows the `backups` topic while it is
// (ToolRead): each `backup_changed` reads it again, and so does every hour while shown
// (`backupRefreshMs`), so "Backed up <when>" and the 7-day warning move on in a panel left open,
// and every 5 s while a backup runs (`backupRunningRefreshMs`), since the topic says only when a
// run's phase moves, not its percent. Its tone and the words of a failed read are the Backups
// panel's (BackupWords.statusWarns, statusProblem); a later failure leaves the last line read.
//
// The integrity line and its list (Appendix L "Words", the integrity pass) are read each time the
// panel is shown and again on each `integrity_mismatch` on `backups`. "Restore from backup" asks the
// panel to open Restore with the file filled in (`openRestore`), or the whole workspace for a
// database. The line also names the oldest of the databases' last whole checks, or says that not
// every database has had one yet; a database not checked whole for 14 days (`overdue`) gets a quiet
// note with "Check now", which starts `integrity.run` (a job, which doesn't yield to calls, so it
// finishes the check) and stays disabled until that job ends (`job:<id>`).
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words
import "../backups/BackupWords.js" as BackupWords

LCard {
    id: root

    required property var core
    // Whether the panel is shown: the backup line is read and followed only then.
    property bool active: true
    // How often the backup line is read again while shown.
    property int backupRefreshMs: 3600000
    // How often it is read again while a backup runs, for its percent.
    property int backupRunningRefreshMs: 5000
    // desktop.get's settings, null until they are read.
    property var settings: null
    // Whether the panel has a shell to open Backups in.
    property bool canOpenBackups: true

    signal openBackups()
    // Restore `what` ({kind: "file", path} or {kind: "workspace"}) from a backup.
    signal openRestore(var what)

    function ms(value) {
        return MoneyText.count(String(Math.round(value))) + " ms"
    }

    readonly property ToolRead backupRead: ToolRead {
        core: root.core
        tool: "backup.status"
        topic: "backups"
        active: root.active
        onTopicEvent: data => {
            if (data && data.kind === "backup_changed")
                root.backupRead.request()
        }
    }

    readonly property ToolRead integrityRead: ToolRead {
        core: root.core
        tool: "integrity.status"
        topic: "backups"
        active: root.active
        onTopicEvent: data => {
            if (data && data.kind === "integrity_mismatch")
                root.integrityRead.request()
        }
    }

    readonly property var integrity: integrityRead.result

    readonly property var databases: integrity && integrity.databases ? integrity.databases : []

    // The oldest of the databases' last whole checks, "" for none or while one has none yet.
    readonly property string oldestDatabaseCheck: {
        let oldest = ""
        for (const d of databases) {
            if (!d.last_checked)
                return ""
            if (oldest === "" || new Date(d.last_checked) < new Date(oldest))
                oldest = d.last_checked
        }
        return oldest
    }

    readonly property var overdueDatabases: databases.filter(d => d.overdue)

    // `integrity.run`, started by "Check now", is out, or its job hasn't ended: "Check now" waits.
    property var checkCall: null
    property string checkJob: ""
    property var _checkSubscription: null
    property string checkProblem: ""

    function day(iso) {
        const date = new Date(iso)
        return isNaN(date.getTime()) ? Words.shown(core, iso, 40) : Qt.formatDate(date, "d MMMM yyyy")
    }

    function databaseName(d) {
        return d.role === "suite state" ? "The suite's state database" : "This workspace's state database"
    }

    function checkNow() {
        if (checkCall || checkJob)
            return
        checkProblem = ""
        checkCall = CoreCall.call(core, "integrity.run", {}, {
            owner: root,
            ok: r => {
                root.checkCall = null
                const job = r.structured && r.structured.job ? r.structured.job.job_id : ""
                if (typeof job === "string" && job !== "")
                    root.followCheck(job)
                root.integrityRead.request()
            },
            error: e => {
                root.checkCall = null
                root.checkProblem = e && e.message ? Words.shown(core, e.message, 400) : "The core didn't answer."
            }
        })
    }

    // Follows the check's job until it ends; then the line is read again, and a failure's message
    // shows.
    function followCheck(job) {
        checkJob = job
        _checkSubscription = CoreCall.subscribe(core, "job:" + job, root, (kind, seq, data) => {
            if ((kind !== "event" && kind !== "snapshot") || !data || job !== root.checkJob)
                return
            const j = data.kind === "status" ? data.job : kind === "snapshot" ? data : null
            if (!j || ["succeeded", "failed", "cancelled", "interrupted_unknown"].indexOf(j.status) < 0)
                return
            root.endCheck()
            if (j.status !== "succeeded")
                root.checkProblem = j.error && j.error.message ? Words.shown(core, j.error.message, 400)
                                                               : "The core didn't answer."
            root.integrityRead.request()
        })
    }

    function endCheck() {
        if (_checkSubscription) {
            _checkSubscription.unsubscribe()
            _checkSubscription = null
        }
        checkJob = ""
    }

    readonly property string integrityText: {
        const s = integrity
        if (!s)
            return !integrityRead.error ? ""
                   : integrityRead.error.message ? Words.shown(core, integrityRead.error.message, 400)
                   : "The core didn't answer."
        const databases = root.databases.length === 0 ? ""
                          : oldestDatabaseCheck ? "databases fully checked " + day(oldestDatabaseCheck)
                          : "not every database fully checked yet"
        const withDatabases = line => databases ? line + " (" + databases + ")" : line
        if (s.findings_total > 0)
            return withDatabases(s.findings_total === 1 ? "Integrity: 1 mismatch found"
                                                        : "Integrity: " + s.findings_total + " mismatches found")
        if (s.last_full)
            return "Integrity: everything matches its record (checked " + day(s.last_full)
                   + (databases ? "; " + databases : "") + ")"
        if (s.cursor_percent > 0)
            return withDatabases("Integrity: checking, " + s.cursor_percent + "% of this round done")
        return withDatabases("Integrity: not checked yet")
    }

    readonly property bool integrityWarns: integrity ? integrity.findings_total > 0 : !!integrityRead.error

    readonly property string skippedText: !integrity || !integrity.skipped ? ""
                                          : integrity.skipped === 1 ? "1 online-only file wasn't checked"
                                          : integrity.skipped + " online-only files weren't checked"
    readonly property string skippedManifestsText: !integrity || !integrity.skipped_manifests ? ""
        : integrity.skipped_manifests === 1 ? "1 asset's record is online-only, so its files weren't checked"
        : integrity.skipped_manifests + " assets' records are online-only, so their files weren't checked"

    readonly property var findings: integrity && integrity.findings ? integrity.findings : []

    readonly property string moreText: integrity && integrity.findings_cut
                                       ? "and " + (integrity.findings_total - findings.length) + " more" : ""

    // A finding in words (Appendix L).
    function findingText(f) {
        if (f.kind === "database")
            return f.path === "<local>/state.db" ? "Failed its check: the suite's state database"
                                                 : "Failed its check: this workspace's state database"
        const path = Words.shown(core, f.path || "", 300)
        if (f.kind === "missing")
            return "Missing: " + path
        if (f.kind === "damaged")
            return "Damaged: " + path
        return "Changed since it was sealed: " + path
    }

    function restore(f) {
        openRestore(f.kind === "database" ? {kind: "workspace"} : {kind: "file", path: f.path})
    }

    readonly property Timer backupRefresh: Timer {
        interval: root.backupRefreshMs
        repeat: true
        running: root.active
        onTriggered: root.backupRead.request()
    }

    readonly property Timer backupRunningRefresh: Timer {
        interval: root.backupRunningRefreshMs
        repeat: true
        running: root.active && !!root.backupRead.result && root.backupRead.result.state === "running"
        onTriggered: root.backupRead.request()
    }

    readonly property string backupText: backupRead.result ? Words.shown(core, backupRead.result.line, 400)
                                         : backupRead.error ? BackupWords.statusProblem(core, backupRead.error) : ""

    readonly property bool backupWarns: BackupWords.statusWarns(backupRead.result)

    readonly property string keepAwakeText: {
        if (!settings)
            return "Keep-awake: " + Words.notKnown
        if (!settings.keep_awake_available)
            return "This PC doesn't let LILITH keep it awake while GPU work runs."
        return settings.keep_awake_gpu ? "Keep-awake is on: this PC doesn't sleep on its idle timer while GPU work runs."
                                       : "Keep-awake is off: this PC can sleep while GPU work runs."
    }

    readonly property string startText: {
        const times = (core && core.startTimes) || {}
        const parts = []
        if (times.firstFrameMs !== undefined)
            parts.push("first frame in " + ms(times.firstFrameMs))
        if (times.interactiveMs !== undefined)
            parts.push("interactive in " + ms(times.interactiveMs))
        return "This start: " + (parts.length ? parts.join(", ") : "not measured yet")
    }

    title: "Status"

    Column {
        width: parent.width
        spacing: Theme.spacing

        LineText {
            objectName: "backupLine"
            visible: text !== ""
            tone: root.backupWarns ? "warning" : ""
            text: root.backupText
        }
        LButton {
            text: "Open Backups"
            enabled: root.canOpenBackups
            onClicked: root.openBackups()
        }
        LineText {
            objectName: "integrityLine"
            visible: text !== ""
            tone: root.integrityWarns ? "warning" : ""
            text: root.integrityText
        }
        LineText {
            objectName: "integritySkipped"
            visible: text !== ""
            text: root.skippedText
        }
        LineText {
            objectName: "integritySkippedManifests"
            visible: text !== ""
            text: root.skippedManifestsText
        }
        Repeater {
            id: findingRepeater
            objectName: "integrityFindings"
            model: root.findings
            delegate: Column {
                id: finding
                required property var modelData
                width: parent ? parent.width : 0
                spacing: Theme.spacing / 2
                LineText {
                    tone: "warning"
                    text: root.findingText(finding.modelData)
                }
                LButton {
                    text: "Restore from backup"
                    enabled: root.canOpenBackups
                    onClicked: root.restore(finding.modelData)
                }
            }
        }
        LineText {
            objectName: "integrityMore"
            visible: text !== ""
            text: root.moreText
        }
        Repeater {
            objectName: "overdueDatabases"
            model: root.overdueDatabases
            delegate: Column {
                id: overdue
                required property var modelData
                width: parent ? parent.width : 0
                spacing: Theme.spacing / 2
                LineText {
                    text: root.databaseName(overdue.modelData)
                          + " hasn't been fully checked for 14 days; LILITH checks it when the PC is quiet."
                }
                LButton {
                    text: "Check now"
                    enabled: !root.checkCall && !root.checkJob
                    onClicked: root.checkNow()
                }
            }
        }
        LineText {
            objectName: "checkProblem"
            visible: text !== ""
            tone: "warning"
            text: root.checkProblem
        }
        LineText { text: root.keepAwakeText }
        LineText { text: root.startText }
        LineText {
            objectName: "proofWarning"
            visible: text !== ""
            tone: "warning"
            text: (root.core && root.core.proofWarning) || ""
        }
    }
}
