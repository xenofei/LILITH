// "Restore from a backup" (OPS-075, OPS-087; Appendix L "Restore", "Restoring"): the steps "From"
// (a destination), "Backup" (`backup.list`, newest first, each by its name), "What" (the whole
// workspace, a project, an asset or a file, the last three with a field for what they name) and
// "Into" (a folder, typed or chosen); "Restore"; the job's progress, "Restoring: <phase> <n>%"; and
// its result in words, with "Open folder" and how to use what came back.
//
// Every check is the core's: a refusal comes back before restic restores anything, in Appendix L's
// words, and is shown as it came (plain text). The job reports its phase on `job:<id>` (a status
// event's `phase`, a progress event's `value`/`max`); its end is read with `job.wait`, whose answer
// to this app holds the result's `folder` and `mismatched` (Appendix L "Paths"). A path is shown here
// and nowhere else: nothing here logs one.
//
// A read of the backups, or a restore's call before it answers with its job, that takes 15 s
// says so, with "Stop waiting" (SlowWait): the app drops the call (its answer, if it comes, is
// ignored) and the core's call finishes by itself. A read stopped this way says so, with "Try
// again", which reads them again. A restore that then starts anyway shows in Jobs like any other,
// and the words after "Stop waiting" say so.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Dialogs
import Lilith.UiKit
import "BackupWords.js" as Words

Column {
    id: root

    required property var core
    // `backup.status`' destinations: [{id, label, ...}].
    property var destinations: []
    // The destinations "From" lists: changed only when their ids or labels change, so a status read
    // again doesn't reset the steps picked.
    property var fromList: []
    property string _fromKey: ""
    // What "Open folder" opens: Qt's own, or a test's fake; true when it did.
    property var openExternally: url => Qt.openUrlExternally(url)

    signal back()

    // How long a call is waited on before it is said to be slow (SlowWait).
    property int slowAfter: CoreCall.SLOW_WAIT_MS
    // The words once the restore's call is no longer waited on.
    readonly property string stoppedWords: "LILITH stopped waiting. If the restore starts after all, it shows in Jobs like any other restore."

    // The backups of the destination picked: `backup.list`'s rows, null until read.
    property var backups: null
    property var listError: null
    property bool listing: false
    property var _listCall: null
    // The last read of the backups was stopped by "Stop waiting".
    property bool listStopped: false
    // The restore's call, then its job.
    property var _call: null
    property string jobId: ""
    property string phase: ""
    property var jobPercent: null
    property var _subscription: null
    // The refusal of the call, or the job's failure, in the core's words, and the error it came
    // from (its `detail` shows under it, collapsed).
    property string problem: ""
    property var problemError: null
    readonly property alias problemDetails: problemDetails
    readonly property alias listDetails: listDetails
    // The finished job's result: {folder, outcome, files, bytes, verified, mismatched, overlay}.
    property var result: null
    property string resultKind: ""

    readonly property bool running: _call !== null || jobId !== ""
    readonly property string destinationId: fromBox.currentIndex >= 0 && fromBox.currentIndex < fromList.length
                                            ? fromList[fromBox.currentIndex].id : ""
    readonly property var backupRow: backups && backupBox.currentIndex >= 0 && backupBox.currentIndex < backups.length
                                     ? backups[backupBox.currentIndex] : null
    readonly property string whatKind: Words.whatKinds[Math.max(0, whatBox.currentIndex)]
    readonly property bool ready: destinationId !== "" && !!backupRow && typeof backupRow.id === "string"
                                  && (whatKind === "workspace" || refField.text.trim() !== "")
                                  && intoField.text.trim() !== "" && !running
    readonly property var resultLines: result ? Words.restoredLines(core, result) : []
    readonly property var mismatched: result && result.mismatched ? result.mismatched : []
    readonly property alias fromBox: fromBox
    readonly property alias backupBox: backupBox
    readonly property alias whatBox: whatBox
    readonly property alias refField: refField
    readonly property alias intoField: intoField
    readonly property alias chooseButton: chooseButton
    readonly property alias restoreButton: restoreButton
    readonly property alias progressText: progressText
    readonly property alias problemText: problemText
    readonly property alias openFolderButton: openFolderButton
    readonly property alias backButton: backButton
    readonly property alias nextStepText: nextStepText
    readonly property alias mismatchRepeater: mismatchRepeater
    readonly property alias folderDialog: folderLoader
    readonly property alias listWait: listWait
    readonly property alias listStoppedText: listStoppedText
    readonly property alias tryAgainButton: tryAgainButton
    readonly property alias restoreWait: restoreWait

    spacing: Theme.spacing

    onDestinationsChanged: {
        const list = (destinations || []).map(d => ({id: String(d.id), label: String(d.label)}))
        const key = JSON.stringify(list)
        if (key !== _fromKey) {
            _fromKey = key
            fromList = list
        }
    }

    // Starts again from the first step with the backups read again, unless a restore is out.
    function open() {
        if (running)
            return
        result = null
        problem = ""
        listBackups()
    }

    // Fills in what to restore: `kind` one of Words.whatKinds, and for any but the workspace its
    // ref or path. Nothing while a restore is out.
    function fill(kind, text) {
        if (running)
            return
        whatBox.currentIndex = Math.max(0, Words.whatKinds.indexOf(kind))
        refField.text = kind === "workspace" ? "" : (text || "")
    }

    // Reads the backups of the destination picked; a read still out is dropped first, so only the
    // newest one's answer is shown.
    function listBackups() {
        dropList()
        listStopped = false
        const id = destinationId
        backups = null
        listError = null
        if (id === "")
            return
        listing = true
        _listCall = CoreCall.callPages(core, "backup.list", {destination: id}, "backups", b => b.id, {
            owner: root,
            ok: r => {
                root._listCall = null
                if (id !== root.destinationId)
                    return
                root.listing = false
                root.backups = (r.structured && r.structured.backups || []).filter(b => typeof b.id === "string")
            },
            error: e => {
                root._listCall = null
                if (id !== root.destinationId)
                    return
                root.listing = false
                root.listError = e
            }
        })
    }

    // The read of the backups that is out is no longer waited on: its answer is ignored.
    function dropList() {
        if (_listCall)
            _listCall.cancel()
        _listCall = null
        listing = false
    }

    // The restore's call is no longer waited on: its answer is ignored, and the words say where a
    // restore that starts anyway shows.
    function stopRestoreWait() {
        if (!_call)
            return
        _call.cancel()
        _call = null
        problemError = null
        problem = stoppedWords
    }

    // A file: URL as a path: "file:///X:/a" is "X:/a", "file://server/share" is "//server/share".
    function localPath(url) {
        const s = String(url)
        if (s.startsWith("file:///"))
            return decodeURIComponent(s.slice(8))
        if (s.startsWith("file://"))
            return "//" + decodeURIComponent(s.slice(7))
        return s
    }

    function restore() {
        if (!ready)
            return
        problem = ""
        result = null
        const what = {kind: whatKind}
        if (whatKind === "file")
            what.path = refField.text.trim()
        else if (whatKind !== "workspace")
            what.ref = refField.text.trim()
        const kind = whatKind
        _call = CoreCall.call(core, "backup.restore", {destination: destinationId, backup_id: backupRow.id, what: what,
                                                       to: intoField.text.trim()}, {
            owner: root,
            ok: r => {
                root._call = null
                const job = r.structured && r.structured.job ? r.structured.job : null
                if (!job || typeof job.job_id !== "string") {
                    root.problemError = null
                    root.problem = "The core didn't answer."
                    return
                }
                root.resultKind = kind
                root.follow(job.job_id)
            },
            error: e => {
                root._call = null
                root.problemError = e || null
                root.problem = Words.shown(root.core, e && e.message ? e.message : "The core didn't answer.", 400)
            }
        })
    }

    function follow(id) {
        jobId = id
        // A restore's first phase.
        phase = "restore"
        jobPercent = null
        _subscription = CoreCall.subscribe(core, "job:" + id, root, (kind, seq, data) => {
            if ((kind !== "event" && kind !== "snapshot") || !data)
                return
            const job = data.kind === "status" ? data.job : kind === "snapshot" ? data : null
            if (job && typeof job.phase === "string" && job.phase !== root.phase) {
                root.phase = job.phase
                root.jobPercent = null
            }
            if (data.kind === "progress" && Number(data.max) > 0)
                root.jobPercent = Math.floor(100 * Number(data.value) / Number(data.max))
        })
        waitForJob(id)
    }

    function waitForJob(id) {
        CoreCall.call(core, "job.wait", {job_id: id, timeout_s: 90}, {
            owner: root,
            ok: r => {
                if (id !== root.jobId)
                    return
                const s = r.structured || {}
                if (!s.done)
                    root.waitForJob(id)
                else
                    root.finished(s.job || {})
            },
            error: e => {
                if (id !== root.jobId)
                    return
                root.ended()
                root.problemError = e || null
                root.problem = Words.shown(root.core, e && e.message ? e.message : "The core didn't answer.", 400)
            }
        })
    }

    function finished(job) {
        ended()
        if (job.status === "succeeded" && job.result && job.result.structured) {
            result = job.result.structured
            return
        }
        problemError = job.error || null
        problem = job.error && job.error.message ? Words.shown(core, job.error.message, 400)
                                                  : "The restore didn't finish."
    }

    function ended() {
        if (_subscription) {
            _subscription.unsubscribe()
            _subscription = null
        }
        jobId = ""
        phase = ""
        jobPercent = null
    }

    function openFolder() {
        if (!result)
            return
        // "X:\a b" is file:///X:/a%20b, "\\server\share" is file://server/share.
        const path = String(result.folder).replace(/\\/g, "/")
        const encoded = path.split("/").map(encodeURIComponent).join("/")
        openExternally(path.startsWith("//") ? "file:" + encoded : "file:///" + encoded.replace(/^([A-Za-z])%3A/, "$1:"))
    }

    function focusFirst() {
        fromBox.forceActiveFocus(Qt.TabFocusReason)
    }

    Text {
        width: parent.width
        text: "Restore from a backup"
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize + 2
        font.bold: true
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    // "From".
    Text {
        text: "From"
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }
    LComboBox {
        id: fromBox
        width: Math.min(parent.width, 360)
        label: "From"
        enabled: !root.running
        model: root.fromList.map(d => Words.shown(root.core, d.label, 64))
        // Another drive's backups, while the view is shown.
        onCurrentIndexChanged: {
            if (root.visible)
                Qt.callLater(root.listBackups)
        }
    }

    // "Backup".
    Text {
        text: "Backup"
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }
    LComboBox {
        id: backupBox
        width: Math.min(parent.width, 360)
        label: "Backup"
        enabled: !root.running && !!root.backups && root.backups.length > 0
        model: (root.backups || []).map(b => typeof b.time === "string" ? Words.backupName(b.time, Date.now())
                                                                         : Words.shown(root.core, b.id, 64))
    }
    SlowWait {
        id: listWait
        width: parent.width
        waiting: root.listing
        after: root.slowAfter
        action: "Stop waiting"
        onActed: {
            root.dropList()
            root.listStopped = true
        }
    }
    Text {
        id: listStoppedText
        width: parent.width
        visible: root.listStopped
        text: "LILITH stopped waiting for the list of backups."
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
    LButton {
        id: tryAgainButton
        visible: root.listStopped
        text: "Try again"
        onClicked: root.listBackups()
    }
    Text {
        width: parent.width
        visible: !!root.listError || (!!root.backups && root.backups.length === 0)
        text: root.listError ? Words.shown(root.core, root.listError.message || "", 400) : "No backups yet"
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
    ErrorDetails {
        id: listDetails
        width: parent.width
        core: root.core
        detail: root.listError && root.listError.detail ? root.listError.detail.text : ""
    }

    // "What".
    Text {
        text: "What"
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }
    LComboBox {
        id: whatBox
        width: Math.min(parent.width, 360)
        label: "What"
        enabled: !root.running
        model: Words.whatWords
    }
    Text {
        visible: refField.visible
        text: refField.label
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }
    LTextField {
        id: refField
        visible: root.whatKind !== "workspace"
        width: Math.min(parent.width, 360)
        enabled: !root.running
        label: Words.whatField[root.whatKind] || ""
        placeholderText: Words.whatHint[root.whatKind] || ""
    }

    // "Into".
    Text {
        text: "Into"
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }
    Text {
        width: parent.width
        text: "Pick an empty folder outside the workspace. Nothing in your workspace changes."
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
    Flow {
        width: parent.width
        spacing: Theme.spacing

        LTextField {
            id: intoField
            width: Math.min(root.width, 360)
            enabled: !root.running
            label: "Into"
        }

        LButton {
            id: chooseButton
            text: "Choose a folder…"
            enabled: !root.running
            onClicked: {
                if (folderLoader.item)
                    (folderLoader.item as FolderDialog).open()
                else
                    folderLoader.active = true
            }
        }
    }

    LButton {
        id: restoreButton
        primary: true
        text: "Restore"
        enabled: root.ready
        onClicked: root.restore()
    }

    SlowWait {
        id: restoreWait
        width: parent.width
        waiting: root._call !== null
        after: root.slowAfter
        action: "Stop waiting"
        onActed: root.stopRestoreWait()
    }

    Text {
        id: progressText
        width: parent.width
        visible: root.jobId !== ""
        text: Words.restoringLine(root.phase, root.jobPercent)
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Text {
        id: problemText
        width: parent.width
        visible: text !== ""
        text: root.problem
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    ErrorDetails {
        id: problemDetails
        width: parent.width
        core: root.core
        detail: root.problem !== "" && root.problemError && root.problemError.detail
                ? root.problemError.detail.text : ""
    }

    // The result.
    Repeater {
        model: root.resultLines
        delegate: Text {
            required property var modelData
            width: root.width
            text: modelData.text
            textFormat: Text.PlainText
            color: modelData.tone === "warning" ? Theme.warning : Theme.text
            font.pixelSize: Theme.fontSize
            wrapMode: Text.WrapAnywhere
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }
    Repeater {
        id: mismatchRepeater
        model: root.mismatched
        delegate: Text {
            required property string modelData
            x: Theme.spacing
            width: root.width - x
            text: Words.shown(root.core, modelData, 260)
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize
            wrapMode: Text.WrapAnywhere
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }
    LButton {
        id: openFolderButton
        visible: !!root.result
        text: "Open folder"
        onClicked: root.openFolder()
    }
    Text {
        id: nextStepText
        width: parent.width
        visible: !!root.result
        text: root.resultKind === "workspace" ? "To use it, open the folder workspace in it as a workspace."
                                              : "To bring something back, add it through the Inbox or Save to project."
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    LButton {
        id: backButton
        text: "Back"
        onClicked: root.back()
    }

    Loader {
        id: folderLoader
        active: false
        sourceComponent: FolderDialog {
            title: "Restore from a backup"
            onAccepted: intoField.text = root.localPath(selectedFolder)
        }
        onLoaded: item.open()
    }
}
