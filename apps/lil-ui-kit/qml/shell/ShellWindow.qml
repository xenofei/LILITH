// The app's main window: a KDDockWidgets main window (DockingArea) holding one dock per panel of
// Panels.js (APP-001, ARCH-010). It starts hidden; main.cpp shows it through lilshim::activate,
// with or without the focus.
//
// Top (APP-006, APP-016, APP-034): the top bar (TopBar) and the connection and no-workspace banners
// stack above the shell's own banners and the docks. `eventLog` runs from the shell's start: it
// follows every topic (`*`) whatever is shown and reads the core's history from the diagnostics
// store, so Diagnostics shows the events from before it was opened, and from before the app
// started, a job's own (`job:<id>`) among them. The log leaves out what repeats state at a high
// rate, such as the telemetry samples the top bar follows (EventLogModel, APP-134).
//
// Layout (APP-002 to APP-004, P4a-R16, P4a-R33): when it is made it restores the last layout from
// `stateDir` in APP-003's order (DockLayout: the windows exist, the dock factory is registered,
// KDDockWidgets restores, every window is clamped to a screen), or opens the Default layout when
// there is none, or when the file doesn't parse or KDDockWidgets refuses it: then the file is set
// aside and a banner says so. The layout is saved on close and every 60 s while it changes. With
// no `stateDir` (the QML tests that don't give one) nothing is read or written. The file is version
// 2 (P4c-R17): it records the panel ids it knew (`known`), and after a restore each panel the file
// didn't know is docked at its default area (Panels.js) as the Default layout places it. A version 1
// file knew plan 4a's eight.
//
// Keys (APP-011, APP-143): the shortcut map (ShellState.shortcuts). Its global keys are the
// window's shortcuts: one per panel, F6 and Shift+F6 to the next and previous panel, and
// Ctrl+Shift+P, which emits gpuPauseToggleRequested() for the top bar's pause control, and
// Ctrl+Shift+N, which starts Point and note's pointing as the top bar's button does (QA-091), also
// while a confirmation is open, since pointing works in any of the app's windows. A scope's
// keys aren't: the panel with the focus dispatches them (ScopeKeys, P4c-R16). Closing a panel
// announces the key that opens it again (Accessible.announce, a UI Automation notification).
//
// Selection (APP-145): one Selection the shell owns, handed to every panel that declares
// `selection` (createDock), as `shell` is.
//
// Point and note (QA-093; plan 4e, Task 8): `notes`, the shell's NotesBridge, turns a finished pick
// into a saved draft with its pictures, context and recent events, and lists the notes; its
// `noteContext()` is what the app shows now, for a note's context. (Task 9, QA-092) A finished
// pick opens the note box (`noteBox`) beside its first pointed part; note markers (`noteMarkers`)
// show the notes made in the current panel layout; the bridge polls the notes' states while the
// Point and note panel or a marker is on the screen (P4e-R8). With the tests' FakeCore
// (`needsNotesDir`) the shell reads and writes notes only once a test has given the bridge a
// folder of its own (`notes.dir`), so no test reads or writes this PC's notes; a real app does on
// every channel.
//
// Open requests (APP-014, APP-019, APP-020, APP-065, P4a-R21; the block marked "Open requests"
// below): a launch (handleLaunchJson, from main.cpp: this start's own, then each one a second
// launch forwards) and each `open_requests:image` event. A target, raw ref or `.lilref`, and an
// agent's request, go through openTarget (Task 20): the core resolves it (`ref.resolve`), the Asset
// browser selects the asset (`showAsset`) and the Inspector shows it with a note on how it was
// opened (`showOpened`, OpenNote). A refused link's message shows in Home's Opened card, with Home
// opened and brought to the front, or with no `focus` only where that covers no panel holding the
// keyboard (showWithoutFocus); `task` opens Jobs on that job (`shownJob`, and
// the panel's showJob(id) when it has one); `diagnostics` opens Diagnostics on a finding, or on its
// list (showFinding(id), "" for the list); `confirm` opens Confirmations on that confirmation
// (`shownConfirmation`, and the panel's showConfirmation(id)). The window comes forward through
// `shim.activate(window, focus)` (LilShim; the tests pass a fake): an agent's request, or a launch
// with --no-activate, only flashes the taskbar button.
//
// openTarget({target, title?, intent, focus, agent?}): a target starting `lil://` (or the legacy
// `ww://`) is resolved as `{ref}`; one starting `@` or `doc:` isn't something `ref.resolve` takes,
// and the note says "LILITH can't show this target yet."; anything else is resolved as `{path}`.
// One request at a time: a request made while the core isn't ready (or the layout hasn't settled)
// waits ("Waiting for the core…") and is sent once when it is. A person's request (a link, the
// dialog, another app's `open_requests` event, which asks for the focus) replaces whatever waits
// or is out, and an older answer is dropped; an agent's event (`agent`: one without the focus)
// never does: it waits behind the request out or a person's waiting one, only the newest such
// event kept, and goes when that ends. One out or waiting when the workspace changes is
// dropped ("The workspace changed before this could be opened."), one out when the connection is
// lost too ("The connection was lost before this could be opened."), and none is ever sent twice.
// A sealed, candidate or asset answer goes to the browser's showAsset and then to the Inspector's
// note. `ref.hash_mismatch` resolves its `data.ref` once more without the hash (the name it gives
// is the one asked, before any redirect): the asset of that answer is shown with the note "This
// file changed since the link was made."; a refusal of it leaves the note without an asset. The
// note keeps the workspace it was made in and is cleared when another one comes. With `focus`
// both are visible afterwards and the keyboard is in the browser's grid; without it nothing takes
// the keyboard and no panel is put over the one in use; nor while a confirmation is open (P4a-R10),
// whatever the request asked. A person's request takes the keyboard only if the focus stayed: the
// app's focus item when its answer comes is the one it was when the request was accepted (or there
// was none and there is none); the user may have gone on while it was out (as task links do,
// P4a-R21). The app's focus item is that of whichever of its windows is active (the main window
// or a panel floated in its own), else the last one it knew (_focusItem). Nor is the keyboard ever
// taken from a text entry or a combo box. An agent's asset never moves the selection while the
// app's focus item is in the Asset browser, the Inspector or Review (their keys and fields act on
// the selection): the note alone shows it, with "Your selection was kept." and "Show in browser"
// (showKeptInBrowser). Every other outcome is the note alone. Each request that ends writes one log
// line with its outcome's kind or code only ("open request: sealed"), never a target, ref, path or
// name.
import QtQuick
import QtQuick.Templates as T
import com.kdab.dockwidgets 2.0 as KDDW
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "Panels.js" as Panels
import "../notes/NoteStates.js" as NoteStates

Window {
    id: root

    // The core (Core, or the tests' FakeCore).
    required property var core
    // The app's state folder (ShellState's `dir`); empty: no layout is read or saved.
    property string stateDir
    // The shared panels' state folder (`<local dir>\shell`, Appendix J "Shared panels keep one
    // state"), handed to the panels Panels.js marks `sharedState`; a test that gives none has them
    // keep their state in `stateDir`.
    property string sharedStateDir: stateDir

    property alias dockingArea: dockingArea
    property alias layoutBanner: layoutBanner
    property alias noPanelsHint: noPanelsHint
    // How many of the panels are open (the hint shows at none).
    property int openCount: 0
    // Panel id -> its DockedPanel.
    readonly property var docks: ({})
    // How the layout opened: "restored", "default", "default_after_bad" (a file was set aside) or
    // "default_unreadable" (the file couldn't be read: it is left alone and not saved over).
    property string layoutOpened
    // The Default layout's proportions (the owner's choice): the right column's share of the
    // width, at the full height, and the bottom row's share of the height, under Home only.
    readonly property real defaultRightShare: 0.28
    readonly property real defaultBottomShare: 0.28
    // The shortcut map, every scope's: [{keys, action, scope}].
    readonly property var bindings: JSON.parse(ShellState.shortcuts())
    // What is selected in the browse-and-review panels.
    readonly property Selection selection: Selection {}
    property string _lastSaved
    // The layout as built and laid out: set once every shown dock has its size and the layout's
    // text has stopped changing, which is when `_lastSaved` is taken. No save before then. If
    // that hasn't happened `settleTimeoutMs` after the window showed (or the layout was
    // restored), it is set anyway, with a warning in the log naming the check that never passed.
    property bool layoutSettled: false
    readonly property int settleTimeoutMs: 3000
    property string _settleCandidate
    property real _settleStartMs: 0
    // True while the shell itself opens or closes docks (the restore, the Default layout, the
    // window's close), which aren't announced.
    property bool _settling: true
    // The Default layout waits for the docking area's real size (it is 0 x 0 until the window
    // shows), or KDDockWidgets ignores the sizes asked for; so do the panels a restored layout
    // didn't know (their ids).
    property bool _defaultPending: false
    property var _unknownPending: []
    property bool _sized: false
    // No saves: the layout file couldn't be read, or the window is closing.
    property bool _saveBlocked: false
    property bool _closing: false
    // The panels closed in this turn of the event loop, announced together.
    property var _closedBatch: []

    signal gpuPauseToggleRequested()

    property alias topBar: topBar
    property alias shortcuts: shortcuts
    property alias connectionBanner: connectionBanner
    property alias noWorkspaceBanner: noWorkspaceBanner
    property alias firstStartCard: firstStartCard
    // The setup bridge the first-start card and the panels share: SetupBridge, or a test's fake.
    property var setup: SetupBridge
    property EventLogModel eventLog: EventLogModel {
        core: root.core
    }

    onGpuPauseToggleRequested: topBar.togglePause()

    // Home reads the counts of the session's project, which a new connection has only once the switcher
    // has set it again.
    Connections {
        target: topBar.projectSwitcher
        function onContextSet() {
            if (root.docks.home && root.docks.home.content)
                root.docks.home.content.contextSet()
        }
    }

    // Thumbnails (Task 11): the core serves its default workspace, so another one forgets every
    // thumbnail held (P4c-R31): a new session workspace, or the `workspace` topic's
    // `default_changed` (thumbnails are served from the new default before any new hello).
    // Thumbs.core is set at start.
    readonly property string _thumbsWorkspace: core && core.workspace ? String(core.workspace.id) : ""
    on_ThumbsWorkspaceChanged: Thumbs.reset()
    property var _thumbsDefault: null

    // --- Point and note (plan 4e, Task 8) ---
    // The notes (NotesBridge): captures, the owner's moves and the list the Point and note panel
    // shows. Its store is this channel's dev-notes folder; a test sets `dir`.
    property NotesBridge notes: NotesBridge {
        core: root.core
        eventLog: root.eventLog
        shim: LilShim
    }

    // Whether the shell may read and write notes: always in a real app, on any channel; with the
    // tests' FakeCore only once the test has set the bridge's own folder (NoteStates.notesLive).
    readonly property bool _notesLive: NoteStates.notesLive(notes.dir, core)
    // The current panel layout, as a note's context records it (NoteMarkers).
    // (`openCount` and `layoutSettled` are arguments, so the binding depends on them.)
    readonly property var _noteLayout: _noteLayoutNow(openCount, layoutSettled)

    function _noteLayoutNow(_openCount, _settled) {
        const open = id => !!docks[id] && docks[id].isOpen && !!docks[id].content
        return {visiblePanels: Panels.all.filter(p => open(p.id)).map(p => p.id),
                window: {w: root.width, h: root.height, scale: Screen.devicePixelRatio}}
    }
    // (`openCount` first: the docks are made after this binding first runs.)
    readonly property bool _notesPanelOnScreen: openCount >= 0 && !!docks.notes && docks.notes.isOpen
                                                && !!docks.notes.content && docks.notes.content.visible
    Binding {
        target: root.notes
        property: "polling"
        value: root._notesLive && (root._notesPanelOnScreen || noteMarkers.count > 0)
    }

    // A finished pick: its draft, and the note box beside its first pointed part. An M1 limit: for
    // a part in a floating dock window or the confirmation window, the box opens centred in this
    // window, its header naming that window, and the note gets no marker.
    Connections {
        target: topBar.picker
        ignoreUnknownSignals: true
        function onFinished(picks) {
            if (root._notesLive && picks && picks.length > 0)
                root.captureNote(picks)
        }
    }

    // A box holding unsaved text saves it first; when it can't, nothing is captured and the box
    // keeps the text and says why (NoteBox.release).
    function captureNote(picks) {
        if (!noteBox.release())
            return ""
        const id = notes.capture(JSON.stringify(picks), JSON.stringify(noteContext()), "change")
        if (id !== "")
            openNoteBox(id)
        return id
    }

    // Opens the note box on the note `id`, beside its first pointed part when that is in this
    // window, else centred and naming the part's window.
    function openNoteBox(id) {
        if (noteBox.noteId !== id && !noteBox.release())
            return
        const read = notes.noteJson(id)
        const note = read !== "" ? JSON.parse(read).note : null
        const pick = note && note.picks.length > 0 ? note.picks[0] : null
        const here = pick && NoteStates.inWindow(pick, noteWindowFile)
        noteBox.open(id, here ? NoteStates.logicalRect(pick, note.context.window.scale) : null,
                     pick ? NoteStates.windowLabel(pick, noteWindowFile, Panels.all) : "")
    }

    // This window's own QML file, as a pointed part's chain names it.
    readonly property string noteWindowFile: "apps/lil-ui-kit/qml/shell/ShellWindow.qml"
    property alias noteBox: noteBox
    property alias noteMarkers: noteMarkers

    // A note's context (Appendix K's Context, camelCase; NotesBridge.capture converts it): the open
    // panels in Panels.js order, the workspace, the active asset and its approved version, Review's
    // view while Review is open, the Asset browser's filters while it is open, the theme (the app
    // has one, dark) and this window's logical size and scale.
    function noteContext() {
        const active = selection.active
        const row = active !== "" ? selection.rows.find(r => !!r && String(r.ref) === active) : null
        const open = id => !!docks[id] && docks[id].isOpen && !!docks[id].content
        const filters = open("browser") ? docks.browser.content.filters : null
        return {
            visiblePanels: Panels.all.filter(p => open(p.id)).map(p => p.id),
            workspaceId: core && core.workspace ? String(core.workspace.id) : null,
            selection: row && row.asset_id ? {assetId: String(row.asset_id),
                                              version: row.approved_version ? String(row.approved_version) : null}
                                           : null,
            reviewView: open("review") ? String(docks.review.content.view) : null,
            filter: filters && Object.keys(filters).length > 0 ? filters : null,
            theme: "dark",
            window: {w: root.width, h: root.height, scale: Screen.devicePixelRatio}
        }
    }

    // --- Open requests (Task 19) ---
    // The shim the window is activated through: LilShim, or a test's fake.
    property var shim: LilShim
    // Home's Opened card, for a refused link: Home is loaded with the shell, open or not.
    property Item openedCard: null
    property alias instanceBanner: instanceBanner
    // The job a `task` link last opened Jobs on, and the confirmation a `confirm` link last
    // opened Confirmations on.
    property string shownJob
    property string shownConfirmation
    property var _openRequests: null
    // Links that came while a confirmation was open, oldest first.
    property var _heldLaunches: []

    function _runHeldLaunches() {
        if (OpenPrompts.count > 0 || !layoutSettled)
            return
        const held = _heldLaunches
        _heldLaunches = []
        held.forEach(handleLaunch)
    }
    // A launch that asked for the focus came before the Default layout was laid out.
    property bool _focusHomeOnSettle: false
    // The confirmation a no-focus link asked for: its dialog's opening makes a floated panel's window
    // active. The Confirmations panel, once made.
    property string _activateConfirm
    property Item _confirmPanel: null

    Connections {
        target: root._confirmPanel ? root._confirmPanel.dialogPopup : null
        function onOpened() {
            const panel = root._confirmPanel
            if (root._activateConfirm === "" || panel.dialog.confirmationId !== root._activateConfirm)
                return
            root._activateConfirm = ""
            const win = panel.Window.window
            if (win && win !== root)
                win.requestActivate()
        }
    }
    // Once laid out: Home takes the focus such a launch asked for, unless a confirmation is open
    // (P4a-R10), and then the held links run, so a confirmation dialog one opens ends with the focus.
    onLayoutSettledChanged: {
        if (layoutSettled && _focusHomeOnSettle) {
            _focusHomeOnSettle = false
            if (OpenPrompts.count === 0)
                docks.home.focusPanel()
        }
        _runHeldLaunches()
    }

    Connections {
        target: OpenPrompts
        function onCountChanged() {
            root._runHeldLaunches()
        }
    }

    // openTarget's state (Task 20): the request waiting for the core ({target, title, intent,
    // focus, agent, focusFrom}) and the workspace it was made in; the one out ({request, workspace, call}); the
    // workspace of the one the connection lost, with the note that says so, while it is shown.
    property var _openWaiting: null
    property string _openWaitingWorkspace
    property var _openOut: null
    property string _openLostWorkspace
    property var _openLostNote: null
    // An `open_requests` event waiting behind the request out (or a person's waiting one).
    property var _openNext: null
    // The app's focus item as it was last, in the main window or a panel's floating window: Qt says
    // none for a window that isn't active, and gives that item the keyboard back when it is again.
    property Item _lastFocusItem: null
    onActiveFocusItemChanged: _noteFocus(root)
    function _noteFocus(win) {
        if (win && win.activeFocusItem)
            _lastFocusItem = win.activeFocusItem
    }

    // Each dock's window, the main one or a floating one, tells _noteFocus of its focus item.
    Component {
        id: focusWatchComponent
        Connections {
            required property Item dock
            target: dock && dock.content ? dock.content.Window.window : null
            ignoreUnknownSignals: true
            function onActiveFocusItemChanged() {
                root._noteFocus(target)
            }
        }
    }
    readonly property string _openWorkspace: core && core.workspace ? String(core.workspace.id) : ""
    readonly property bool _openConnected: !!core && core.connection === "ready"
    readonly property bool _openReady: _openConnected && layoutSettled
    on_OpenReadyChanged: {
        if (_openReady && _openWaiting) {
            const r = _openWaiting
            _openWaiting = null
            _sendOpen(r)
        }
    }
    on_OpenConnectedChanged: {
        if (_openConnected || !_openOut)
            return
        const out = _openOut
        _openOut = null
        out.call.cancel()
        _openLost(out.request, out.workspace)
        _openKeepNext(out.workspace)
    }
    on_OpenWorkspaceChanged: {
        const ws = _openWorkspace
        if (ws === "")
            return
        _openNext = null
        const changed = r => _openEnded(r, {state: "failed", message: "The workspace changed before this could be opened."},
                                        "workspace_changed")
        if (_openOut && _openOut.workspace !== ws) {
            const out = _openOut
            _openOut = null
            out.call.cancel()
            changed(out.request)
        }
        if (_openWaiting && _openWaitingWorkspace !== "" && _openWaitingWorkspace !== ws) {
            const r = _openWaiting
            _openWaiting = null
            changed(r)
        }
        // The connection was lost on the way to another workspace: the note says so.
        const insp = docks.inspector ? docks.inspector.content : null
        if (_openLostNote && insp && insp.opened === _openLostNote && _openLostWorkspace !== ws) {
            const n = Object.assign({}, _openLostNote, {message: "The workspace changed before this could be opened."})
            _openLostNote = null
            insp.showOpened(Object.assign(n, {workspace: ws}), false)
        }
        // A note of another workspace, or of none, goes (its asset, its trash entry, are that
        // workspace's).
        if (insp && insp.opened && insp.opened.workspace !== ws)
            insp.showOpened(null, false)
    }
    // --- end of open requests ---

    width: 1280
    height: 800
    visible: false
    // The project the bar shows, by the bar's own rule and name (ProjectSwitcher.currentName).
    readonly property string _titleProject: topBar.projectSwitcher.hasWorkspace && topBar.projectSwitcher.current !== ""
                                            ? topBar.projectSwitcher.currentName : ""
    title: _titleProject !== "" ? "LILITH — " + _titleProject : "LILITH"
    color: Theme.bg

    Column {
        id: shellTop
        width: parent.width

        TopBar {
            id: topBar
            width: parent.width
            core: root.core
        }

        ConnectionBanner {
            id: connectionBanner
            width: parent.width
            core: root.core
            movedReason: topBar.movedReason
        }

        NoWorkspaceBanner {
            id: noWorkspaceBanner
            width: parent.width
            core: root.core
            onNoticed: (text, kind) => topBar.showNotice(text, kind)
        }

        // The first start's notification setup (Task 27), under the banners and above the docks.
        FirstStartCard {
            id: firstStartCard
            width: parent.width
            core: root.core
            setup: root.setup
            stateDir: root.stateDir
        }
    }

    LBanner {
        id: layoutBanner
        anchors.top: shellTop.bottom
        width: parent.width
        kind: "warning"
    }

    // --- Open requests (Task 19): while another program holds the launch channel ---
    LBanner {
        id: instanceBanner
        anchors.top: layoutBanner.visible ? layoutBanner.bottom : shellTop.bottom
        width: parent.width
        kind: "warning"
    }
    // --- end of open requests ---

    KDDW.DockingArea {
        id: dockingArea
        anchors.top: instanceBanner.visible ? instanceBanner.bottom
                   : layoutBanner.visible ? layoutBanner.bottom : shellTop.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        uniqueName: "image-main"
        onWidthChanged: root.areaSized()
        onHeightChanged: root.areaSized()
    }

    // A layout saved with every panel closed opens that way (a valid layout): the centre says how
    // to bring one back.
    Text {
        id: noPanelsHint
        anchors.centerIn: dockingArea
        visible: root._sized && root.openCount === 0 && !root._defaultPending
        text: "No panels open. " + root.keysFor("panel.home") + " opens Home."
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize + 1
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // Point and note (Task 9): the note markers over the window, and the note box above them.
    NoteMarkers {
        id: noteMarkers
        anchors.fill: parent
        z: 900
        notes: root._notesLive ? root.notes : null
        layout: root._noteLayout
        windowFile: root.noteWindowFile
    }

    NoteBox {
        id: noteBox
        z: 1000
        notes: root.notes
    }

    // The main window's close, held while the Backups panel's recovery sheet is open and "I have
    // stored this" isn't checked, or while an add that may make one is out (the panel's
    // sheetPending; OPS-050; Appendix L "The recovery sheet"): DockLayout asks
    // holdsClose() before anything closes a dock or saves, and on closeHeld the ask below shows.
    // "Back to the recovery sheet" (and Escape) brings the sheet to the front; "Quit anyway" closes
    // the window for real. A logoff or a shutdown is held the same way when the session manager lets
    // the app ask (DockLayout cancels the end of the session, then closeHeld); a crash, or an end
    // the session manager doesn't let the app answer, isn't held.
    property bool _quitAnyway: false
    readonly property alias quitAsk: quitAsk
    // How the window was last shown when not minimized: a held close restores it so.
    property int _shownVisibility: Window.Windowed
    onVisibilityChanged: {
        if (visibility === Window.Windowed || visibility === Window.Maximized || visibility === Window.FullScreen)
            _shownVisibility = visibility
    }

    function holdsClose() {
        if (_quitAnyway)
            return false
        const dock = docks.backups
        return !!dock && !!dock.content && dock.content.sheetPending === true
    }

    QuitAsk {
        id: quitAsk
        // Back to what holds the quit: the add's confirmation while it waits, else the panel.
        onBack: {
            if (quitAsk.form === "confirmation")
                root.openPanelOn("confirmations", "showConfirmation", quitAsk.panel.awaitedConfirmation, true)
            else
                root.openPanelOn("backups", "showSheet", "", true)
        }
        onQuit: {
            root._quitAnyway = true
            root.close()
            // Closed for real, or kept by something else: either way the next close asks again.
            Qt.callLater(() => root._quitAnyway = false)
        }
    }

    Component {
        id: dockComponent
        DockedPanel {}
    }

    Instantiator {
        id: shortcuts
        model: root.bindings.filter(b => b.scope === "global")
        delegate: Shortcut {
            required property var modelData
            sequence: modelData.keys
            context: Qt.ApplicationShortcut
            // App-wide shortcuts fire under a modal popup: they wait while a confirmation is open,
            // but for pointing, which changes nothing.
            enabled: OpenPrompts.count === 0 || modelData.action === "notes.pick"
            // A held Ctrl+Shift+P would pause GPU work and then resume it.
            autoRepeat: modelData.action !== "gpu.toggle_pause"
            onActivated: root.runAction(modelData.action)
        }
    }

    Timer {
        // P4a-R33: saved every 60 s while it changes.
        interval: 60000
        repeat: true
        running: root.stateDir !== ""
        onTriggered: root.saveLayout()
    }

    // Saved on close before KDDockWidgets closes the docks (DockLayout's application filter),
    // then no more: the docks KDDockWidgets closes next aren't the layout. A close that is
    // vetoed leaves the window visible, and the shell goes on as before. Saved too when the
    // session ends or the application quits.
    Connections {
        target: DockLayout
        function onMainWindowClosing(name) {
            if (name !== dockingArea.uniqueName)
                return
            root._settling = true
            root.saveLayout()
            root._closing = true
            Qt.callLater(() => {
                if (root.visible) {
                    root._closing = false
                    root._settling = false
                }
            })
        }
        function onSaveRequested() {
            root.saveLayout()
        }
        function onCloseHeld(name, sessionEnd) {
            // After the close event's delivery. The main window takes the keys for the ask (the
            // sheet may be in a floating window, which had them).
            // A minimized window is shown again first, as it was, or the ask would open unseen.
            if (name === dockingArea.uniqueName)
                Qt.callLater(() => {
                    if (root.visibility === Window.Minimized)
                        root.visibility = root._shownVisibility
                    root.requestActivate()
                    quitAsk.panel = root.docks.backups ? root.docks.backups.content : null
                    // A newer hold while the ask is open gives it its words.
                    if (quitAsk.opened)
                        quitAsk.hold(sessionEnd)
                    else
                        quitAsk.ask(sessionEnd)
                })
        }
    }

    // The layout banner shows with the window and is announced a second later: Qt starts its
    // accessibility only when a screen reader first asks the new window for it, so an
    // announcement made as the window first shows can be lost (Step 2b found it was).
    onVisibleChanged: {
        // At once: a window still open would keep the app running without its own.
        if (!visible)
            OpenPicture.close()
        if (visible && layoutBanner.text !== "" && !layoutBanner.visible) {
            layoutBanner.show(undefined, false)
            bannerAnnouncement.start()
        }
    }

    Timer {
        id: bannerAnnouncement
        interval: 1000
        onTriggered: {
            if (layoutBanner.visible)
                layoutBanner.announce()
        }
    }

    Component.onCompleted: {
        LilShim.applyPalette(Theme.palette)
        Thumbs.core = core
        // Copy's exports folder (APP-070), none without a state folder; then, once, the entries
        // older than 7 days go, sparing the files the clipboard names now. The clipboard is read
        // only then, and never on a test channel (the desktop tests, and every QML test's
        // FakeCore, "lil-test-fake"), so no test on a real platform reads it.
        Exports.dir = stateDir !== "" ? stateDir + "/exports" : ""
        const scheme = String(core && core.channelScheme || "")
        if (Exports.dir !== "" && scheme !== "" && scheme.indexOf("lil-test-") !== 0)
            Exports.cleanUp(Clipboard.clipboardBytes("text/uri-list"))
        for (const panel of Panels.all)
            createDock(panel.id)
        openedCard = docks.home.content.openedCard
        _confirmPanel = docks.confirmations ? docks.confirmations.content : null
        OpenPicture.confirmPanel = _confirmPanel
        restoreLayout()
        _settling = false
        if (core)
            _openRequests = CoreCall.subscribe(core, "open_requests:image", root, onOpenRequest)
        if (_notesLive) {
            notes.refresh()
            // A small note left queued or waiting has no runner yet (P4e-R9).
            notes.startWorker()
        }
        if (core)
            _thumbsDefault = CoreCall.subscribe(core, "workspace", root, (kind, seq, data) => {
                if (kind === "event" && data && data.kind === "default_changed")
                    Thumbs.reset()
            })
    }

    // KDDockWidgets keeps a dock (and its unique name) after its QML item goes, so the shell
    // deletes its docks with it: a later shell in the same process (the QML tests) can reuse the
    // names.
    Component.onDestruction: {
        // While the core (a test's own FakeCore child among them) is still there.
        if (_openRequests)
            _openRequests.unsubscribe()
        if (_thumbsDefault)
            _thumbsDefault.unsubscribe()
        if (Thumbs.core === core)
            Thumbs.core = null
        for (const id in docks) {
            if (docks[id])
                docks[id].deleteDockWidgetLater()
        }
    }

    function createDock(id) {
        if (docks[id])
            return docks[id]
        const panel = Panels.byId(id)
        if (!panel)
            return null
        const dock = dockComponent.createObject(root, {panel: panel, core: root.core,
                                                       stateDir: panel.sharedState ? root.sharedStateDir : root.stateDir})
        docks[id] = dock
        // Diagnostics reaches the shell (it opens Backups and Jobs), and takes the shell's event
        // log when it keeps one.
        const content = dock.content
        if (content && content.shell !== undefined)
            content.shell = root
        if (content && content.eventLog !== undefined && root.eventLog)
            content.eventLog = root.eventLog
        if (content && content.setup !== undefined)
            content.setup = root.setup
        // After the panel's Component.onCompleted, unlike `stateDir` and `shown`; always before
        // `shown` can turn true (the window isn't shown yet), so a panel reads it in onShownChanged.
        if (content && "selection" in content)
            content.selection = root.selection
        dock.isOpenChanged.connect(() => root.panelOpenChanged(dock))
        focusWatchComponent.createObject(root, {dock: dock})
        return dock
    }

    function restoreLayout() {
        DockLayout.windowsCreated()
        DockLayout.registerDockFactory(name => root.createDock(name))
        const saved = stateDir !== "" ? JSON.parse(ShellState.loadLayout(stateDir)) : {status: "missing"}
        let restored = false
        let setAside = saved.status === "bad" ? saved.setAside : ""
        _saveBlocked = saved.status === "unreadable"
        if (saved.status === "ok") {
            restored = DockLayout.restore(JSON.stringify(saved.layout.kddw))
            // A blob KDDockWidgets accepts but that has no main window of this shell, or that
            // names only panels this build doesn't know, counts as refused too. One with every
            // panel closed is a layout like any other.
            if (restored) {
                const windows = saved.layout.kddw.mainWindows || []
                const blob = JSON.stringify(saved.layout.kddw)
                restored = windows.some(m => m.uniqueName === dockingArea.uniqueName)
                           && Panels.all.some(p => blob.indexOf('"' + p.id + '"') >= 0)
            }
            if (!restored)
                setAside = ShellState.setLayoutAside(stateDir)
        }
        _defaultPending = !restored
        const known = restored ? saved.layout.known : []
        _unknownPending = restored ? Panels.all.filter(p => p.area !== "" && known.indexOf(p.id) < 0).map(p => p.id) : []
        DockLayout.clamp(restored ? saved.layout.windows : [],
                         (geometry, screen, screens, margins) => JSON.parse(
                             ShellState.clamp(JSON.stringify(geometry), screen, JSON.stringify(screens),
                                              JSON.stringify(margins))))
        layoutOpened = restored ? "restored"
                     : saved.status === "missing" ? "default"
                     : saved.status === "unreadable" ? "default_unreadable" : "default_after_bad"
        if (layoutOpened === "default_after_bad") {
            layoutBanner.text = "The saved layout couldn't be opened, so the Default layout is open."
                + (setAside ? " The old file was kept as " + setAside + "." : "")
            if (visible)
                layoutBanner.show()
        }
        areaSized()
    }

    // Once the docking area has its real size: the Default layout when it is waiting, and the
    // layout as it then stands taken as the one last saved, so an unchanged layout isn't written.
    function areaSized() {
        if (_sized || dockingArea.width <= 0 || dockingArea.height <= 0)
            return
        _sized = true
        if (_defaultPending) {
            const settling = _settling
            _settling = true
            applyDefaultLayout()
            _settling = settling
            _defaultPending = false
        }
        if (_unknownPending.length > 0) {
            const settling = _settling
            _settling = true
            dockAtDefaults(_unknownPending)
            _settling = settling
            _unknownPending = []
        }
        _settleStartMs = Date.now()
        settleCheck.start()
    }

    // The Default layout (APP-004, P4c-R30): Home, the Asset browser and Review tabbed in the
    // centre, Home in front; Jobs, Confirmations and the Inspector tabbed on the right, at the full
    // height, the Inspector in front; Hardware, Usage & spend, Diagnostics and Settings tabbed at the
    // bottom, under Home. Panels with no area stay closed.
    function applyDefaultLayout() {
        for (const id in docks) {
            if (docks[id].isOpen)
                docks[id].forceClose()
        }
        const first = {}
        const front = {}
        for (const panel of Panels.all) {
            const dock = docks[panel.id]
            if (panel.area === "")
                continue
            if (panel.front)
                front[panel.area] = dock
            if (first[panel.area]) {
                first[panel.area].addDockWidgetAsTab(dock)
                continue
            }
            first[panel.area] = dock
            dockAtArea(dock, panel.area, first.centre || null)
        }
        for (const area in first)
            (front[area] || first[area]).setAsCurrentTab()
    }

    // Docks `dock` as the first of `area` in the Default layout's place for it: the centre; the
    // right, at the full height; or the bottom, under `centre` (a dock, or null for the whole width).
    function dockAtArea(dock, area, centre) {
        const right = Math.round(dockingArea.width * defaultRightShare)
        const bottom = Math.round(dockingArea.height * defaultBottomShare)
        if (area === "centre")
            dockingArea.addDockWidget(dock, KDDW.KDDockWidgets.Location_OnLeft)
        else if (area === "right")
            dockingArea.addDockWidget(dock, KDDW.KDDockWidgets.Location_OnRight, null, Qt.size(right, 0))
        else
            dockingArea.addDockWidget(dock, KDDW.KDDockWidgets.Location_OnBottom, centre, Qt.size(0, bottom))
    }

    // The panels (ids) a restored layout didn't know, each docked at its default area (P4c-R17): a
    // tab of an open panel of that area docked in the main window, behind the tab in front unless the
    // panel is its area's `front`; or, when the area has none, that area's first dock. A peer is
    // judged by its content's window, not `isFloating`, which is false for docks that share a
    // floating window as tabs. The area is the peer's default one, not where it is now. One the
    // restore opened stays where it is.
    function dockAtDefaults(ids) {
        const docked = area => Panels.all.map(p => docks[p.id])
            .find(d => d && d.isOpen && d.content && d.content.Window.window === root
                       && Panels.byId(d.uniqueName).area === area)
        for (const id of ids) {
            const panel = Panels.byId(id)
            const dock = docks[id]
            if (!panel || !dock || dock.isOpen)
                continue
            const peer = docked(panel.area)
            if (peer)
                peer.addDockWidgetAsTab(dock, KDDW.KDDockWidgets.PreserveCurrentTab)
            else
                dockAtArea(dock, panel.area, docked("centre") || null)
            if (panel.front)
                dock.setAsCurrentTab()
        }
    }

    // The layout file's text now: {layout: 2, known, windows, kddw}, `known` being every panel id.
    function layoutText() {
        return JSON.stringify({layout: 2, known: Panels.all.map(p => p.id), windows: DockLayout.mainWindows(),
                               kddw: JSON.parse(DockLayout.serialize())})
    }

    // The open docks that show but have no size yet.
    function unsizedDocks() {
        const out = []
        for (const id in docks) {
            const content = docks[id] ? docks[id].content : null
            if (docks[id] && docks[id].isOpen && content && content.visible
                    && (content.width <= 0 || content.height <= 0))
                out.push(id)
        }
        return out
    }

    // Every open dock that shows has its size.
    function docksSized() {
        return unsizedDocks().length === 0
    }

    // Takes the layout last saved once it has settled: two checks in a row that find the docks
    // sized and the same layout text; or, past `settleTimeoutMs`, as it then stands, with a
    // warning naming what never passed.
    Timer {
        id: settleCheck
        interval: 50
        repeat: true
        onTriggered: {
            const unsized = root.unsizedDocks()
            const text = unsized.length === 0 ? root.layoutText() : ""
            if (unsized.length === 0 && text === root._settleCandidate) {
                root._lastSaved = text
                root.layoutSettled = true
                stop()
                return
            }
            root._settleCandidate = text
            if (Date.now() - root._settleStartMs < root.settleTimeoutMs)
                return
            console.warn("layout_settle_timeout: the layout didn't settle in " + root.settleTimeoutMs
                         + " ms (" + (unsized.length > 0 ? "these docks have no size: " + unsized.join(", ")
                                                         : "its text kept changing")
                         + "); it is taken as it stands, and saving resumes")
            root._lastSaved = root.layoutText()
            root.layoutSettled = true
            stop()
        }
    }

    // Writes the layout when it changed since it was read or last written. Empty, or why not.
    // A layout that was never shown and laid out isn't saved, and the log says so.
    function saveLayout() {
        if (stateDir === "" || _saveBlocked || _closing)
            return ""
        if (_defaultPending || !layoutSettled) {
            console.warn("layout_save_skipped: the layout hasn't been shown and laid out yet, so it isn't saved")
            return ""
        }
        const text = layoutText()
        if (text === _lastSaved)
            return ""
        const why = ShellState.saveLayout(stateDir, text)
        if (why === "")
            _lastSaved = text
        return why
    }

    // A panel you close says how to bring it back (APP-156): "Home closed. Ctrl+1 opens it
    // again." Panels closed together (a floating window with several tabs) are one message:
    // "Jobs and Confirmations closed. Ctrl+2 and Ctrl+3 open them again."
    function panelOpenChanged(dock) {
        openCount = openPanels().length
        if (_settling || dock.isOpen)
            return
        if (_closedBatch.length === 0)
            Qt.callLater(announceClosed)
        _closedBatch = _closedBatch.concat([dock])
    }

    function announceClosed() {
        const closed = _closedBatch
        _closedBatch = []
        if (closed.length === 0)
            return
        const list = a => a.length < 2 ? a.join("") : a.slice(0, -1).join(", ") + " and " + a[a.length - 1]
        const keyOf = d => {
            const b = bindings.find(b => b.action === d.panel.action)
            return b ? b.keys : ""
        }
        let text = list(closed.map(d => d.panel.title)) + " closed."
        if (closed.every(d => keyOf(d) !== ""))
            text += " " + list(closed.map(keyOf)) + (closed.length === 1 ? " opens it again." : " open them again.")
        else
            for (const d of closed.filter(d => keyOf(d) !== ""))
                text += " " + keyOf(d) + " opens " + d.panel.title + " again."
        dockingArea.Accessible.announce(text)
    }

    // The keys of `action` in the shortcut map, or "" when it has none.
    function keysFor(action) {
        const b = bindings.find(b => b.action === action)
        return b ? b.keys : ""
    }

    // Task 38, part 5 (log-only): a 1 s QML Timer beat; the app's 1 s C++ heartbeat logs
    // qml_timer_stall when it falls more than 3 s behind, and qml_timer_resumed when it beats again.
    Timer {
        interval: 1000
        repeat: true
        running: true
        triggeredOnStart: true
        onTriggered: LilShim.qmlTimerBeat(root)
    }

    // One check, 1 s after showPanel brought a panel to the front: a warning when it still isn't shown.
    Component {
        id: shownCheck
        Timer {
            property var dock
            interval: 1000
            running: true
            onTriggered: {
                if (dock && !dock.shown)
                    console.warn("panel_not_shown: " + dock.uniqueName + " isn't shown 1 s after it was brought to the front: "
                                 + dock.onScreenTerms())
                destroy()
            }
        }
    }

    function showPanel(id) {
        const dock = docks[id]
        if (!dock)
            return
        if (!dock.isOpen)
            dock.open()
        dock.raise()
        // Still not shown a second later: the log says which term of the dock's on-screen test held it.
        if (!dock.shown)
            shownCheck.createObject(root, {dock: dock})
        // A dialog the panel holds keeps the keyboard (P4a-R10).
        const content = dock.content
        if (!(content && content.dialogPopup && content.dialogPopup.visible))
            dock.focusPanel()
        // A panel in a floating window, or the user in the picture window: the panel's window takes the
        // keys.
        const win = dock.content ? dock.content.Window.window : null
        if (win && _inPictureWindow())
            OpenPicture.bringForward(win)
        else if (win && win !== root)
            win.requestActivate()
    }

    function _inPictureWindow() {
        return !!OpenPicture.window && OpenPicture.window.active
    }

    // The open panels in Panels.js order.
    function openPanels() {
        return Panels.all.map(p => docks[p.id]).filter(d => d && d.isOpen)
    }

    // The index in `open` of the panel with the keyboard focus, or -1.
    function focusedPanelIndex(open) {
        for (let i = 0; i < open.length; ++i) {
            if (open[i].panelHasFocus)
                return i
        }
        return -1
    }

    function cyclePanel(step) {
        const open = openPanels()
        if (open.length === 0)
            return
        const at = focusedPanelIndex(open)
        const next = at < 0 ? (step > 0 ? 0 : open.length - 1) : (at + step + open.length) % open.length
        showPanel(open[next].uniqueName)
    }

    function runAction(action) {
        // A switcher's list stays where it is when a panel takes the focus, and Escape no longer
        // reaches it: close both (SwitcherPopup closes for presses, not for keys). Pointing leaves
        // them, so an open list can be pointed at.
        if (action !== "gpu.toggle_pause" && action !== "notes.pick") {
            topBar.workspaceSwitcher.popup.close()
            topBar.projectSwitcher.popup.close()
        }
        if (action === "panel.next")
            cyclePanel(1)
        else if (action === "panel.previous")
            cyclePanel(-1)
        else if (action === "gpu.toggle_pause")
            gpuPauseToggleRequested()
        else if (action === "notes.pick") {
            if (_inPictureWindow())
                OpenPicture.bringForward(root)
            topBar.startPointing()
        }
        else {
            const panel = Panels.byAction(action)
            if (panel)
                showPanel(panel.id)
        }
    }

    // --- Open requests (Task 19) ---
    function handleLaunchJson(json) {
        handleLaunch(JSON.parse(json))
    }

    // A launch: {kind, intent, focus, activate, ...} (lil_qt::args::launch_json).
    function handleLaunch(launch) {
        const focus = launch.focus !== false
        // This start runs without the app's pipe: the bridge's words for why.
        if (typeof launch.pipe_notice === "string" && launch.pipe_notice !== "")
            instanceBanner.show(launch.pipe_notice)
        // A dialog opened before the layout has settled would close as the panel moves into its
        // place, with nothing said: the link waits. One to a finding waits too, for its panel to be
        // in its place.
        if ((launch.kind === "confirm" || launch.kind === "diagnostics") && !layoutSettled) {
            if (launch.kind === "confirm")
                shownConfirmation = launch.id
            _heldLaunches = _heldLaunches.concat([launch])
            return
        }
        // While a confirmation is open, no link moves the focus or changes what is around it
        // (P4a-R10): a link to another confirmation waits in the panel, and the window only flashes;
        // any other link waits until none is open.
        if (OpenPrompts.count > 0) {
            if (launch.kind !== "confirm") {
                _heldLaunches = _heldLaunches.concat([launch])
                return
            }
            if (launch.activate !== false)
                shim.activate(root, false)
            shownConfirmation = launch.id
            const panel = docks.confirmations ? docks.confirmations.content : null
            if (panel)
                panel.showConfirmation(launch.id)
            return
        }
        if (launch.activate !== false)
            shim.activate(root, focus)
        if (launch.kind === "target" || launch.kind === "ref" || launch.kind === "lilref") {
            openTarget({target: launch.target, title: launch.title, intent: launch.intent, focus: focus,
                        agent: launch.agent === true})
        } else if (launch.kind === "refused") {
            openedCard.showRefused(launch.message || "")
            showOpenedCard(focus)
        } else if (launch.kind === "task") {
            shownJob = launch.job
            openPanelOn("jobs", "showJob", launch.job, focus)
        } else if (launch.kind === "diagnostics") {
            openPanelOn("diagnostics", "showFinding", launch.finding || "", focus)
        } else if (launch.kind === "confirm") {
            shownConfirmation = launch.id
            // Its dialog takes the keyboard whatever the link asked (P4a-R10), and opens only in an open
            // panel: so with no focus a closed panel opens when a dialog may follow, and a floated
            // panel's window is made active when this link's dialog opens, now or once the panel has
            // what it waits for (`_activateConfirm`); no other dialog activates it. A link no dialog
            // follows (an id the core doesn't know, or one already answered) leaves a closed panel
            // closed (APP-065).
            const dock = docks.confirmations
            if (!focus && dock && !dock.isOpen && confirmDialogMayOpen(launch.id))
                dock.open()
            _activateConfirm = focus ? "" : launch.id
            openPanelOn("confirmations", "showConfirmation", launch.id, focus)
        } else if (launch.kind === "confirm_list") {
            openPanelOn("confirmations", "", "", focus)
        }
    }

    // Whether the Confirmations panel would open its dialog on `id`: yes while its list isn't in or
    // the core is away (it waits, and the dialog may follow), else only for a pending confirmation it
    // lists.
    function confirmDialogMayOpen(id) {
        const panel = docks.confirmations ? docks.confirmations.content : null
        if (!panel || !panel.list || !panel.list.loaded || !panel.coreReady)
            return true
        const view = panel.list.view(id)
        return !!view && view.state === "pending"
    }

    // An `open_requests:image` event: {target, intent, focus} (APP-063, APP-065). The core asks
    // for the focus only for another app's request, a person's: that one is a person's here too.
    function onOpenRequest(kind, seq, data) {
        if (kind !== "event" || !data || typeof data.target !== "string")
            return
        handleLaunch({kind: "target", target: data.target, intent: data.intent,
                      focus: data.focus === true, activate: true, agent: data.focus !== true})
    }

    // An open request (Task 20; the rules are in the header): {target, title?, intent, focus}.
    function openTarget(request) {
        const q = request && typeof request === "object" ? request : {}
        const r = {target: q.target === undefined || q.target === null ? "" : String(q.target),
                   title: typeof q.title === "string" ? q.title : "",
                   intent: typeof q.intent === "string" && q.intent !== "" ? q.intent : "open",
                   focus: q.focus === true,
                   agent: q.agent === true}
        // An event never replaces the request out or a person's waiting one: it waits behind it,
        // the newest only.
        if (r.agent && (_openOut || (_openWaiting && !_openWaiting.agent))) {
            _openNext = r
            return
        }
        // Anything else wins: what waits or is out is dropped, and its answer with it.
        _openDropPending()
        // Where the keyboard is as it is accepted (also as a held request is replayed).
        r.focusFrom = _focusItem()
        // What is a ref and what a path: the same rule as lil_qt::args::on_this_pc (`@` and
        // `doc:` as written, `lil://` and `ww://` in any case in _sendOpen, anything else a path);
        // change both together.
        if (r.target.startsWith("@") || r.target.startsWith("doc:")) {
            _openEnded(r, {state: "failed", message: "LILITH can't show this target yet."}, "not_resolvable")
            return
        }
        if (!_openReady) {
            _openWaiting = r
            _openWaitingWorkspace = _openWorkspace
            _openNoteOnly(_openNote(r, {state: "resolving", message: "Waiting for the core…"}))
            return
        }
        _sendOpen(r)
    }

    // What waits or is out is dropped, and its answer with it.
    function _openDropPending() {
        _openNext = null
        _openWaiting = null
        if (_openOut) {
            const out = _openOut
            _openOut = null
            out.call.cancel()
        }
        _openLostNote = null
    }

    // The event behind a request the connection lost was never sent: it waits for the core, stamped
    // with that request's workspace.
    function _openKeepNext(workspace) {
        if (!_openNext)
            return
        _openWaiting = _openNext
        _openWaitingWorkspace = workspace
        _openNext = null
    }

    function _sendOpen(r) {
        _openNoteOnly(_openNote(r, {state: "resolving", message: "Opening…"}))
        const asRef = /^(lil|ww):\/\//i.test(r.target)
        _openCall(r, asRef ? {ref: r.target} : {path: r.target}, s => _openResolved(r, s), e => _openRefused(r, e))
    }

    // One `ref.resolve` for request `r` (the one out): `ok` with its result, `refused` with a refusal;
    // then the event waiting behind it, if any, goes. A lost core reads as a lost connection, and the
    // event behind waits for the core (the session is gone whatever the connection says yet).
    function _openCall(r, args, ok, refused) {
        const out = {request: r, workspace: _openWorkspace, call: null}
        _openOut = out
        out.call = CoreCall.call(core, "ref.resolve", args, {
            owner: root,
            ok: result => {
                if (root._openOut !== out)
                    return
                root._openOut = null
                ok(result && result.structured ? result.structured : {})
                root._openNextGo()
            },
            error: e => {
                if (root._openOut !== out)
                    return
                root._openOut = null
                if (e && e.code === "core.unreachable") {
                    root._openLost(r, out.workspace)
                    root._openKeepNext(out.workspace)
                    return
                }
                refused(e || {})
                root._openNextGo()
            }
        })
    }

    // The event that waited behind the request that just ended.
    function _openNextGo() {
        if (_openOut || !_openNext)
            return
        const r = _openNext
        _openNext = null
        openTarget(r)
    }

    // The note for request `r`, with `fields`.
    function _openNote(r, fields) {
        return Object.assign({target: r.target, title: r.title, intent: r.intent, workspace: _openWorkspace}, fields)
    }

    // `lil://<ws>/<project>/<asset_id>` of a ref, or "".
    function _openKeyOf(ref) {
        const m = /^(?:lil|ww):\/\/([^\/]+)\/([^\/@#]+)\/([^\/@#]+)/.exec(String(ref || ""))
        return m ? "lil://" + m[1] + "/" + m[2] + "/" + m[3] : ""
    }

    // The request's `focus`, unless a confirmation is open now (then nothing moves the keyboard,
    // P4a-R10), unless the focus didn't stay: the user has moved it since the request was
    // accepted, and never from a text entry, whoever asked.
    function _openFocus(r) {
        const item = _focusItem()
        return r.focus && OpenPrompts.count === 0 && item === (r.focusFrom || null) && !_isTextEntry(item)
    }

    // A text input that isn't read-only, or a combo box (it chooses by the letter typed): the items
    // ScopeKeys leaves their keys to.
    function _isTextEntry(item) {
        return !!item && ((item instanceof TextInput || item instanceof TextEdit) && !item.readOnly
                          || item instanceof T.ComboBox)
    }

    // The app's focus item: that of whichever of its windows is active (the main window or a panel's
    // floating one), else, while none is active, the one it had last, which gets the keyboard back.
    // Both are _lastFocusItem: a window that isn't active has no focus item (Qt says none, offscreen
    // too, even for the main window while a floating window it owns is active and so reads as
    // active itself), so the last one any window gave is the active window's. A window's content
    // item, and a floating window's own root item, count as none.
    function _focusItem() {
        const item = _lastFocusItem
        if (!item)
            return null
        const own = item.Window.window
        if (own && (item === own.contentItem || (own !== root && item.parent === own.contentItem)))
            return null
        return item
    }

    // Whether the user works where the selection acts: the app's focus item in the Asset browser,
    // the Inspector or Review (their keys and fields act on the selection), docked or floating.
    function _selectionInUse() {
        const item = _focusItem()
        return ["browser", "inspector", "review"].some(id => {
            const dock = docks[id]
            const holder = dock && dock.content ? dock.content.parent : null
            if (!holder)
                return false
            for (let p = item; p; p = p.parent) {
                if (p === holder)
                    return true
            }
            return false
        })
    }

    // The asset `ref` of request `r`'s answer: selected and shown with the note `fields`. An agent's
    // never moves the selection under a user who works where it acts: then the note alone, without
    // an asset (it stays until dismissed or replaced), saying the selection was kept.
    function _openAsset(r, ref, fields) {
        if (r.agent && _selectionInUse()) {
            const kept = Object.assign({}, fields, {selectionKept: true, keptRef: ref})
            delete kept.key
            _openNoteOnly(_openNote(r, kept))
            return
        }
        _openShowAsset(ref, _openNote(r, fields), _openFocus(r))
    }

    // "Show in browser" on a note whose selection was kept: what a person's request for its target
    // does now. What waits or is out is dropped, the asset is selected and shown, and the keyboard
    // goes to the grid as a button press may (not while a confirmation is open).
    function showKeptInBrowser(note) {
        if (!note || !note.keptRef || note.workspace !== _openWorkspace)
            return
        _openDropPending()
        const n = Object.assign({}, note, {key: _openKeyOf(note.keptRef)})
        delete n.keptRef
        delete n.selectionKept
        _openShowAsset(note.keptRef, n, OpenPrompts.count === 0)
    }

    function _openResolved(r, s) {
        const kind = String(s.kind || "")
        const fields = {state: "shown", kind: kind}
        if (s.file)
            fields.file = String(s.file)
        if (kind === "sealed" || kind === "candidate" || kind === "asset") {
            const ref = typeof s.ref === "string" && s.ref !== "" ? s.ref
                      : s.project && s.asset_id ? "lil://" + _openWorkspace + "/" + s.project + "/" + s.asset_id : ""
            if (s.version)
                fields.version = String(s.version)
            fields.readOnly = s.read_only === true
            fields.redirectedFrom = Array.isArray(s.redirected_from) ? s.redirected_from.map(String) : []
            fields.key = _openKeyOf(ref)
            _openAsset(r, ref, fields)
        } else {
            _openShowNote(_openNote(r, fields), _openFocus(r))
        }
        _openLog(kind)
    }

    function _openRefused(r, e) {
        const code = String(e.code || "")
        const data = e.data && typeof e.data === "object" ? e.data : {}
        const fields = {state: "failed", code: code, message: String(e.message || code)}
        if (code === "ref.hash_mismatch" && typeof data.ref === "string" && _openKeyOf(data.ref) !== "") {
            // `data.ref` is the name as asked: resolved once more without its hash, its answer is
            // the asset to show (through any redirect), with the note that the file changed.
            const plain = data.ref.replace(/#.*$/, "")
            _openCall(r, {ref: plain}, s => _openMismatchResolved(r, fields, s), () => {
                _openShowNote(_openNote(r, fields), _openFocus(r))
                _openLog(code)
            })
            return
        }
        if (code === "asset.trashed" && typeof data.entry_id === "string")
            fields.entryId = data.entry_id
        _openShowNote(_openNote(r, fields), _openFocus(r))
        _openLog(code)
    }

    // A hash mismatch's second answer: its asset with the note, or the note alone.
    function _openMismatchResolved(r, fields, s) {
        const kind = String(s.kind || "")
        const ref = typeof s.ref === "string" ? s.ref : ""
        if ((kind === "sealed" || kind === "candidate" || kind === "asset") && _openKeyOf(ref) !== "") {
            fields.state = "shown"
            fields.key = _openKeyOf(ref)
            fields.redirectedFrom = Array.isArray(s.redirected_from) ? s.redirected_from.map(String) : []
            _openAsset(r, ref, fields)
        } else {
            _openShowNote(_openNote(r, fields), _openFocus(r))
        }
        _openLog(fields.code)
    }

    function _openLost(r, workspace) {
        const note = _openNote(r, {state: "failed", message: "The connection was lost before this could be opened."})
        _openShowNote(note, false)
        _openLostWorkspace = workspace
        _openLostNote = note
        _openLog("connection_lost")
    }

    // A request that ended without being resolved: its note, and the log line.
    function _openEnded(r, fields, what) {
        _openShowNote(_openNote(r, fields), _openFocus(r))
        _openLog(what)
    }

    // The note in the Inspector, nothing moved.
    function _openNoteOnly(note) {
        const insp = docks.inspector ? docks.inspector.content : null
        if (insp && typeof insp.showOpened === "function")
            insp.showOpened(note, false)
    }

    // The note in the Inspector, shown as openPanelOn shows a panel (no panel moves before the
    // layout has settled).
    function _openShowNote(note, focus) {
        if (layoutSettled)
            openPanelOn("inspector", "showOpened", note, focus)
        else
            _openNoteOnly(note)
    }

    // The asset `ref` selected in the browser, then the note in the Inspector. With `focus` both
    // are visible afterwards (the Inspector first, unless it shares the browser's tabs) and the
    // keyboard is in the browser's grid.
    function _openShowAsset(ref, note, focus) {
        const insp = docks.inspector
        const browser = docks.browser
        if (focus && insp && browser) {
            if (!insp.isOpen)
                insp.open()
            if (!browser.isOpen || insp.tabHolder() !== browser.tabHolder())
                insp.setAsCurrentTab()
        }
        openPanelOn("browser", "showAsset", ref, focus)
        openPanelOn("inspector", "showOpened", note, false)
    }

    // The desktop test's line: the outcome's kind or code, nothing of the request; `openOutcome`
    // keeps the last one.
    property string openOutcome
    function _openLog(what) {
        openOutcome = what !== "" ? what : "unknown"
        console.info("open request: " + openOutcome)
    }

    // Brings Home, and so the Opened card, to the front. The Default layout that is still waiting
    // for its size opens Home in front anyway, and the focus goes in once it has settled.
    function showOpenedCard(focus) {
        if (!_defaultPending)
            openPanelOn("home", "", "", focus)
        else
            _focusHomeOnSettle = _focusHomeOnSettle || focus
    }

    // A panel shown with no keyboard focus (APP-065): never over a panel that holds the focus, and a
    // floating one's window isn't activated (a dock's raise does that). The person's way to it is the
    // taskbar flash or the agent's toast, then its shortcut. A closed panel may come back in the tabs
    // of the one with the focus, and nothing says where before it does, so then it stays closed.
    function showWithoutFocus(dock) {
        if (dock.content && dock.content.visible)
            return
        const holder = openPanels().find(d => d !== dock && d.panelHasFocus)
        if (!dock.isOpen) {
            if (!holder)
                dock.open()
        } else if (!holder || holder.tabHolder() !== dock.tabHolder()) {
            dock.setAsCurrentTab()
        }
    }

    // Opens panel `id`, and calls its `method(arg, focus)` when the panel has one; the keyboard
    // focus moves into it only with `focus`.
    function openPanelOn(id, method, arg, focus) {
        const dock = docks[id]
        if (!dock)
            return
        if (focus)
            showPanel(id)
        else
            showWithoutFocus(dock)
        const content = dock.content
        if (method && content && typeof content[method] === "function")
            content[method](arg, focus)
    }
    // --- end of open requests ---
}
