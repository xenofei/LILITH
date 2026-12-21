// A job's row in the Jobs panel (APP-114, APP-139, CORE-160, CORE-161; P4a-R40): what it is,
// who started it, its class and its lane when they aren't the usual (`user`, `gpu-heavy`), its
// status in words, and its controls. The same row shows a live job (LiveJobsModel, whose `place`,
// `eta_text`, `elapsed_text` and `batch_size` Rust works out) and a finished one (the panel's
// JsonListModel); only its progress limit reads the clock (`Date.now`).
//
// - **Running:** its substatus ("Retrying (1 of 3)", "Cancelling", "Outcome unknown" with its
//   error and no clock, any other by its name), its phase, its progress, how long it has run and
//   its time left, the "unresponsive" and slow flags, its live preview (PreviewImage), and
//   Cancel. Progress comes only on `job:<id>`, which the row follows while the job runs, and is
//   applied about 10 times a second: an event 100 ms or more after the one before shows at once,
//   so it can follow a held one within a few ms; a faster burst waits, and its newest is shown
//   100 ms after the last one shown. A status event of the job drops the waiting one.
// - **Queued:** why it waits (a held job names its reasons, "Held after a restart" among them;
//   "Waiting for GPU memory"; a job the core has dispatched, which has no place: "Submitting", "In
//   ComfyUI's queue", or a retry waiting on the earlier ComfyUI prompt it inherited, as the core
//   says), its place from the queue read ("#3 in queue"; a job a restart holds has none), its ETA,
//   Run next, Run last and Cancel.
// - **A status this build doesn't know:** its name and substatus, with the live ones, and Cancel.
// - **Ended:** done (and "Reused from cache" when every node the core judges was cached: the Save
//   nodes the suite prefixes always run again, so a run that changed only what they save reads the
//   same, which "Nothing changed" would have got wrong, CP-16), failed with its message
//   and its fix (`retry_job`: the Retry button, labelled by the fix, with the cost and time chip
//   from the job's own estimate; `show_job`: "Show the job", which selects it; any other: its
//   label, which does nothing), and under them its error's `detail` (a tool's own text, restic's
//   say: Appendix L "restic's exit codes") in a "Details" section, collapsed till opened; or
//   cancelled, with Retry.
// - A batch with more than one live job is cancelled from its header (BatchHeader, the owner's
//   choice): its rows have no batch cancel of their own. A batch of one has no header and none.
// - **Energy** (HW-03c, APP-131): an ended row shows its job's whole-system energy once the panel
//   has it from `telemetry.jobs` (an estimate, and says so; "energy not measured" when nothing
//   could be), and nothing for a job with no energy kept.
// Everything from outside goes through the panel's `shown` (P4a-R8), and every Text is plain.
// Role ListItem, named "<what>, <status>" without the figures that tick or the energy (those are
// its description); a tap selects it.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../hardware/HardwareFormat.js" as Format

Rectangle {
    id: root

    // The JobsPanel.
    required property var panel
    // The row's roles.
    required property var model

    readonly property string jobId: model.job_id || ""
    readonly property string status: model.status || ""
    readonly property string substatus: model.substatus || ""
    readonly property bool running: status === "running"
    readonly property bool queued: status === "queued"
    readonly property bool ended: status === "succeeded" || status === "failed" || status === "cancelled"
    // Live: running, queued, or a status this build doesn't know (shown with the queue).
    readonly property bool active: status !== "" && !ended
    readonly property bool outcomeUnknown: running && substatus === "interrupted_unknown"
    readonly property var error: model.error || null
    readonly property var fixAction: error && error.fix && error.fix.ui_action ? error.fix.ui_action : null
    // A failed job's error `detail`, as shown: "" for none.
    readonly property string detailText: status === "failed" && error && error.detail && error.detail.text
                                         ? panel.shown(error.detail.text, panel.detailChars) : ""
    readonly property alias details: details
    // A job a restart holds: the queue read lists it with no place.
    readonly property bool restartHeld: queued && (model.pause_reasons || []).indexOf("restart") >= 0
                                        && (model.place === undefined || model.place === null)
    // A restart-held job doesn't move until it is released (job.move leaves it held).
    readonly property bool movable: queued && !restartHeld
                                    && ["waiting", "waiting_for_vram", "queue_paused"].indexOf(substatus) >= 0
    readonly property bool retryable: (status === "failed" || status === "cancelled")
                                      && !(fixAction && fixAction.id === "show_job")
                                      && !(error && error.retry === "never")

    // The progress shown: the newest applied from job:<id>, else the row's own.
    property var liveProgress: null
    readonly property var progress: liveProgress || model.progress || null
    readonly property real progressValue: progress ? progress.value : 0
    // How many progress updates were applied (the 10 Hz check).
    property int progressApplied: 0
    property bool liveUnresponsive: false
    property bool liveSlow: false

    // The live preview, while it runs; the retry's cost chip, once its controls are in.
    readonly property var preview: previewLoader.item
    readonly property var chip: controls.item ? controls.item.chip : null
    // The controls come a frame or so after the row (made off the frame's critical path, so a
    // long list appearing never holds the GUI thread): a test waits for this.
    readonly property bool controlsReady: !hasControls || controls.status === Loader.Ready
    readonly property bool hasControls: active || retryable || (!!fixAction && fixAction.id === "show_job")

    readonly property string titleText: {
        // A job too large to list comes as a stub of its id and status (`row_cut`, ARCH-025).
        if (model.row_cut)
            return "Job " + panel.shown(String(model.job_id)) + " · too large to list"
        const parts = [panel.kindLabel(model.kind)]
        parts.push(panel.originLabel(model.origin))
        parts.push(panel.classLabel(model.priority))
        if (model.lane && model.lane !== "gpu-heavy")
            parts.push(panel.laneLabel(model.lane))
        return parts.filter(p => p !== "").join(" · ")
    }

    // What the row says, without the figures that tick (its accessible name).
    readonly property string stateText: {
        const parts = []
        if (running) {
            // `interrupted_unknown`: nothing is running it any more, whatever its status says.
            if (!outcomeUnknown)
                parts.push("Running")
            parts.push(panel.runningLabel(substatus))
            if (outcomeUnknown && error && error.message)
                parts.push(panel.shown(error.message, panel.messageChars))
            if (model.phase && !outcomeUnknown)
                parts.push(panel.phaseLabel(model.phase))
            if (progress && progress.max > 0 && !outcomeUnknown)
                parts.push(progress.value + " of " + progress.max)
            if (model.unresponsive || liveUnresponsive)
                parts.push("unresponsive")
            if (model.watchdog === "slow" || liveSlow)
                parts.push("taking longer than usual")
        } else if (queued) {
            parts.push("Queued")
            parts.push(waitText())
            // The place is the queue read's, never the summary's own `queue_position`.
            if (!restartHeld && model.place !== undefined && model.place !== null)
                parts.push("#" + (model.place + 1) + " in queue")
        } else if (status === "succeeded") {
            parts.push("Done")
            if (model.all_cached)
                parts.push("Reused from cache")
            const took = (Date.parse(model.finished) - firstRun()) / 1000
            if (!isNaN(took))
                parts.push("in " + JobText.elapsedText(took))
        } else if (status === "failed") {
            parts.push("Failed")
            if (error && error.message)
                parts.push(panel.shown(error.message, panel.messageChars))
            if (error && error.fix && error.fix.user_hint)
                parts.push(panel.shown(error.fix.user_hint, panel.messageChars))
            if (fixAction && fixAction.id !== "retry_job" && fixAction.id !== "show_job")
                parts.push(panel.shown(fixAction.label))
        } else if (status === "cancelled") {
            parts.push("Cancelled")
        } else {
            // A status this build doesn't know, by its name (P4a-R40).
            parts.push(panel.shown(status))
            if (substatus !== "")
                parts.push(panel.shown(substatus))
        }
        return parts.filter(p => p !== "").join(" · ")
    }

    // The figures that tick (worked out in Rust: LiveJobsModel's `elapsed_text` and `eta_text`).
    readonly property string timeText: [model.elapsed_text || "", model.eta_text || ""]
                                       .filter(p => p !== "").join(" · ")
    // The batch (BatchHeader counts the live list's by `batchSize`, LiveJobsModel's).
    readonly property string batchId: model.batch_id || ""
    readonly property int batchSize: model.batch_size || 0
    // The job's `telemetry.jobs` row once the panel has it (null: none kept).
    readonly property var energyRow: ended && panel.energy[jobId] !== undefined ? panel.energy[jobId] : null
    readonly property string energyText: {
        const e = energyRow
        if (!e)
            return ""
        const measured = e.measured || {}
        if (!(e.system_mj > 0) && !measured.gpu && !measured.cpu)
            return "energy not measured"
        return Format.energy(e.system_mj || 0) + " (estimated)"
    }
    readonly property string statusText: [stateText, timeText, energyText].filter(p => p !== "").join(" · ")

    // When the job first ran (its first `running` step), else its `started`; ms.
    function firstRun() {
        const seq = model.status_seq || []
        for (let i = 0; i < seq.length; ++i) {
            if (seq[i].status === "running")
                return Date.parse(seq[i].at)
        }
        return Date.parse(model.started)
    }

    // Why a queued job waits.
    function waitText() {
        switch (substatus) {
        case "queue_paused":
            return (model.pause_reasons || []).map(r => panel.reasonLabel(r)).join(", ") || "Paused"
        case "waiting_for_vram":
            return "Waiting for GPU memory"
        case "waiting":
            return "Waiting"
        case "queued_in_engine":
            return "In ComfyUI's queue"
        case "submitting":
            // The core says when a retry waits for the earlier prompt it inherited.
            return model.waiting_for_earlier_prompt ? "Waiting for an earlier ComfyUI prompt to finish"
                                                    : "Submitting"
        default:
            return substatus === "" ? "" : panel.shown(substatus)
        }
    }

    // --- Live progress, about 10 times a second. ---
    // A burst faster than that is held back to the newest, shown 100 ms after the last one shown. An
    // event that comes 100 ms or more after the one before it is shown at once: the core already sends
    // at most 10 a second, and holding those back by a Timer, which fires late, kept each one waiting
    // a whole period (bench_event_to_ui: p99 126 ms against APP-139's 100).

    property var _waiting: null
    property var _subscription: null
    property real _appliedAt: 0
    property real _arrivedAt: 0

    function applyProgress(p, at) {
        liveProgress = p
        progressApplied++
        _appliedAt = at === undefined ? Date.now() : at
    }

    // `now` (a test's) defaults to the clock. A clock set back makes a time since negative, which
    // counts as long ago: the event shows at once, never waits a whole step back.
    function offerProgress(p, now) {
        const at = now === undefined ? Date.now() : now
        const sinceShown = at - _appliedAt
        const sinceLast = at - _arrivedAt
        _arrivedAt = at
        if (sinceShown >= 100 || sinceLast >= 100 || sinceShown < 0 || sinceLast < 0) {
            gate.stop()
            _waiting = null
            applyProgress(p, at)
        } else {
            _waiting = p
            if (!gate.running) {
                gate.interval = Math.min(100, Math.max(1, 100 - sinceShown))
                gate.start()
            }
        }
    }

    function follow() {
        if (_subscription) {
            _subscription.unsubscribe()
            _subscription = null
        }
        _waiting = null
        if (!running || !jobId || !panel.core)
            return
        _subscription = CoreCall.subscribe(panel.core, "job:" + jobId, root, (kind, seq, data) => {
            if (kind !== "event" || !data)
                return
            if (data.kind === "progress")
                root.offerProgress({value: data.value, max: data.max})
            else if (data.kind === "status" || data.kind === "retrying")
                root._waiting = null
            else if (data.kind === "unresponsive")
                root.liveUnresponsive = !!data.on
            else if (data.kind === "watchdog")
                root.liveSlow = data.watchdog === "slow"
        })
    }

    // Only once the row is made (PreviewImage's rule). While the list makes the row, follow() ran
    // re-entrantly: reading `jobId` inside it evaluated that binding for the first time, whose
    // onJobIdChanged ran a nested follow() that subscribed, and the outer follow() then assigned its
    // own subscription over that one. Nothing ended the nested one, and its handler lives as long as
    // the row, so each event reached the row twice (bench_event_to_ui).
    property bool _complete: false
    onRunningChanged: if (_complete) follow()
    onJobIdChanged: if (_complete) follow()
    Component.onCompleted: {
        _complete = true
        follow()
    }
    // A newer summary of the job carries its progress; one made before the newest progress
    // event (a lower value of the same steps) doesn't take it back.
    readonly property var modelProgress: model.progress
    onModelProgressChanged: {
        const m = modelProgress
        if (liveProgress && m && m.max === liveProgress.max && m.value < liveProgress.value)
            return
        liveProgress = null
    }
    Connections {
        target: root
        function onSubstatusChanged() {
            root.liveUnresponsive = false
            root.liveSlow = false
        }
    }

    Timer {
        id: gate
        interval: 100
        onTriggered: {
            if (root._waiting) {
                root.applyProgress(root._waiting)
                root._waiting = null
            }
        }
    }

    implicitHeight: column.implicitHeight + 2 * Theme.spacing
    radius: Theme.radius
    color: ListView.isCurrentItem ? Theme.surfaceRaised : Theme.bg
    border.color: ListView.isCurrentItem && ListView.view && ListView.view.activeFocus ? Theme.focus : Theme.surfaceRaised
    border.width: ListView.isCurrentItem ? Theme.focusWidth : 1

    Accessible.role: Accessible.ListItem
    // The ticking figures stay out of the name, so a focused row isn't read out every second.
    Accessible.name: titleText + ", " + stateText
    Accessible.description: [timeText, energyText].filter(p => p !== "").join(" · ")

    TapHandler {
        onTapped: {
            root.panel.personSelected()
            root.ListView.view.currentIndex = root.ListView.view.indexAt(root.x + 1, root.y + 1)
        }
    }

    Column {
        id: column
        x: Theme.spacing
        y: Theme.spacing
        width: parent.width - 2 * Theme.spacing
        spacing: 4

        Text {
            width: parent.width
            textFormat: Text.PlainText
            text: root.titleText
            color: Theme.text
            font.pixelSize: Theme.fontSize
            font.bold: true
            elide: Text.ElideRight
        }

        Text {
            width: parent.width
            textFormat: Text.PlainText
            text: root.statusText
            color: root.status === "failed" ? Theme.danger : Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
        }

        // The error's detail, collapsed under its message till opened.
        LSection {
            id: details
            visible: root.detailText !== ""
            width: parent.width
            title: "Details"
            expanded: false
            Text {
                width: details.width
                textFormat: Text.PlainText
                text: root.detailText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
            }
        }

        // The progress bar, while it runs with measurable progress.
        Rectangle {
            visible: root.running && !!root.progress && root.progress.max > 0
            width: parent.width
            height: 4
            radius: 2
            color: Theme.surfaceRaised
            Rectangle {
                width: root.progress && root.progress.max > 0
                       ? parent.width * Math.min(1, root.progress.value / root.progress.max) : 0
                height: parent.height
                radius: 2
                color: Theme.accent
            }
        }

        Loader {
            id: previewLoader
            active: root.running
            width: parent.width
            height: item && item.visible ? 96 : 0
            sourceComponent: PreviewImage {
                // Shown from its first frame on: while the next frame loads it keeps the one it has
                // (retainWhileLoading), so its place stays, and the rows below don't jump at each frame.
                // A finished job's preview has no source, and goes.
                property bool hadFrame: false
                onStatusChanged: if (status === Image.Ready) hadFrame = true
                onSourceChanged: if (String(source) === "") hadFrame = false
                visible: status === Image.Ready || (hadFrame && status === Image.Loading)
                core: root.panel.core
                jobId: root.jobId
                horizontalAlignment: Image.AlignLeft
            }
        }

        Loader {
            id: controls
            active: root.hasControls
            asynchronous: true
            width: parent.width
            // The buttons' height while they load, so the row doesn't jump.
            height: item ? item.implicitHeight : (active ? 28 : 0)
            sourceComponent: Flow {
                property alias chip: chip
                width: controls.width
                spacing: Theme.spacing

                LButton {
                    visible: root.movable
                    requiresCore: true
                    text: "Run next"
                    enabled: root.panel.writable
                    onClicked: root.panel.moveJob(root.jobId, "next")
                }
                LButton {
                    visible: root.movable
                    requiresCore: true
                    text: "Run last"
                    enabled: root.panel.writable
                    onClicked: root.panel.moveJob(root.jobId, "last")
                }
                LButton {
                    visible: root.active
                    requiresCore: true
                    text: "Cancel"
                    enabled: root.panel.writable
                    onClicked: root.panel.cancelJob(root.jobId)
                }
                LButton {
                    visible: root.retryable
                    requiresCore: true
                    text: root.fixAction && root.fixAction.id === "retry_job" ? root.panel.shown(root.fixAction.label)
                                                                              : "Retry"
                    enabled: root.panel.writable && !root.panel.busyRetries[root.jobId]
                    onClicked: root.panel.retryJob(root.jobId)
                }
                CostChip {
                    id: chip
                    visible: root.retryable
                    core: root.panel.core
                    estimate: root.model.estimate || null
                    caps: root.panel.caps
                }
                LButton {
                    visible: !!root.fixAction && root.fixAction.id === "show_job"
                    text: root.fixAction ? root.panel.shown(root.fixAction.label) : ""
                    onClicked: root.panel.showJob(root.jobId)
                }
            }
        }
    }
}
