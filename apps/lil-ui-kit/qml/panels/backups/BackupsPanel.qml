// The Backups panel (OPS-084, OPS-085, APP-133; Appendix L "Words"), opened from Diagnostics. Its
// main view: the status line as the core words it (`backup.status`' `line`), with no destination
// what a backup drive is for, "Back up now", "Add a backup drive" and "Restore…", a running
// backup's phase and percent, and one card per destination (DestinationCard). "Add a backup
// drive" shows AddDrive, then, after the add that made the password, the recovery sheet
// (RecoverySheet), once; "Restore…" shows RestoreView.
//
// The add stands only once the core hears the sheet is on screen (Appendix L "The recovery sheet"):
// after the first frame drawn with the sheet in view, the panel sends `backup/sheet_shown` for the
// add's destination, once. When the core refuses it (too late, or the add is already undone), the
// sheet is replaced at once by words saying the drive wasn't added, and the password isn't shown
// again. When the answer doesn't come (the connection closed, or no answer in time), the core may
// have heard it: the sheet stays, and so does the quit hold, till the panel, connected again,
// reads `backup/add_state`, which changes nothing: `waiting` or `undoing`, it reads it again
// 2 s later; `stood`, the hold ends as after an `ok`; `undone`, the sheet goes as for a refusal.
// The add itself is never sent again: its key may be released, and it would run as a new add.
//
// It reads `backup.status` when it is first shown and each time it is shown again, and follows
// the `backups` topic while shown (ToolRead): each `backup_changed` reads the status again. A run's
// phase comes from those events and the status; its percent from its job's progress on `job:<id>`
// (the event's `job`, or `backup.run`'s answer), followed while the run is out.
//
// Adding and removing a drive ask a confirmation of every caller (CORE-109): the shell's
// Confirmations panel shows it (`shell.openPanelOn`), and the call stays open until it is
// answered. A refusal says the core's words in the banner. A remove can wait for an add or a check
// of another drive, which take as long as that drive does: 15 s after its confirmation was answered
// it says so (SlowWait), with "Hide"; its answer is still taken. Nothing here logs anything: a label, a
// path and the recovery sheet's words reach only the screen, as plain text.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "BackupWords.js" as Words

Rectangle {
    id: root

    required property var core
    required property string title

    // The shell (openPanelOn), or null.
    property var shell: null
    // What "Open folder" opens: Qt's own, or a test's fake.
    property var openExternally: url => Qt.openUrlExternally(url)
    // What prints and saves the recovery sheet (RecoverySheet): Lilith.Shim's SheetOut, or a test's
    // fake.
    property var sheetOut: SheetOut

    // How long a slow call is waited on before the panel or its add and restore views say so
    // (SlowWait).
    property int slowAfter: CoreCall.SLOW_WAIT_MS

    // "main", "add", "restore" or "sheet".
    property string view: "main"

    // Whether the panel is live. A flicker (floating and re-docking moves the item) isn't a hide.
    property bool shown: false
    readonly property bool isOnScreen: visible && width > 0 && height > 0
                                       && Window.window !== null && Window.window.visible
    property real nowMs: Date.now()

    readonly property var status: statusRead.result
    readonly property var destinations: status && status.destinations ? status.destinations : []
    // Those a backup or a restore can use: not one LILITH is still checking (`checking`).
    readonly property var usable: destinations.filter(d => !d.checking)
    readonly property bool running: !!status && status.state === "running" && !!status.running
    // The run that is out: its job (followed for its percent), the phase the newest change or read
    // gave, and the percent its job reported in that phase (null for none yet).
    property string runJob: ""
    property string runPhase: ""
    property var runPercent: null
    property var _runSubscription: null
    property var _runCall: null
    // A drive is still being added: if the add makes the password, its recovery sheet comes when it
    // answers (the panel can't tell whether it will, so any add counts).
    readonly property bool sheetAwaited: addDrive.adding
    // The confirmation the add that is out still waits for, "" for none.
    readonly property string awaitedConfirmation: addDrive.awaitedConfirmation
    // Both the status and the add view's own `backup.destinations` answer list a destination: a
    // password was made before (the shell's quit ask words). Either listing none, or not read, is
    // taken as none.
    readonly property bool hasDestination: destinations.length > 0 && !!addDrive.answer
                                           && Array.isArray(addDrive.answer.destinations)
                                           && addDrive.answer.destinations.length > 0
    // A recovery sheet is open and "I have stored this" isn't checked, or may yet come: the shell
    // holds the main window's close and asks first (ShellWindow.holdsClose). It carries no secret.
    // Also while it isn't known whether the core heard that the sheet is on screen (`_ackUnsure`).
    readonly property bool sheetPending: (!!sheetLoader.item && !sheetLoader.item.stored) || sheetAwaited
                                         || _ackUnsure

    // The destination whose remove is out, "" for none.
    property string removingId: ""
    // The confirmation that remove waits for, and whether its slow line was hidden.
    readonly property ConfirmationWait removeConfirmation: ConfirmationWait {
        core: root.core
    }
    property bool _removeWaitHidden: false

    // The add whose recovery sheet is open: its destination's id and label (as shown).
    property string sheetDestination: ""
    property string sheetLabel: ""
    // Its `backup/sheet_shown` isn't sent yet; it goes after the next frame drawn while the sheet is
    // in view (`_ackArmed`).
    property bool _ackDue: false
    readonly property bool _ackArmed: _ackDue && view === "sheet" && isOnScreen && !!sheetLoader.item
                                      && sheetLoader.item.visible
    // Its `backup/sheet_shown` got no answer: whether the add stood is read once connected
    // (`confirmAdd`, `backup/add_state`). `_ackCheck` is that read, while it is out.
    property bool _ackUnsure: false
    property var _ackCheck: null
    // While that is read: the core's reason the add isn't decided yet (`backup/add_state`'s
    // `reason`, "" for none), and whether 15 s went by without an answer that decides it.
    property string _ackReason: ""
    property bool _ackSlow: false
    // Under the sheet while that is read: the reason's line, else after 15 s the slow line. With
    // the sheet closed meanwhile, under the panel's status instead (`ackNoteText`).
    readonly property string ackNote: {
        if (!_ackUnsure)
            return ""
        if (_ackReason === "drive_away")
            return "Plug " + sheetLabel + " back in so LILITH can tell whether it was added. Keep this sheet until then."
        if (_ackReason === "unreadable")
            return "LILITH can't read " + sheetLabel + " right now, so it can't tell yet whether it was added. Keep this sheet until it can."
        return _ackSlow ? "This is taking longer than usual." : ""
    }
    // The codes of the core's own refusals of `backup/sheet_shown`: only these say the drive
    // wasn't added. Any other error (the bridge's `core.unreachable`, …) may have been heard.
    readonly property var _ackRefusals: ["backup.busy", "state.unavailable", "caller.not_allowed",
                                          "params.invalid", "core.draining"]

    // The status's percent only for the phase shown: a change of phase comes before the read.
    readonly property string runningText: {
        if (!running)
            return ""
        const phase = runPhase !== "" ? runPhase : status.running.phase
        return Words.runningLine(phase, runPercent !== null ? runPercent
                                        : status.running.phase === phase ? status.running.percent : null)
    }

    readonly property alias statusRead: statusRead
    readonly property alias banner: banner
    readonly property alias bannerDetails: bannerDetails
    readonly property alias scroller: scroller
    readonly property alias statusText: statusText
    readonly property alias ackNoteText: ackNoteText
    readonly property alias introText: introText
    readonly property alias runningLine: runningLine
    readonly property alias backUpButton: backUpButton
    readonly property alias addButton: addButton
    readonly property alias restoreButton: restoreButton
    readonly property alias cardRepeater: cardRepeater
    readonly property alias removeWait: removeWait
    readonly property alias addDrive: addDrive
    readonly property alias restoreView: restoreView
    readonly property alias sheetLoader: sheetLoader

    color: Theme.surface

    Accessible.role: Accessible.Pane
    Accessible.name: title

    onIsOnScreenChanged: settle.restart()
    Component.onCompleted: settle.restart()

    Timer {
        id: settle
        interval: root.isOnScreen ? 50 : 500
        onTriggered: root.shown = root.isOnScreen
    }

    // `<when>` moves on while shown.
    Timer {
        interval: 30000
        repeat: true
        running: root.shown
        onTriggered: root.nowMs = Date.now()
    }

    ToolRead {
        id: statusRead
        core: root.core
        tool: "backup.status"
        topic: "backups"
        active: root.shown
        onTopicEvent: data => root.changed(data)
        onAnswered: (structured, current) => root.statusAnswered(structured, current)
    }

    // A `backup_changed` event.
    function changed(data) {
        if (!data || data.kind !== "backup_changed")
            return
        statusRead.eventApplied()
        if (data.state === "running") {
            if (typeof data.job === "string" && data.job !== "")
                followRun(data.job)
            if (typeof data.phase === "string" && data.phase !== runPhase) {
                runPhase = data.phase
                runPercent = null
            }
        } else {
            endRun()
        }
        statusRead.request()
    }

    // A status read: one that was out when a change came is older than that change.
    function statusAnswered(s, current) {
        nowMs = Date.now()
        if (!current || !s)
            return
        if (s.state === "running" && s.running) {
            if (s.running.phase !== runPhase) {
                runPhase = s.running.phase
                runPercent = null
            }
        } else {
            endRun()
        }
    }

    // Follows the run's job for its percent.
    function followRun(job) {
        if (job === runJob)
            return
        if (_runSubscription)
            _runSubscription.unsubscribe()
        runJob = job
        _runSubscription = CoreCall.subscribe(core, "job:" + job, root, (kind, seq, data) => {
            if (kind !== "event" || !data || job !== root.runJob)
                return
            if (data.kind === "progress" && Number(data.max) > 0)
                root.runPercent = Math.floor(100 * Number(data.value) / Number(data.max))
        })
    }

    function endRun() {
        if (_runSubscription) {
            _runSubscription.unsubscribe()
            _runSubscription = null
        }
        runJob = ""
        runPhase = ""
        runPercent = null
    }

    // The detail (the backup tool's own text) of the problem the banner says, under it in
    // `bannerDetails`; "" for none.
    property string problemDetail: ""

    function showProblem(error) {
        problemDetail = error && error.detail && error.detail.text ? String(error.detail.text) : ""
        banner.kind = "danger"
        banner.show(Words.shown(core, error && error.message ? error.message : "The core didn't answer.", 400))
    }

    // A call waits for its confirmation: the shared dialog shows it.
    function askConfirmation(id) {
        if (shell && typeof shell.openPanelOn === "function")
            shell.openPanelOn("confirmations", "showConfirmation", id, true)
    }

    function backUp() {
        if (_runCall)
            return
        banner.close()
        _runCall = CoreCall.call(core, "backup.run", {}, {
            owner: root,
            ok: r => {
                root._runCall = null
                const job = r.structured && r.structured.job ? r.structured.job.job_id : ""
                if (typeof job === "string" && job !== "")
                    root.followRun(job)
                root.statusRead.request()
            },
            error: e => {
                root._runCall = null
                root.showProblem(e)
            }
        })
    }

    function remove(id) {
        if (removingId !== "")
            return
        banner.close()
        removingId = id
        _removeWaitHidden = false
        CoreCall.call(core, "backup.destination_remove", {id: id}, {
            owner: root,
            pending: p => {
                if (p && typeof p.confirmation_id === "string") {
                    root.removeConfirmation.start(p.confirmation_id)
                    root.askConfirmation(p.confirmation_id)
                }
            },
            ok: () => {
                root.removeEnded()
                root.statusRead.request()
            },
            error: e => {
                root.removeEnded()
                root.showProblem(e)
            }
        })
    }

    function removeEnded() {
        removeConfirmation.end()
        removingId = ""
    }

    function showView(v) {
        banner.close()
        view = v
        if (v === "add")
            addDrive.open()
        else if (v === "restore")
            restoreView.open()
        Qt.callLater(focusView)
    }

    // Restore, with `what` ({kind: "file", path} or {kind: "workspace"}) filled in: Diagnostics'
    // "Restore from backup" (the shell's openPanelOn). Nothing while the recovery sheet is open or
    // an add that may make it is out: those keep the panel.
    function showRestore(what, focus) {
        if (sheetPending)
            return
        showView("restore")
        restoreView.fill(what && what.kind, what && what.path)
    }

    function focusView() {
        if (view === "add")
            addDrive.backButton.forceActiveFocus(Qt.TabFocusReason)
        else if (view === "restore")
            restoreView.focusFirst()
        else if (view === "sheet" && sheetLoader.item)
            sheetLoader.item.focusFirst()
        else
            addButton.forceActiveFocus(Qt.TabFocusReason)
    }

    // The add's answer: the recovery sheet when it made the password, once. `sheetText` goes to
    // the sheet and nowhere else; `destination` is the add's record.
    function added(destination, sheetText) {
        statusRead.request()
        if (sheetText === "") {
            showView("main")
            return
        }
        sheetDestination = destination && destination.id ? String(destination.id) : ""
        sheetLabel = destination && destination.label ? Words.shown(core, destination.label, 64) : "the drive"
        _ackDue = sheetDestination !== ""
        sheetLoader.active = true
        sheetLoader.item.text = sheetText
        if (shell && typeof shell.openPanelOn === "function")
            shell.openPanelOn("backups", "", "", true)
        showView("sheet")
    }

    // Brings the open recovery sheet back to view, with the keyboard (the shell's quit ask); while
    // the add that may make it is out, the add's view, as it stands (not read again).
    function showSheet() {
        if (sheetLoader.item) {
            showView("sheet")
        } else if (sheetAwaited) {
            view = "add"
            Qt.callLater(focusView)
        }
    }

    function sheetClosed() {
        _ackDue = false
        sheetLoader.active = false
        showView("main")
    }

    // A frame was drawn with the sheet in view: the core hears it is on screen, once.
    function sheetDrawn() {
        if (!_ackArmed)
            return
        _ackDue = false
        CoreCall.sheetShown(core, sheetDestination, {
            owner: root,
            ok: () => {},
            error: e => {
                if (e && root._ackRefusals.indexOf(e.code) >= 0) {
                    root.sheetLost()
                } else {
                    root._ackReason = ""
                    root._ackSlow = false
                    root._ackUnsure = true
                    root.confirmAdd()
                }
            }
        })
    }

    // The add wasn't added: the sheet is replaced; closed meanwhile, the banner says it.
    function sheetLost() {
        _ackUnsure = false
        const words = "LILITH didn't hear back in time, so " + sheetLabel + " wasn't added. Add it again."
        if (sheetLoader.item) {
            sheetLoader.item.lose(words)
        } else {
            problemDetail = ""
            banner.kind = "danger"
            banner.show(words)
        }
        statusRead.request()
    }

    // Whether the add whose acknowledgement got no answer stood (`backup/add_state`), read once
    // connected: `waiting` or `undoing` is read again in 2 s, for as long as it takes (its reason,
    // if any, kept for `ackNote`); `stood` ends the hold; `undone` loses the sheet. A read that
    // fails is made again at the next connection, or in 2 s.
    function confirmAdd() {
        if (!_ackUnsure || _ackCheck !== null || !core || core.connection !== "ready")
            return
        _ackCheck = CoreCall.addState(core, sheetDestination, {
            owner: root,
            ok: r => {
                root._ackCheck = null
                if (!root._ackUnsure)
                    return
                const state = r && r.state
                if (state === "stood") {
                    root._ackUnsure = false
                    root.statusRead.request()
                } else if (state === "undone") {
                    root.sheetLost()
                } else {
                    root._ackReason = (r && r.reason) || ""
                    ackRetry.restart()
                }
            },
            error: () => {
                root._ackCheck = null
                ackRetry.restart()
            }
        })
    }

    Timer {
        id: ackRetry
        interval: 2000
        onTriggered: root.confirmAdd()
    }

    // 15 s of reads that don't decide the add: the slow line (`ackNote`).
    Timer {
        interval: CoreCall.SLOW_WAIT_MS
        running: root._ackUnsure
        onTriggered: root._ackSlow = true
    }

    Connections {
        target: root.core
        function onConnectionChanged() {
            root.confirmAdd()
        }
    }

    LBanner {
        id: banner
        width: parent.width
        onVisibleChanged: if (!visible) root.problemDetail = ""
    }

    ErrorDetails {
        id: bannerDetails
        anchors.top: banner.bottom
        x: Theme.spacing
        width: parent.width - 2 * Theme.spacing
        core: root.core
        detail: banner.visible ? root.problemDetail : ""
    }

    Flickable {
        id: scroller

        anchors.top: bannerDetails.visible ? bannerDetails.bottom : banner.visible ? banner.bottom : parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.spacing
        clip: true
        contentWidth: width
        contentHeight: content.height
        boundsBehavior: Flickable.StopAtBounds
        // The keyboard scrolls it: one tab stop, then the arrows, Page Up and Page Down, Home and
        // End.
        activeFocusOnTab: true

        Accessible.role: Accessible.Pane
        Accessible.name: root.title

        function scrollBy(dy) {
            contentY = Math.max(0, Math.min(contentHeight - height, contentY + dy))
        }

        // A tab stop that is scrolled away comes into view.
        function reveal(item) {
            if (!item || item === scroller)
                return
            let inside = false
            for (let p = item.parent; p && !inside; p = p.parent)
                inside = p === content
            if (!inside)
                return
            const top = item.mapToItem(content, 0, 0).y
            if (top < contentY)
                contentY = Math.max(0, top)
            else if (top + item.height > contentY + height)
                contentY = Math.min(Math.max(0, contentHeight - height), top + item.height - height)
        }

        Keys.onUpPressed: scrollBy(-40)
        Keys.onDownPressed: scrollBy(40)
        Keys.onPressed: event => {
            if (event.key === Qt.Key_PageUp)
                scrollBy(-height)
            else if (event.key === Qt.Key_PageDown)
                scrollBy(height)
            else if (event.key === Qt.Key_Home)
                contentY = 0
            else if (event.key === Qt.Key_End)
                scrollBy(contentHeight)
            else
                return
            event.accepted = true
        }

        Connections {
            target: root.Window.window
            function onActiveFocusItemChanged() {
                scroller.reveal(root.Window.window.activeFocusItem)
            }
        }

        Connections {
            target: root.Window.window
            enabled: root._ackArmed
            function onFrameSwapped() {
                root.sheetDrawn()
            }
        }

        Column {
            id: content
            width: Math.min(scroller.width, 720)
            spacing: Theme.spacing

            // The main view.
            Column {
                id: mainView
                width: parent.width
                visible: root.view === "main"
                spacing: Theme.spacing

                Text {
                    width: parent.width
                    text: root.title
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize + 2
                    font.bold: true
                    Accessible.role: Accessible.Heading
                    Accessible.name: text
                }

                Text {
                    id: statusText
                    width: parent.width
                    // A running backup's own line carries its phase and live percent instead.
                    visible: text !== "" && !runningLine.visible
                    text: root.status ? Words.shown(root.core, root.status.line, 400)
                          : statusRead.error ? Words.statusProblem(root.core, statusRead.error) : ""
                    textFormat: Text.PlainText
                    color: Words.statusWarns(root.status) ? Theme.warning : Theme.text
                    font.pixelSize: Theme.fontSize
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                // The sheet was closed while it isn't known whether its add stood: the reason's
                // line or the slow line (`ackNote`) shows here, the hold stays (`sheetPending`), and
                // an add then undone says so in the banner (`sheetLost`).
                Text {
                    id: ackNoteText
                    width: parent.width
                    visible: text !== ""
                    text: sheetLoader.item ? "" : root.ackNote
                    textFormat: Text.PlainText
                    color: Theme.warning
                    font.pixelSize: Theme.fontSize
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                Text {
                    id: introText
                    width: parent.width
                    visible: !!root.status && root.destinations.length === 0
                    text: "Keep a copy of your work on a second drive: an external drive, or another disk in this PC. "
                          + "Backups are encrypted before they are written."
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                Text {
                    id: runningLine
                    width: parent.width
                    visible: root.running
                    text: root.runningText
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                Flow {
                    width: parent.width
                    spacing: Theme.spacing

                    LButton {
                        id: backUpButton
                        primary: true
                        text: "Back up now"
                        enabled: root.usable.length > 0 && !root.running && root._runCall === null
                        onClicked: root.backUp()
                    }

                    LButton {
                        id: addButton
                        text: "Add a backup drive"
                        onClicked: root.showView("add")
                    }

                    LButton {
                        id: restoreButton
                        text: "Restore…"
                        enabled: root.usable.length > 0
                        onClicked: root.showView("restore")
                    }
                }

                SlowWait {
                    id: removeWait
                    width: parent.width
                    waiting: root.removingId !== "" && root.removeConfirmation.awaited === ""
                             && !root._removeWaitHidden
                    after: root.slowAfter
                    action: "Hide"
                    onActed: root._removeWaitHidden = true
                }

                Repeater {
                    id: cardRepeater
                    model: root.destinations
                    delegate: DestinationCard {
                        required property var modelData
                        width: mainView.width
                        core: root.core
                        destination: modelData
                        elsewhereOk: Words.newestElsewhere(root.destinations, modelData.id)
                        nowMs: root.nowMs
                        removing: root.removingId !== ""
                        onRemoveAsked: id => root.remove(id)
                    }
                }
            }

            AddDrive {
                id: addDrive
                width: parent.width
                visible: root.view === "add"
                core: root.core
                slowAfter: root.slowAfter
                onConfirmationAsked: id => root.askConfirmation(id)
                onAdded: (destination, sheetText) => root.added(destination, sheetText)
                onBack: root.showView("main")
            }

            RestoreView {
                id: restoreView
                width: parent.width
                visible: root.view === "restore"
                core: root.core
                slowAfter: root.slowAfter
                destinations: root.usable
                openExternally: root.openExternally
                onBack: root.showView("main")
            }

            Loader {
                id: sheetLoader
                width: parent.width
                active: false
                visible: root.view === "sheet"
                sourceComponent: RecoverySheet {
                    width: sheetLoader.width
                    sheetOut: root.sheetOut
                    suggestedName: "LILITH recovery sheet.txt"
                    note: root.ackNote
                    onClosed: root.sheetClosed()
                }
            }
        }
    }

    // Where the view is scrolled to, and that there is more.
    Rectangle {
        visible: scroller.visibleArea.heightRatio < 1
        x: scroller.x + scroller.width - width
        y: scroller.y + scroller.visibleArea.yPosition * scroller.height
        width: 3
        height: Math.max(16, scroller.visibleArea.heightRatio * scroller.height)
        radius: 1
        color: Theme.textMuted
    }

    // The keyboard focus on the view.
    Rectangle {
        visible: scroller.activeFocus
        x: scroller.x - 2
        y: scroller.y - 2
        width: scroller.width + 4
        height: scroller.height + 4
        color: "transparent"
        border.color: Theme.focus
        border.width: Theme.focusWidth
    }
}
