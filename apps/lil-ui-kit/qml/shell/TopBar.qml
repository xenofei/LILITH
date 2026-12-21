// The top bar (APP-006): the app's name, the workspace and project switchers, and the indicators.
//
// - **Jobs** (TopBarJobs): "2 running · 3 queued", with a badge naming each paused lane and its
//   reasons. The pause control is here: its button and Ctrl+Shift+P (togglePause, wired by the shell)
//   call `app/queue.pause` or `app/queue.resume {lane: "gpu-heavy"}`, as QueueControls does. They act
//   only on current state (TopBarJobs.current); a press that can't says why in `notice`, as does a
//   refusal, and a new attempt clears it.
// - **Spend** ("41 % of cap"): the highest `ratio_permille` of `caps.get` over the rows without
//   `invalid`, as a whole percent, and nothing at all when there are no caps. A cap whose value
//   doesn't parse counts as exceeded and calls are refused, so "Cap invalid" takes over from the
//   figure. The `caps` topic says nothing about spend between alerts, so `caps.get` is read again on
//   `caps` and `usage` events and when a job ends, at most once a second. A failed read is asked
//   again after 1 s, doubling up to 30 s while connected, and at once on `ready` while it has none. While
//   a read has failed, the figure is muted and its name says it isn't current; if the first one failed,
//   "Spend —" stands for it.
// - **GPU** ("GPU 63 % · 9.5 / 16 GiB · 71 °C"): the `telemetry` topic's samples, whose throttle is
//   Core's (APP-027).
// - **Connection:** `Core.connection` in words; "Not answering" while the core is connected but
//   doesn't answer (APP-034), which the bar treats as having no connection. While connected, the
//   core can still refuse this session: another client moved the default (`lil workspace use`, an agent), and it serves only
//   the default. `movedReason` says so, from the `workspace` topic's `default_changed`, or from any
//   read here refused with `workspace.unsupported` (a hand-edited suite.toml publishes nothing); the
//   connection banner and both switchers then offer "Use the default workspace". A new hello ends it
//   (not a spell of "Not answering": that is the same connection, whose refusal stands),
//   and so does a read made after the refusal and served again (suite.toml edited back by hand, which
//   publishes nothing): while it stands the bar asks again with a backoff. A "Make this the default"
//   whose own hello then fails is such a refusal too (`defaultSwitchFailed`), and the notice it
//   raised goes with it.
//
// Without a connection no figure is live: the GPU and the jobs read "—", the spend is muted, and the
// badge goes. While the core refuses this session the jobs and the spend do the same; the GPU's
// readings don't depend on the workspace.
//
// The Point and note button (QA-091) starts pointing (`picker`, LilShim.picker), as the shortcut
// map's `notes.pick` (Ctrl+Shift+N, wired by the shell) does, and is checked while pointing lasts.
// "Show Point and note" (desktop.get's `show_point_and_note`) shows or hides it, the key not: it
// shows until the core says otherwise. It is read (ToolRead) while the core is ready, again on
// the `desktop` topic's `resync_required` or a snapshot, and taken from its `settings` events; a
// read that fails leaves it as it was.
//
// The app switcher has only this app in M1 (APP-164: the plain name first, the proper name beneath
// it), so it is a label until there is a second. The assistant toggle shows, off and disabled; a tab
// stop around it says why, to the keyboard and to a screen reader.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "../panels/hardware/HardwareFormat.js" as Format
import "../panels/jobs/PausedText.js" as PausedText

Rectangle {
    id: root

    required property var core

    readonly property bool coreReady: !!core && core.connection === "ready"
    // telemetry's snapshot, null until the first sample.
    property var snapshot: null
    // caps.get's view, null until it is read.
    property var capsView: null
    // The highest ratio over the rows that can be measured, -1 with none.
    readonly property int capPermille: {
        let top = -1
        for (const row of capsView ? capsView.caps || [] : []) {
            if (!row.invalid && row.ratio_permille > top)
                top = row.ratio_permille
        }
        return top
    }
    readonly property bool capInvalid: !!capsView && (capsView.caps || []).some(row => row.invalid)
    readonly property var gpuLane: jobs.lanes["gpu-heavy"] || null
    readonly property bool yourPause: !!gpuLane && (gpuLane.reasons || []).indexOf("manual") >= 0
    // "GPU work paused by you", one for each paused lane.
    readonly property string pausedText: {
        const out = []
        for (const lane of Object.keys(jobs.lanes).sort()) {
            const state = jobs.lanes[lane]
            if (state.paused) {
                const words = PausedText.reasonWords(state.reasons, core)
                out.push(PausedText.laneLabel(lane, core) + " paused" + (words !== "" ? " " + words : ""))
            }
        }
        return out.join("; ")
    }

    property alias jobs: jobs
    property alias notice: notice
    property alias appName: appName
    property alias workspaceSwitcher: workspaceSwitcher
    property alias projectSwitcher: projectSwitcher
    property alias jobsIndicator: jobsIndicator
    property alias pausedBadge: pausedBadge
    property alias pausedHolder: pausedHolder
    property alias pauseButton: pauseButton
    property alias spendIndicator: spendIndicator
    property alias gpuIndicator: gpuIndicator
    property alias connectionIndicator: connectionIndicator
    property alias assistantHolder: assistantHolder
    property alias assistantToggle: assistantToggle
    property alias assistantTip: assistantTip
    readonly property string assistantReason: "The assistant arrives in a later version"
    property alias pointButton: pointButton
    property alias pointTip: pointTip
    // Point and note's picker: LilShim.picker, or a test's fake.
    property var picker: LilShim.picker
    // "Show Point and note", the core's word; on until it says otherwise.
    property bool showPointAndNote: true
    // The shortcut map's keys for `notes.pick`, for the tooltip.
    readonly property string pointKeys: {
        const b = JSON.parse(ShellState.shortcuts()).find(b => b.action === "notes.pick")
        return b ? b.keys : ""
    }

    property var _pauseCall: null
    property real _pauseAnswered: 0
    property bool _capsReading: false
    property bool _capsDue: false
    property bool _capsFailed: false
    // The last caps.get ended in an error while connected (not a read skipped for want of a connection).
    property bool _capsReadFailed: false
    property int _capsRetryMs: 0
    // What `notice` holds from the pause control: "wait" (a press had to wait; it goes when the wait
    // is over), "refusal" (it goes with the next attempt), else "" (not the pause control's: stays).
    property string _pauseNotice
    // See the header. Shown text; empty while the core serves this session.
    property string movedReason
    // `core.connection` as the bar last saw it: ready <-> not_answering is the same connection.
    property string _connectionSeen
    // How many refusals the bar has been told of: a read made before the last one doesn't speak for
    // the core as it is now, and doesn't end the refusal.
    property int _refusals: 0
    // The notice on the bar is the switcher's "couldn't switch to it", raised with a refusal: it goes
    // when that refusal ends.
    property bool _defaultNotice: false
    // The GPU lane's pause as it was when the pause control's notice was raised ("refusal").
    property string _refusedPause
    // What the bar's items leave of its width: all of it pushes the indicators to the right. When
    // they don't all fit they wrap to a next line instead, so none is out of reach.
    readonly property real _spare: {
        let used = 2 * bar.padding
        for (const item of [appName, workspaceSwitcher, projectSwitcher, jobsIndicator, pausedHolder,
                            pauseButton, spendIndicator, gpuIndicator, connectionIndicator, pointButton,
                            assistantHolder]) {
            if (item.visible)
                used += item.width + bar.spacing
        }
        return Math.max(0, Math.floor(bar.width - used) - 1)
    }

    implicitHeight: column.implicitHeight
    color: Theme.surface

    function jobsText() {
        if (!jobs.current || movedReason !== "")
            return "—"
        const queued = MoneyText.count(jobs.capped >= 0 ? jobs.capped : jobs.queued)
        return MoneyText.count(jobs.running) + " running · " + queued + (jobs.capped >= 0 ? "+" : "") + " queued"
    }

    function spendText() {
        if (capInvalid)
            return "Cap invalid"
        if (capPermille >= 0)
            return Math.floor(capPermille / 10) + " % of cap"
        return _capsReadFailed && !capsView ? "Spend —" : ""
    }

    function spendName() {
        if (capInvalid)
            return "Spend this month: a cap's value can't be read, so calls are refused"
        const said = "Spend this month: " + (capsView ? spendText() : "not known")
        return _capsReadFailed ? said + ", not current: reading again" : said
    }

    function gpuText() {
        const g = coreReady && snapshot ? snapshot.gpu : null
        if (!g || !g.measured)
            return "GPU —"
        return "GPU " + Format.percent(g.util_pct) + " · " + Format.gibOf(g.vram_used_mib, g.vram_total_mib)
               + " · " + g.temp_c + " °C"
    }

    function connectionText() {
        switch (core ? core.connection : "") {
        case "ready": return movedReason !== "" ? "Workspace refused" : "Connected"
        case "connecting": return "Connecting…"
        case "reconnecting": return "Reconnecting…"
        // Connected, but the core hasn't answered for a while (APP-034, runtime.rs `NOT_ANSWERING`).
        case "not_answering": return "Not answering"
        case "incompatible": return "Core incompatible"
        // The core words its own states (runtime.rs `unavailable_json`), the bar's and the banner's alike.
        case "unavailable": return core.unavailable && core.unavailable.label ? core.unavailable.label : "Core unavailable"
        default: return "Core unavailable"
        }
    }

    // One call at a time, and none for a double-click's length after an answer: the core answers at
    // once, so without that a double-click pauses and then resumes, withdrawing the prompts on the
    // way (as the Jobs panel's own control). The button stays enabled, so it keeps the focus.
    function togglePause() {
        // A clock set back makes the last answer later than now: that is no double-click.
        const since = Date.now() - _pauseAnswered
        if (_pauseCall || (since >= 0 && since < Qt.styleHints.mouseDoubleClickInterval))
            return
        if (!coreReady || !jobs.current) {
            showNotice(coreReady ? "Wait a moment: the state of GPU work is still loading."
                                 : "GPU work can't be paused or resumed until the core is connected.", "warning")
            _pauseNotice = "wait"
            return
        }
        if (_pauseNotice !== "")
            notice.close()
        _pauseNotice = ""
        const resume = yourPause
        _pauseCall = CoreCall.appCall(core, resume ? "app/queue.resume" : "app/queue.pause", {lane: "gpu-heavy"}, {
            owner: root,
            ok: state => {
                root._pauseCall = null
                root._pauseAnswered = Date.now()
                root.jobs.applyLanes([state])
            },
            error: e => {
                root._pauseCall = null
                root.showNotice((resume ? "Couldn't resume GPU work: " : "Couldn't pause GPU work: ")
                                + root.core.shownText(e && e.message ? String(e.message) : "the core didn't answer.", 300),
                                "danger")
                root._pauseNotice = "refusal"
                root._refusedPause = root.pauseState()
            },
            pending: () => {
                root._pauseCall = null
                root._pauseAnswered = Date.now()
            }
        })
    }

    // Starts pointing; nothing while it lasts.
    function startPointing() {
        if (!picker.active)
            picker.start()
    }

    function applyDesktop(settings) {
        if (settings)
            showPointAndNote = settings.show_point_and_note !== false
    }

    // The GPU lane's pause, as a string to compare.
    function pauseState() {
        return gpuLane ? String(!!gpuLane.paused) + ":" + (gpuLane.reasons || []).join(",") : ""
    }

    function showNotice(text, kind) {
        _pauseNotice = ""
        _defaultNotice = false
        notice.kind = kind
        notice.show(text)
    }

    function folderName(path) {
        const parts = String(path || "").split(/[\\/]/).filter(p => p !== "")
        return parts.length > 0 ? parts[parts.length - 1] : String(path || "")
    }

    function refuse(text) {
        _refusals++
        movedReason = text
    }

    // A read was refused with `workspace.unsupported`, while this switcher isn't moving the default.
    // While a refusal already stands its words stay (another client's move says which folder; the
    // core's own say to run a command): a later read refused only counts, so that a read made before
    // it can't end the refusal.
    function noteRefused(message) {
        if (workspaceSwitcher.changingDefault())
            return
        if (movedReason !== "")
            _refusals++
        else
            refuse(core.shownText(message, 300))
    }

    function movedWords(folder) {
        return core.shownText(folder, 60)
               + " became the default workspace, and this core serves only the default, so it refuses this one's calls."
    }

    function onWorkspaceEvent(kind, data) {
        if (kind === "event" && data && data.kind === "volume_warning") {
            volumeWarned(data)
            return
        }
        if (kind !== "event" || !data || data.kind !== "default_changed" || !core.workspace)
            return
        if (String(data.id) === String(core.workspace.id))
            movedReason = ""
        else if (!workspaceSwitcher.changingDefault())
            refuse(movedWords(folderName(data.path)))
    }

    // The served workspace's volume check (`volume_warning {id, path, warnings}`, once per open of
    // it): a network or cloud-synced folder, a volume without stable ids. It stays until it is
    // closed. Another workspace's open (a create elsewhere) says nothing here, words the notice
    // already says ("Make this the default" says them with its answer) aren't said again, and a
    // session with no workspace has the no-workspace banner say its own.
    function volumeWarned(data) {
        if (!core.workspace || String(data.id) !== String(core.workspace.id))
            return
        const text = (data.warnings || []).map(w => core.shownText(String(w), 300)).join(" ")
        if (text === "" || (notice.visible && notice.text.indexOf(text) >= 0))
            return
        showNotice(text, "warning")
    }

    // The hello that follows "Make this the default" failed: the core serves only the new default
    // now and refuses this session's calls, and the connection banner's way out must show, as it
    // does for any other refusal. Its notice (the switcher's `noticed`, which came first) goes
    // when the refusal does.
    function onDefaultSwitchFailed(name) {
        refuse(movedWords(name))
        _defaultNotice = notice.visible
    }

    // A read made after the last refusal was served: the core serves this workspace again.
    function served(epoch) {
        if (movedReason !== "" && epoch === _refusals && !workspaceSwitcher.changingDefault())
            movedReason = ""
    }

    function askCapsAgain() {
        _capsRetryMs = _capsRetryMs === 0 ? 1000 : Math.min(_capsRetryMs * 2, 30000)
        capsRetry.interval = _capsRetryMs
        capsRetry.restart()
    }

    function readCaps() {
        if (!coreReady) {
            _capsFailed = true
            return
        }
        if (_capsReading) {
            _capsDue = true
            return
        }
        _capsReading = true
        const asked = core.workspace ? String(core.workspace.id) : ""
        const epoch = _refusals
        CoreCall.call(core, "caps.get", {}, {
            owner: root,
            ok: r => {
                root.capsView = r.structured || null
                root._capsFailed = false
                root._capsReadFailed = false
                root._capsRetryMs = 0
                if (asked === (root.core.workspace ? String(root.core.workspace.id) : ""))
                    root.served(epoch)
                // Still refused: the read was from before the refusal, and nothing else will ask.
                if (root.movedReason !== "" && root.coreReady)
                    root.askCapsAgain()
                root.capsRead()
            },
            error: e => {
                root._capsFailed = true
                // A call cut by the connection is not a failed read: `ready` reads again.
                if (root.coreReady && !(e && e.code === "core.unreachable"))
                    root._capsReadFailed = true
                if (e && e.code === "workspace.unsupported" && asked === (root.core.workspace ? String(root.core.workspace.id) : ""))
                    root.noteRefused(String(e.message))
                if (root.coreReady)
                    root.askCapsAgain()
                root.capsRead()
            }
        })
    }

    function capsRead() {
        _capsReading = false
        if (_capsDue) {
            _capsDue = false
            readCaps()
        }
    }

    function requestCapsRead() {
        if (!capsThrottle.running)
            capsThrottle.start()
    }

    function applySnapshot(s) {
        if (s && !(snapshot && s.ts < snapshot.ts))
            snapshot = s
    }

    function onTelemetry(kind, data) {
        if (kind === "resync_required")
            snapshot = null
        else if (kind === "snapshot")
            applySnapshot(data)
        else if (data && data.kind === "sample")
            applySnapshot(data.snapshot)
    }

    Component.onCompleted: {
        if (!core)
            return
        _connectionSeen = core.connection
        CoreCall.subscribe(core, "telemetry", root, (kind, seq, data) => root.onTelemetry(kind, data))
        CoreCall.subscribe(core, "caps", root, () => root.requestCapsRead())
        CoreCall.subscribe(core, "usage", root, () => root.requestCapsRead())
        CoreCall.subscribe(core, "workspace", root, (kind, seq, data) => root.onWorkspaceEvent(kind, data))
        readCaps()
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onWorkspaceChanged() {
            root.movedReason = ""
        }
        function onConnectionChanged() {
            const same = c => c === "ready" || c === "not_answering"
            if (!same(root._connectionSeen) || !same(root.core.connection))
                root.movedReason = ""
            root._connectionSeen = root.core.connection
            capsRetry.stop()
            if (root.coreReady && (root._capsFailed || !root.capsView)) {
                root._capsRetryMs = 0
                root.readCaps()
            }
        }
    }

    // Nothing else asks while a refusal stands that no read of its own has made: ask, with a backoff.
    onMovedReasonChanged: {
        if (movedReason !== "" && coreReady && !_capsReading && !capsRetry.running)
            askCapsAgain()
        if (movedReason === "" && _defaultNotice) {
            _defaultNotice = false
            notice.close()
        }
    }

    Connections {
        target: jobs
        function onCurrentChanged() {
            if (jobs.current && root._pauseNotice === "wait") {
                root._pauseNotice = ""
                notice.close()
            }
        }
        // A refusal of the pause control says what the pause was; once the GPU lane's pause is
        // something else, it describes a state that is gone.
        function onLaneUpdatesChanged() {
            if (root._pauseNotice === "refusal" && root.pauseState() !== root._refusedPause) {
                root._pauseNotice = ""
                notice.close()
            }
        }
    }

    // "Show Point and note". Never `fresh`: the Settings panel's and the first-start card's reads
    // are, and their tests tell those apart from this one by it.
    ToolRead {
        id: desktopRead
        core: root.core
        tool: "desktop.get"
        topic: "desktop"
        active: root.coreReady
        onTopicEvent: data => {
            if (data && data.kind === "settings" && data.settings) {
                desktopRead.eventApplied()
                root.applyDesktop(data.settings)
            }
        }
        onAnswered: (structured, current) => {
            if (current)
                root.applyDesktop(structured)
        }
    }

    TopBarJobs {
        id: jobs
        core: root.core
        refusalEpoch: root._refusals
        onJobEnded: root.requestCapsRead()
        onWorkspaceRefused: message => root.noteRefused(message)
        onServed: epoch => root.served(epoch)
    }

    Timer {
        id: capsThrottle
        interval: 1000
        onTriggered: root.readCaps()
    }

    Timer {
        id: capsRetry
        onTriggered: root.readCaps()
    }

    Column {
        id: column
        width: parent.width

        Flow {
            id: bar
            width: parent.width
            padding: 4
            spacing: Theme.spacing

            Column {
                id: appName
                height: 28
                Accessible.role: Accessible.StaticText
                Accessible.name: "App: Image studio, ATHANOR"

                Text {
                    text: "Image studio"
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    font.bold: true
                }
                Text {
                    text: "ATHANOR"
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize - 3
                }
            }

            WorkspaceSwitcher {
                id: workspaceSwitcher
                width: implicitWidth
                height: 28
                core: root.core
                ready: root.coreReady
                movedReason: root.movedReason
                onNoticed: (text, kind) => root.showNotice(text, kind)
                onDefaultSwitchFailed: name => root.onDefaultSwitchFailed(name)
                onWorkspaceRefused: message => root.noteRefused(message)
            }

            ProjectSwitcher {
                id: projectSwitcher
                width: implicitWidth
                height: 28
                core: root.core
                ready: root.coreReady && !!root.core.workspace
                movedReason: root.movedReason
                onWorkspaceRefused: message => root.noteRefused(message)
            }

            Item {
                width: root._spare
                height: 1
            }

            StatusIndicator {
                id: jobsIndicator
                text: root.jobsText()
                name: "Jobs: " + text
            }

            Item {
                id: pausedHolder
                visible: root.pausedText !== "" && root.jobs.current && root.movedReason === ""
                width: pausedBadge.width
                height: 28

                LBadge {
                    id: pausedBadge
                    anchors.verticalCenter: parent.verticalCenter
                    kind: "warning"
                    text: root.pausedText
                }
            }

            LButton {
                id: pauseButton
                requiresCore: true
                height: 28
                enabled: root.jobs.current
                text: root.yourPause ? "Resume GPU work" : "Pause GPU work"
                onClicked: root.togglePause()
            }

            StatusIndicator {
                id: spendIndicator
                visible: root.spendText() !== ""
                text: root.spendText()
                name: root.spendName()
                kind: !root.coreReady || root.movedReason !== "" ? "muted" : root.capInvalid ? "danger"
                      : root._capsReadFailed ? "muted" : ""
            }

            StatusIndicator {
                id: gpuIndicator
                text: root.gpuText()
            }

            StatusIndicator {
                id: connectionIndicator
                readonly property string state_: root.core ? root.core.connection : ""
                text: root.connectionText()
                name: "Core connection: " + text
                kind: state_ === "ready" ? (root.movedReason !== "" ? "danger" : "ok")
                      : state_ === "reconnecting" || state_ === "connecting" || state_ === "not_answering"
                        ? "warning" : "danger"
            }

            LIconButton {
                id: pointButton
                visible: root.showPointAndNote
                // U+2197, the kit's north-east arrow.
                glyph: "↗"
                text: "Point and note"
                checked: root.picker.active
                Accessible.checkable: true
                Accessible.checked: checked
                onClicked: root.startPointing()

                QQC.ToolTip {
                    id: pointTip
                    visible: pointButton.hovered || pointButton.visualFocus
                    text: pointButton.text + (root.pointKeys !== "" ? " (" + root.pointKeys + ")" : "")
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontSize
                }
            }

            Item {
                id: assistantHolder
                width: assistantToggle.width
                height: 28
                activeFocusOnTab: true
                Accessible.role: Accessible.StaticText
                Accessible.name: "Assistant, off: " + root.assistantReason

                HoverHandler {
                    id: assistantHover
                }

                LToggle {
                    id: assistantToggle
                    anchors.verticalCenter: parent.verticalCenter
                    enabled: false
                    text: "Assistant"
                    Accessible.description: root.assistantReason
                }

                Rectangle {
                    anchors.fill: parent
                    visible: assistantHolder.activeFocus
                    color: "transparent"
                    radius: Theme.radius
                    border.color: Theme.focus
                    border.width: Theme.focusWidth
                }

                QQC.ToolTip {
                    id: assistantTip
                    visible: assistantHover.hovered || assistantHolder.activeFocus
                    text: root.assistantReason
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontSize
                }
            }
        }

        LBanner {
            id: notice
            width: parent.width
        }
    }
}
