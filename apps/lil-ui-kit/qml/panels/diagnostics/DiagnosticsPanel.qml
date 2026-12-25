// The Diagnostics panel (ARCH-121, ARCH-126, ARCH-127, APP-134, APP-136, CORE-164, QA-083): it
// opens with one status line (QA-116), then a column of sections: the suggested setup, the open
// findings, the finding opened and Diagnostics' own health (QA-111, QA-113, QA-117); then the
// versions, the engines with their launch profile, the queue, the telemetry summary, the status
// lines (backups, keep-awake, this start's times), the notification path, the recent errors by
// code, the event log, the model inventory and the thumbnail cache (APP-038), with "Export
// diagnostics bundle".
//
// Each card reads its tools when the panel is first shown, reads them again each time it is shown
// again (at most once in 2 s, so "Run lil doctor to fix" clears once you have), and follows its
// topics while shown (ToolRead). Behind a tab it reads nothing and follows nothing; the shell keeps
// those topics followed for the event log. `shell` and `eventLog` are the shell's, filled in when it
// makes the dock (ShellWindow.createDock): with no shell the buttons that open another panel do
// nothing, and with no `eventLog` the panel keeps its own EventLogModel.
//
// A `diagnostics/` link (APP-020: a notification's click, or any program's) opens a finding or the
// list (showFinding), scrolled into view until you scroll. It runs, answers and closes nothing; a
// finding Diagnostics doesn't hold leaves the list with a line that says so, until the panel is
// no longer shown. A row pressed brings its page into view the same way, and the keyboard with it,
// unless the page's heading is in view already (openRow). However a finding was opened, it is seen
// once its page shows in the window in front, its heading in the scrolled view (FindingDetail's
// `inFront`): opening the panel or its list marks nothing.
//
// The export (QA-121): "Export diagnostics bundle" makes a preview (`diagnostics.bundle` with
// `preview: true`, nothing written outside the diagnostics folder) and opens it over the panel
// (BundlePreview), where you look through each file, search it, and save it where you pick or
// discard it. The finding opened offers the same for a bundle made from it (QA-120: with its
// `finding`), which a switch to the full form keeps, and the preview says so. While the preview is
// open the panel under it is hidden, so nothing there is clicked, scrolled, tabbed to or read out;
// the figures stay where they were scrolled to. While the panel is
// on screen and the keyboard focus is in it (or nowhere), the preview takes the focus as it opens
// and gives it back as it closes (mayMoveFocus, bundleClosed); focus in another panel stays there.
// Nothing is sent anywhere (ARCH-122). "Show in Explorer" shows the zip saved. Paths can name
// your files: they are shown as untrusted text and logged nowhere new.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "../../core/CoreGate.js" as CoreGate
import "DiagnosticsText.js" as Words

Rectangle {
    id: root

    required property var core
    required property string title

    // The shell (openPanelOn), or null.
    property var shell: null
    // The shell's EventLogModel, or null.
    property var eventLog: null
    // What reaches Explorer and the app's versions: LilShim, or a test's fake.
    property var shim: LilShim
    // The setup bridge: whether "Set up" can be offered at all. SetupBridge, or a test's fake.
    property var setup: SetupBridge

    // The bundle Show in Explorer shows; "" until there is one.
    property string exportedPath
    // The job the last failed preview's fix opens; "" for none.
    property string fixJobId
    // The error the banner shows, whose page is folded under it; null for none.
    property var bannerError: null
    property bool exporting: false
    // The bundle being made has waited `slowWaitMs` (CoreCall.SLOW_WAIT_MS; a test sets less): a
    // long call (PDF-R22), so the panel says so, and "Stop waiting" lets go of it (PDF-R23).
    property bool exportSlow: false
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS
    // The last bundle asked for: one no longer waited for is removed when it comes.
    property int _exportAsked: 0
    // The button that asked for the preview open now, which gets the focus back as it closes.
    property Item _bundleOpener: null
    // The window's last focus item, which it gives the keyboard back to once it is active again
    // (mayMoveFocus); null once that item is destroyed. The panel keeps its own: the shell's
    // record of the app's focus is its private state, and the panel also runs with no shell.
    property Item _lastFocus: null

    // Whether the cards are live. A flicker (floating and re-docking moves the item) isn't a hide.
    property bool shown: false
    readonly property bool isOnScreen: visible && width > 0 && height > 0
                                       && Window.window !== null && Window.window.visible

    readonly property alias versions: versionsCard
    readonly property alias engines: enginesCard
    readonly property alias providers: providersCard
    readonly property alias queue: queueCard
    readonly property alias telemetry: telemetryCard
    readonly property alias status: statusLines
    readonly property alias notifications: notificationCard
    readonly property alias errors: recentErrors
    readonly property alias log: eventLogCard
    readonly property alias models: modelsCard
    readonly property alias thumbCache: thumbCacheCard
    readonly property alias ownLog: ownEventLog
    readonly property alias banner: panelBanner
    readonly property alias bannerErrorPage: bannerErrorPage
    readonly property alias exportButton: exportButton
    readonly property alias exportSlowLine: exportSlowLine
    readonly property alias explorerButton: explorerButton
    readonly property alias fixButton: fixButton
    readonly property alias bundlePreview: bundlePreview
    readonly property alias scroller: scroller
    readonly property alias statusLine: statusLine
    readonly property alias findingsList: findingsList
    readonly property alias findingDetail: findingDetail
    readonly property alias suggestedSetup: suggestedSetup
    readonly property alias healthCard: healthCard

    // The finding opened in the list, or "".
    property string selectedFinding
    // The row pressed was left for its page, which isn't there yet.
    property bool _leavingRow: false
    onSelectedFindingChanged: {
        if (selectedFinding !== "")
            findingsList.gone = false
    }
    // Diagnostics' own health: the last read, or a newer `health` event's.
    property var health: null

    color: Theme.surface

    Accessible.role: Accessible.Pane
    Accessible.name: title

    // Docked or floated: the new window's focus item, though no focus changed there.
    Window.onWindowChanged: _lastFocus = Window.window ? Window.window.activeFocusItem : null

    onIsOnScreenChanged: settle.restart()

    // Read once, the line that a finding is no longer kept goes with the panel.
    onShownChanged: {
        if (!shown)
            findingsList.gone = false
    }

    Component.onCompleted: settle.restart()

    Timer {
        id: settle
        interval: root.isOnScreen ? 50 : 500
        onTriggered: root.shown = root.isOnScreen
    }

    function showJob(jobId) {
        if (shell)
            shell.openPanelOn("jobs", "showJob", jobId, true)
    }

    // Opens the finding of the row pressed. With its page's heading in view, the list and the
    // keyboard stay where they are; else the page is scrolled to, and once the finding is there the
    // keyboard follows from the row (_leaveRow).
    function openRow(findingId) {
        selectedFinding = findingId
        // Places a page that was hidden until now.
        sections.forceLayout()
        _leavingRow = !findingDetail.headingInView
        scroller.follow(_leavingRow ? findingDetail : null)
        scroller.stayed = !_leavingRow
        Qt.callLater(_leaveRow)
    }

    // Not once the view was scrolled away or the keyboard is elsewhere.
    function _leaveRow() {
        if (!_leavingRow || !findingDetail.finding)
            return
        _leavingRow = false
        if (scroller.follows(findingDetail) && findingsList.letGo(selectedFinding))
            findingDetail.takeFocus()
    }

    // Opens the finding a link names, or the list for "". A finding open already stays open under
    // the list. With `focus` the shell gave the panel the
    // keyboard: an open bundle preview, which covers all of this, takes it. Not mayMoveFocus's to
    // judge: in an inactive window it goes by the item that had the keyboard before the link.
    function showFinding(findingId, focus) {
        findingsList.gone = false
        if (findingId === "") {
            scroller.follow(findingsList)
        } else {
            if (findingId === selectedFinding)
                findingDetail.read.request()
            selectedFinding = findingId
            scroller.follow(findingDetail)
        }
        if (focus && bundlePreview.opened)
            bundlePreview.takeFocus()
    }

    // Selects the bundle in Explorer, or says why it can't.
    function showBundle() {
        if (!shim.showInExplorer(exportedPath))
            showProblem("Explorer can't show " + Words.shown(core, exportedPath, 260)
                        + ": it has moved since, it isn't a .zip file, or Explorer didn't start.")
    }

    // Makes a preview of a new bundle and opens it (QA-121); with `findingId`, a bundle made from
    // that finding (QA-120).
    function exportBundle(findingId) {
        const finding = findingId || ""
        const asked = ++_exportAsked
        exporting = true
        exportSlow = false
        fixJobId = ""
        panelBanner.close()
        const args = {preview: true}
        if (finding !== "")
            args.finding = finding
        const title = finding !== "" && findingDetail.finding ? Words.findingTitle(core, findingDetail.finding.code) : ""
        _bundleOpener = finding !== "" ? findingDetail.bundleButton : exportButton
        CoreCall.call(core, "diagnostics.bundle", args, {
            owner: root,
            slowAfterMs: root.slowWaitMs,
            slow: () => {
                if (asked === root._exportAsked)
                    root.exportSlow = true
            },
            ok: r => {
                const made = Words.isPreview(r.structured)
                if (asked !== root._exportAsked) {
                    if (made)
                        bundlePreview.discardQuietly(String(r.structured.preview))
                    return
                }
                if (!made) {
                    root._exportEnded()
                    root.showProblem("The diagnostics bundle wasn't made: " + Words.cutPreviewLine)
                    return
                }
                root.exporting = false
                root.exportSlow = false
                bundlePreview.finding = finding
                bundlePreview.findingTitle = title
                // The banner's words are of before; the panel shows nothing under the preview.
                panelBanner.close()
                bundlePreview.open(r.structured)
                if (root.mayMoveFocus())
                    bundlePreview.takeFocus()
            },
            error: e => {
                if (asked !== root._exportAsked)
                    return
                root._exportEnded()
                root.fixJobId = Words.fixJob(e)
                root.showProblem("The diagnostics bundle wasn't made: "
                                 + Words.errorText(root.core, e, root.fixJobId !== ""), e)
            }
        })
    }

    // "Stop waiting": the buttons come back; the core still makes the preview, removed when it comes.
    function stopExport() {
        ++_exportAsked
        _exportEnded()
    }

    // No preview opens: the keyboard, if it was on "Stop waiting", goes where a closed one sends it.
    function _exportEnded() {
        const held = exportSlowLine.button.activeFocus
        exporting = false
        exportSlow = false
        if (held)
            bundleClosed()
    }

    // Whether opening or closing the preview may move the keyboard focus: only while the panel is
    // on screen, and the window's focus is inside the panel or nowhere (no item, or one that holds
    // the panel, as a dock's focus scope does once the focused item went with the preview). Focus
    // in another panel, docked beside this one or in front of it, stays there: what you type
    // there is never taken. A preview that opened meanwhile doesn't take it later; Tab or a click
    // reaches it.
    // A window that isn't the active one has no focus item (Qt says none, also for the main window
    // while a floating window of the app is active), and gives the keyboard back to the item it had
    // when it is active again: so its last focus item is judged instead (_lastFocus). That one is
    // nowhere when it is gone (destroyed), hidden, or in another window now, since this window has
    // nothing to give the keyboard back to then.
    function mayMoveFocus() {
        if (!isOnScreen)
            return false
        let item = Window.activeFocusItem
        if (!item) {
            item = _lastFocus
            if (!item || !item.visible || item.Window.window !== Window.window)
                return true
        }
        for (let i = item; i; i = i.parent) {
            if (i === root)
                return true
        }
        for (let i = root.parent; i; i = i.parent) {
            if (i === item)
                return true
        }
        return false
    }

    // The preview closed (saved or discarded): the keyboard focus goes back to the button that
    // opened it; when that button is gone, to the findings list; with no finding listed, to
    // "Export diagnostics bundle"; else to the panel itself. Never to a hidden item, and only
    // when the focus may move (mayMoveFocus).
    function bundleClosed() {
        const opener = _bundleOpener
        _bundleOpener = null
        if (!mayMoveFocus())
            return
        if (opener && opener.visible && opener.enabled)
            opener.forceActiveFocus(Qt.TabFocusReason)
        else if (findingsList.focusRow())
            return
        else if (exportButton.visible && exportButton.enabled)
            exportButton.forceActiveFocus(Qt.TabFocusReason)
        else
            root.forceActiveFocus(Qt.OtherFocusReason)
    }

    // The preview saved `b` ({path, bytes, files, redactions}), in `form`, to a folder that is
    // `synced` (true, false or "unknown").
    function bundleSaved(b, synced, form) {
        exportedPath = String(b.path || "")
        bannerError = null
        panelBanner.kind = "ok"
        panelBanner.show("Saved the diagnostics bundle as " + Words.shown(core, b.path, 260) + ": "
                         + MoneyText.count(String((b.files || []).length)) + " files, "
                         + MoneyText.count(String(b.redactions || 0)) + " values removed. "
                         + Words.savedLine(synced, form))
    }

    // `error`: the ErrorBody the text says, whose page goes under the banner.
    function showProblem(text, error) {
        bannerError = error || null
        panelBanner.kind = "danger"
        panelBanner.show(text)
    }

    readonly property ToolRead desktopRead: ToolRead {
        core: root.core
        tool: "desktop.get"
        // Never the core's 10 s cache: what you fixed a moment ago shows.
        args: ({fresh: true})
        topic: "desktop"
        active: root.shown
        onTopicEvent: data => {
            // The event's notification path is as it was at the change: read it afresh.
            if (data && data.kind === "settings")
                root.desktopRead.request()
        }
    }

    readonly property ToolRead findingsRead: ToolRead {
        core: root.core
        tool: "diagnostics.findings"
        topic: "diagnostics"
        active: root.shown
        // The status line stands on it: a read that failed is made again by itself.
        retryWhenWindowEnds: true
        onTopicEvent: data => {
            // `health` also comes when a finding became not checked any more, or is checked again.
            if (data && ["finding_changed", "failure", "fix_ran", "health"].indexOf(data.kind) >= 0)
                root.findingsRead.request()
            if (data && data.kind === "health")
                root.workspacesRead.request()
        }
    }

    readonly property ToolRead healthRead: ToolRead {
        core: root.core
        tool: "diagnostics.health"
        topic: "diagnostics"
        active: root.shown
        onAnswered: (structured, current) => {
            if (current)
                root.health = structured
        }
        onTopicEvent: data => {
            if (!data || data.kind !== "health")
                return
            const health = Object.assign({}, data)
            delete health.kind
            root.health = health
            root.healthRead.eventApplied()
        }
    }

    // The workspaces' names, read while a finding is at a workspace: each place is named by it.
    readonly property bool _workspaceFinding: (findingsRead.result ? findingsRead.result.findings || [] : [])
                                              .some(f => String(f.place).startsWith("workspace:"))
    readonly property ToolRead workspacesRead: ToolRead {
        core: root.core
        tool: "workspaces.list"
        pagesOf: "workspaces"
        rowId: w => w && w.id
        active: root.shown && root._workspaceFinding
    }
    readonly property var workspaceNames: {
        const names = {}
        for (const w of (workspacesRead.result ? workspacesRead.result.workspaces || [] : [])) {
            if (w && w.id && w.name)
                names[w.id] = w.name
        }
        return names
    }
    // The ids of those the switcher offers to make the default; none while the list isn't read.
    readonly property var workspacesOffered: workspacesRead.error || !workspacesRead.result ? []
        : (workspacesRead.result.workspaces || []).filter(w => w && CoreGate.canBeDefault(w)).map(w => w.id)

    readonly property ToolRead checksRead: ToolRead {
        core: root.core
        tool: "diagnostics.checks"
        topic: "diagnostics"
        active: root.shown
        onTopicEvent: data => {
            if (data && data.kind === "check_ran")
                root.checksRead.request()
        }
    }

    // Set up publishes no event, and its result is what the notification card says.
    Connections {
        target: root.setup
        function onFinished(reportJson) {
            root.desktopRead.request()
        }
    }

    // Only while the shell gives none.
    EventLogModel {
        id: ownEventLog
        core: root.eventLog ? null : root.core
    }

    LBanner {
        id: panelBanner
        width: parent.width
        onClosed: root.bannerError = null
    }

    // The banner's error, by its code's page (QA-111).
    PageSection {
        id: bannerErrorPage
        objectName: "bannerErrorPage"
        anchors.top: panelBanner.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.spacing
        anchors.rightMargin: Theme.spacing
        visible: panelBanner.visible && page !== null
        core: root.core
        code: root.bannerError && root.bannerError.code ? String(root.bannerError.code) : ""
        title: "What this error means"
        expanded: false
    }

    DiagnosticsStatus {
        id: statusLine
        // Hidden under the preview, and off, so that the keyboard focus leaves it too; so are the
        // buttons and the figures below.
        visible: !bundlePreview.opened
        enabled: visible
        anchors.top: bannerErrorPage.visible ? bannerErrorPage.bottom : panelBanner.visible ? panelBanner.bottom : parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        core: root.core
        findings: root.findingsRead.result ? root.findingsRead.result.findings : null
        health: root.health
        error: root.findingsRead.error
    }

    Flow {
        id: header
        visible: !bundlePreview.opened
        enabled: visible
        anchors.top: statusLine.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.spacing
        spacing: Theme.spacing

        LButton {
            id: exportButton
            requiresCore: true
            text: root.exporting ? "Making the bundle…" : "Export diagnostics bundle"
            enabled: !root.exporting && !bundlePreview.opened
            onClicked: root.exportBundle()
        }

        LButton {
            id: explorerButton
            visible: root.exportedPath !== ""
            text: "Show in Explorer"
            onClicked: root.showBundle()
        }

        LButton {
            id: fixButton
            visible: root.fixJobId !== ""
            text: "Show the job"
            onClicked: root.showJob(root.fixJobId)
        }

        SlowWaitLine {
            id: exportSlowLine
            objectName: "exportSlowLine"
            shown: root.exportSlow
            buttonDescription: "Stops waiting for the bundle. The core carries on with it, and nothing is saved."
            onChosen: root.stopExport()
        }
    }

    Flickable {
        id: scroller

        visible: !bundlePreview.opened
        enabled: visible

        readonly property bool wide: width >= 900

        anchors.top: header.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.spacing
        clip: true
        contentWidth: width
        contentHeight: content.y + content.height
        boundsBehavior: Flickable.StopAtBounds
        // The keyboard scrolls it: one tab stop, then the arrows, Page Up and Page Down, Home and
        // End.
        activeFocusOnTab: true

        Accessible.role: Accessible.Pane
        Accessible.name: root.title + " figures"

        // The section a link or a row opened, kept at the top of the view as the sections over it
        // fill, until the view is scrolled any other way; null for none.
        property Item _followed: null
        property bool _following: false
        // A row was pressed with its page in view, and the view wasn't scrolled since.
        property bool stayed: false
        readonly property real _followedY: _followed ? Math.max(0, Math.min(_followed.y, contentHeight - height)) : -1

        function follows(section) {
            return _followed === section
        }

        function follow(section) {
            _followed = section
            _toFollowed()
        }

        function _toFollowed() {
            if (!_followed)
                return
            _following = true
            contentY = _followedY
            _following = false
        }

        on_FollowedYChanged: _toFollowed()
        onContentYChanged: {
            if (_following)
                return
            _followed = null
            stayed = false
        }

        function scrollBy(dy) {
            contentY = Math.max(0, Math.min(contentHeight - height, contentY + dy))
        }

        // A tab stop in the cards that is scrolled away comes into view when the focus moves to it.
        function reveal(item) {
            if (!item || item === scroller)
                return
            let inside = false
            for (let p = item.parent; p && !inside; p = p.parent)
                inside = p === sections || p === content
            if (!inside)
                return
            const top = item.mapToItem(scroller.contentItem, 0, 0).y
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
                const item = root.Window.window.activeFocusItem
                if (!item)
                    return
                // Only given back, by the list read again or by the window in front again: the view
                // stays where you scrolled it.
                const back = item === root._lastFocus || findingsList.givingBack
                root._lastFocus = item
                if (!back)
                    scroller.reveal(item)
            }
        }

        // Diagnostics' own sections, one under the other (the suggested setup, the findings, the
        // finding opened, its own health); the figures' grid follows them. A new section goes in
        // as one more item of this column.
        Column {
            id: sections
            width: scroller.width
            spacing: 2 * Theme.spacing

            SuggestedSetup {
                id: suggestedSetup
                width: parent.width
                core: root.core
                checks: root.checksRead.result ? root.checksRead.result.checks : null
            }

            FindingsList {
                id: findingsList
                width: parent.width
                core: root.core
                findings: root.findingsRead.result ? root.findingsRead.result.findings : null
                readFailed: !!root.findingsRead.error
                selectedId: root.selectedFinding
                workspaceNames: root.workspaceNames
                onSelected: findingId => root.openRow(findingId)
            }

            FindingDetail {
                id: findingDetail
                width: parent.width
                core: root.core
                active: root.shown
                readonly property real headingTop: y + heading.y
                readonly property bool headingInView: headingTop >= scroller.contentY
                    && headingTop + heading.height <= scroller.contentY + scroller.height
                onFindingChanged: Qt.callLater(root._leaveRow)
                // By the window's focus item, which only the window with the keyboard has:
                // `Window.active` also holds while a window over it (a floating panel) is the
                // active one.
                inFront: root.isOnScreen && root.Window.activeFocusItem !== null
                         && root.Window.window.visibility !== Window.Minimized
                         && OpenPrompts.count === 0 && !bundlePreview.opened && headingInView
                findingId: root.selectedFinding
                workspaceNames: root.workspaceNames
                workspacesOffered: root.workspacesOffered
                onShowJob: jobId => root.showJob(jobId)
                bundleEnabled: !root.exporting && !bundlePreview.opened
                onBundleAsked: findingId => root.exportBundle(findingId)
                onUnknown: {
                    // Opened by a link or its row, and not scrolled away from since.
                    const led = scroller.follows(findingDetail) || scroller.stayed
                    root.selectedFinding = ""
                    findingsList.gone = true
                    if (led)
                        scroller.follow(findingsList)
                }
            }

            HealthCard {
                id: healthCard
                width: parent.width
                health: root.health
            }
        }

        Grid {
            id: content
            y: sections.height + 2 * Theme.spacing
            width: scroller.width
            columns: scroller.wide ? 2 : 1
            spacing: 2 * Theme.spacing

            readonly property real columnWidth: scroller.wide ? Math.floor((width - spacing) / 2) : width

            Column {
                width: content.columnWidth
                spacing: Theme.spacing

                VersionsCard {
                    id: versionsCard
                    width: parent.width
                    core: root.core
                    shim: root.shim
                    engines: enginesCard.engines
                    gpu: telemetryCard.gpu
                }

                EnginesCard {
                    id: enginesCard
                    width: parent.width
                    core: root.core
                    active: root.shown
                    gpu: telemetryCard.gpu
                    gpuRead: telemetryCard.read
                }

                ProvidersCard {
                    id: providersCard
                    width: parent.width
                }

                QueueSummary {
                    id: queueCard
                    width: parent.width
                    core: root.core
                    active: root.shown
                }

                TelemetrySummary {
                    id: telemetryCard
                    width: parent.width
                    core: root.core
                    active: root.shown
                }

                StatusLines {
                    id: statusLines
                    width: parent.width
                    core: root.core
                    active: root.shown
                    settings: root.desktopRead.result
                    canOpenBackups: !!root.shell
                    onOpenBackups: {
                        if (root.shell)
                            root.shell.openPanelOn("backups", "", "", true)
                    }
                    onOpenRestore: what => {
                        if (root.shell)
                            root.shell.openPanelOn("backups", "showRestore", what, true)
                    }
                }

                NotificationPathCard {
                    id: notificationCard
                    width: parent.width
                    core: root.core
                    path: root.desktopRead.result ? root.desktopRead.result.notification_path : null
                    appMissing: !!root.setup && root.setup.appMissing === true
                    error: root.desktopRead.error
                }
            }

            Column {
                width: content.columnWidth
                spacing: Theme.spacing

                RecentErrors {
                    id: recentErrors
                    width: parent.width
                    core: root.core
                    active: root.shown
                    onShowJob: jobId => root.showJob(jobId)
                }

                EventLog {
                    id: eventLogCard
                    width: parent.width
                    core: root.core
                    model: root.eventLog ? root.eventLog : ownEventLog
                }

                ModelsReport {
                    id: modelsCard
                    width: parent.width
                    core: root.core
                    active: root.shown
                    enginesKnown: enginesCard.known
                    noModelsFolder: enginesCard.noModelsFolder
                }

                ThumbCacheCard {
                    id: thumbCacheCard
                    width: parent.width
                    core: root.core
                    active: root.shown
                }
            }
        }
    }

    // Where the figures are scrolled to, and that there is more.
    Rectangle {
        visible: scroller.visibleArea.heightRatio < 1
        x: scroller.x + scroller.width - width
        y: scroller.y + scroller.visibleArea.yPosition * scroller.height
        width: 3
        height: Math.max(16, scroller.visibleArea.heightRatio * scroller.height)
        radius: 1
        color: Theme.textMuted
    }

    // The keyboard focus on the figures.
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

    // The bundle's preview, over the panel while it is open.
    BundlePreview {
        id: bundlePreview
        slowWaitMs: root.slowWaitMs
        anchors.fill: parent
        z: 10
        core: root.core
        onSaved: (result, synced, form) => root.bundleSaved(result, synced, form)
        onClosed: root.bundleClosed()
    }
}
