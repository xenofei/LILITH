// The shell's windows and layout (APP-001 to APP-004, ARCH-116, P4a-R25): the restore order, the
// fall-back to the Default layout, a maximized round trip (KDDockWidgets #757), floating and
// re-docking, the window title and the shortcut map's keys. Plan 4c's part (P4c-R16 to P4c-R18,
// P4c-R30): layout version 2 and its `known`, the four new panels at their default places, only
// the global keys as application shortcuts, the new panels' `shown`, the one Selection, and the
// shared panels' state folder (Appendix J "Shared panels keep one state"). Each
// test that keeps a layout gives the shell its own temporary folder (TestFiles), never the app's
// real state folder.
import QtQuick
import QtTest
import Lilith.Shim
import Lilith.UiKit
import "../qml/shell/Panels.js" as Panels
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "Layout"
    when: windowShown
    width: 200
    height: 100

    FakeCore {
        id: fake
        project: "sketchbook"
    }

    Component {
        id: shellComponent
        ShellWindow { core: fake }
    }

    A11yWalk { id: walk }

    SignalSpy {
        id: pauseSpy
        signalName: "gpuPauseToggleRequested"
    }

    readonly property var defaultPanels: ["home", "jobs", "confirmations", "hardware", "usage",
                                          "diagnostics", "settings", "browser", "inspector", "review"]
    readonly property var newPanels: ["browser", "inspector", "review", "libraries"]

    // The shell of the test before deletes its docks later (KDDockWidgets' names are
    // process-wide): wait until they are gone.
    function init() {
        waitDocksGone()
    }

    // Docks a test made by hand, deleted after it whether it passed or not.
    property var madeDocks: []

    function cleanup() {
        // A test that failed while pointing mustn't leave the picker taking every input.
        LilShim.picker.stop()
        for (const dock of madeDocks)
            dock.deleteDockWidgetLater()
        madeDocks = []
    }

    // No main window and no dock of an earlier shell is left in KDDockWidgets.
    function waitDocksGone() {
        tryVerify(() => {
            const kddw = JSON.parse(DockLayout.serialize())
            return DockLayout.mainWindows().length === 0
                   && !(Array.isArray(kddw.allDockWidgets) && kddw.allDockWidgets.length > 0)
        }, 5000, "the earlier shell's docks are gone")
    }

    // The shell's layout is built and laid out: every shown dock has its size, and the layout
    // text is the same at two checks in a row.
    function waitLaidOut(shell) {
        let last = ""
        tryVerify(() => {
            const text = shell.layoutText()
            const same = text === last
            last = text
            return same && shell.docksSized()
        }, 5000, "the layout settles")
    }

    function makeShell(dir) {
        const shell = createTemporaryObject(shellComponent, tc, {stateDir: dir || ""})
        verify(shell, "ShellWindow created")
        return shell
    }

    function showShell(shell) {
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
    }

    // A shell is destroyed before the next one is made: KDDockWidgets' names are process-wide.
    function dropShell(shell) {
        shell.destroy()
        waitDocksGone()
    }

    function shown(shell, id) {
        const content = shell.docks[id].content
        return content.visible && content.width > 0 && content.Window.window === shell
    }

    function origin(shell, id) {
        return shell.docks[id].content.mapToItem(null, 0, 0)
    }

    function checkDefaultLayout(shell) {
        for (const id of defaultPanels) {
            verify(shell.docks[id].isOpen, id + " is open")
            verify(!shell.docks[id].isFloating, id + " is docked")
        }
        verify(!shell.docks.backups.isOpen, "Backups stays closed")
        verify(!shell.docks.libraries.isOpen, "Libraries stays closed")
        // In front of each tab group: Home, the Inspector and Hardware.
        for (const id of ["home", "inspector", "hardware"])
            tryVerify(() => shown(shell, id), 5000, id + " is shown")
        for (const id of ["jobs", "confirmations", "usage", "diagnostics", "settings", "browser", "review"])
            verify(!shell.docks[id].content.visible, id + " is a tab behind")
        // The Asset browser and Review are tabs beside Home, the Inspector beside Jobs.
        for (const id of ["browser", "review"])
            verify(shell.docks[id].tabHolder() === shell.docks.home.tabHolder(), id + " is a tab beside Home")
        verify(shell.docks.inspector.tabHolder() === shell.docks.jobs.tabHolder(), "the Inspector is a tab beside Jobs")
        // The right column's geometry is measured on its front tab, the Inspector (Jobs is behind it).
        verify(origin(shell, "inspector").x > origin(shell, "home").x, "the Inspector's column is right of Home")
        verify(origin(shell, "hardware").y > origin(shell, "home").y, "Hardware is below Home")
        // The Default layout's proportions (the owner's choice: ShellWindow.defaultRightShare and
        // defaultBottomShare, 28 % each), with the bottom row under Home only.
        // Each share is what Home's group leaves of the docking area, the separator included:
        // 28 % within 4 points, so a few pixels of bars don't matter and a 50/50 split fails.
        const area = shell.dockingArea
        const home = shell.docks.home.content
        const homeEnd = home.mapToItem(area, home.width, home.height)
        const right = (area.width - homeEnd.x) / area.width
        const bottom = (area.height - homeEnd.y) / area.height
        const share = 0.28   // the owner's choice, for both
        verify(Math.abs(right - share) <= 0.04,
               "the right column is " + (right * 100).toFixed(1) + " % of the width")
        verify(Math.abs(bottom - share) <= 0.04,
               "the bottom row is " + (bottom * 100).toFixed(1) + " % of the height")
        const inspector = shell.docks.inspector.content
        const inspectorTop = inspector.mapToItem(area, 0, 0).y
        verify(inspectorTop < 0.1 * area.height && inspectorTop + inspector.height > 0.98 * area.height,
               "the Inspector's column spans the full height: from " + inspectorTop + " for " + inspector.height
               + " of " + area.height)
        verify(Math.abs(shell.docks.hardware.content.width - shell.docks.home.content.width) <= 2,
               "the bottom row is as wide as Home: " + shell.docks.hardware.content.width + " against "
               + shell.docks.home.content.width)
    }

    // A layout saved with Confirmations in front of Jobs, or with every panel closed.
    function savedLayout(dir, closeAll) {
        const shell = makeShell(dir)
        showShell(shell)
        shell.docks.confirmations.setAsCurrentTab()
        tryVerify(() => shown(shell, "confirmations"))
        if (closeAll) {
            for (const id in shell.docks) {
                if (shell.docks[id].isOpen)
                    shell.docks[id].forceClose()
            }
            tryVerify(() => Object.keys(shell.docks).every(id => !shell.docks[id].isOpen))
        }
        compare(shell.saveLayout(), "", "the layout is saved")
        const text = TestFiles.read(dir + "/layout.json")
        verify(text !== null && text !== undefined, "layout.json is written")
        dropShell(shell)
        return text
    }

    function test_default_layout_without_a_saved_one() { // spec: APP-004, ARCH-010
        const dir = TestFiles.newDir("none")
        const shell = makeShell(dir)
        compare(shell.layoutOpened, "default")
        showShell(shell)
        checkDefaultLayout(shell)
        verify(!shell.layoutBanner.visible, "no banner")
        compare(shell.saveLayout(), "", "the 60 s save")
        compare(TestFiles.list(dir), [], "nothing is written until the layout changes")
    }

    function test_restore_runs_in_order() { // spec: APP-003
        const dir = TestFiles.newDir("order")
        savedLayout(dir)
        DockLayout.clearSteps()
        const shell = makeShell(dir)
        compare(shell.layoutOpened, "restored")
        compare(DockLayout.steps(), ["windows_created", "factory_registered", "restore", "clamp"])
        const details = DockLayout.stepDetails()
        compare(details[0].main_windows, ["image-main"], "the main window existed")
        compare(details[2].ok, true, "KDDockWidgets restored the blob")
        verify(details[3].windows >= 1, "the clamp placed the main window")
        showShell(shell)
        tryVerify(() => shown(shell, "confirmations"), 5000, "the saved tab is in front")
        verify(!shell.docks.jobs.content.visible, "Jobs is behind it")
    }

    function test_a_lone_backup_is_never_read() { // spec: APP-002
        // layout.json.bak is only ReplaceFileW's backup: with no layout.json, the Default opens.
        const text = savedLayout(TestFiles.newDir("source"))
        const dir = TestFiles.newDir("backup")
        verify(TestFiles.write(dir + "/layout.json.bak", text))
        const shell = makeShell(dir)
        compare(shell.layoutOpened, "default")
        showShell(shell)
        checkDefaultLayout(shell)
        verify(!shell.layoutBanner.visible, "no banner")
    }

    function test_a_layout_with_every_panel_closed_opens_as_saved() { // spec: APP-002, APP-156
        const dir = TestFiles.newDir("closed")
        savedLayout(dir, true)
        const shell = makeShell(dir)
        compare(shell.layoutOpened, "restored")
        compare(TestFiles.list(dir).filter(f => f.startsWith("layout.json.bad-")), [], "nothing is set aside")
        showShell(shell)
        verify(!shell.layoutBanner.visible, "no banner")
        verify(defaultPanels.every(id => !shell.docks[id].isOpen), "every panel stays closed")
        tryVerify(() => shell.noPanelsHint.visible, 5000, "the hint shows")
        compare(shell.noPanelsHint.text, "No panels open. Ctrl+1 opens Home.")
        compare(LilShim.accessibleOf(shell.noPanelsHint).name, "No panels open. Ctrl+1 opens Home.")
        shell.showPanel("home")
        tryVerify(() => shown(shell, "home"), 5000, "Home opens")
        verify(!shell.noPanelsHint.visible, "and the hint goes")
    }

    function test_the_end_of_the_session_saves() { // spec: APP-002
        const dir = TestFiles.newDir("session")
        const shell = makeShell(dir)
        showShell(shell)
        shell.docks.usage.setAsCurrentTab()
        tryVerify(() => shown(shell, "usage"), 5000, "Usage is the tab in front")
        DockLayout.saveRequested()   // as at a logoff, a shutdown or the application's quit
        const saved = TestFiles.read(dir + "/layout.json")
        verify(saved !== null && saved !== undefined, "layout.json is written")
    }

    function test_a_layout_that_never_settles_is_saved_after_the_fallback() { // spec: APP-002
        const dir = TestFiles.newDir("unsettled")
        const shell = makeShell(dir)
        // Home's content keeps a 0 width, as a panel that never laid out would.
        const content = shell.docks.home.content
        const pin = () => { if (content.width !== 0) content.width = 0 }
        content.widthChanged.connect(pin)
        pin()
        ignoreWarning(/layout_settle_timeout: .*these docks have no size: home/)
        shell.visible = true
        tryVerify(() => shell._sized, 5000, "the window shows")
        verify(!shell.layoutSettled, "not settled while Home has no size")
        tryVerify(() => shell.layoutSettled, shell.settleTimeoutMs + 3000, "settled by the fallback")
        content.widthChanged.disconnect(pin)
        shell.docks.usage.setAsCurrentTab()
        tryVerify(() => shown(shell, "usage"), 5000, "Usage is the tab in front")
        compare(shell.saveLayout(), "", "the save")
        const saved = TestFiles.read(dir + "/layout.json")
        verify(saved !== null && saved !== undefined, "layout.json is written after the fallback")
        dropShell(shell)
    }

    function test_a_layout_never_shown_is_not_saved_and_the_log_says_so() { // spec: APP-002
        const dir = TestFiles.newDir("unshown")
        const shell = makeShell(dir)
        ignoreWarning(/layout_save_skipped/)
        DockLayout.saveRequested()   // a logoff before the window ever showed
        compare(TestFiles.list(dir), [], "nothing is written")
        dropShell(shell)
    }

    function test_bad_layout_falls_back_to_default() { // spec: APP-002, APP-004
        const good = JSON.parse(savedLayout(TestFiles.newDir("good")))
        const newer = Object.assign({}, good, {kddw: Object.assign({}, good.kddw, {serializationVersion: 999})})
        // A blob KDDockWidgets accepts that opens no main window, or none of the panels.
        const noWindow = Object.assign({}, good, {kddw: {serializationVersion: good.kddw.serializationVersion,
                                                         mainWindows: []}})
        // One that names only panels this build doesn't know.
        let unknown = JSON.stringify(good.kddw)
        for (const id of Panels.all.map(p => p.id))
            unknown = unknown.split('"' + id + '"').join('"gone-' + id + '"')
        const unknownOnly = Object.assign({}, good, {kddw: JSON.parse(unknown)})
        for (const [what, text] of [["damaged", '{"layout": 1, "windows": [{"name": '],
                                    ["empty", ""],
                                    ["refused", JSON.stringify(newer)],
                                    ["no main window", JSON.stringify(noWindow)],
                                    ["unknown panels only", JSON.stringify(unknownOnly)]]) {
            const dir = TestFiles.newDir(what)
            verify(TestFiles.write(dir + "/layout.json", text), what)
            const shell = makeShell(dir)
            compare(shell.layoutOpened, "default_after_bad", what)
            const files = TestFiles.list(dir)
            verify(files.indexOf("layout.json") < 0, what + ": the file is set aside: " + files)
            const aside = files.filter(f => f.startsWith("layout.json.bad-"))
            compare(aside.length, 1, what + ": " + files)
            compare(TestFiles.read(dir + "/" + aside[0]), text, what + ": kept as it was")
            showShell(shell)
            checkDefaultLayout(shell)
            verify(shell.layoutBanner.visible, what + ": the banner shows")
            verify(shell.layoutBanner.text.indexOf(aside[0]) >= 0, shell.layoutBanner.text)
            dropShell(shell)
        }
    }

    function test_a_maximized_round_trip_keeps_the_docked_widths() { // spec: APP-002, APP-003
        const dir = TestFiles.newDir("maximized")
        let shell = makeShell(dir)
        showShell(shell)
        // A normal size well inside the screen, so the maximized one differs from it.
        shell.width = 1000
        shell.height = 600
        tryVerify(() => shell.width === 1000 && shell.height === 600, 5000, "the normal size")
        waitLaidOut(shell)
        shell.showMaximized()
        tryVerify(() => shell.visibility === Window.Maximized, 5000, "maximized")
        tryVerify(() => shell.width > 1100, 5000, "the maximized window is larger: " + shell.width)
        waitLaidOut(shell)
        const sizes = id => ({w: shell.docks[id].content.width, h: shell.docks[id].content.height})
        const before = {home: sizes("home"), jobs: sizes("jobs"), hardware: sizes("hardware")}
        shell.close()
        const saved = JSON.parse(TestFiles.read(dir + "/layout.json"))
        compare(saved.windows[0].maximized, true, "saved maximized")
        compare(saved.windows[0].geometry.w, 1000, "with its normal width")
        compare(saved.windows[0].geometry.h, 600, "and its normal height")
        dropShell(shell)
        for (let round = 1; round <= 3; ++round) {
            shell = makeShell(dir)
            compare(shell.layoutOpened, "restored")
            shell.visible = true
            tryVerify(() => shell.visibility === Window.Maximized, 5000, "restored maximized")
            tryVerify(() => shell.layoutSettled, 5000, "the restored layout is laid out")
            waitLaidOut(shell)
            for (const id in before) {
                const now = sizes(id)
                verify(Math.abs(now.w - before[id].w) <= 4 && Math.abs(now.h - before[id].h) <= 4,
                       "round " + round + ": " + id + " was " + JSON.stringify(before[id])
                       + ", is " + JSON.stringify(now))
            }
            shell.docks.jobs.setAsCurrentTab()   // a change, so the close saves again
            shell.close()
            dropShell(shell)
        }
    }

    // KDDockWidgets' own drag and resize areas (its separators', and the drag areas its title
    // and tab bar bases lay under our bars) are pointer gestures for rearranging the docks;
    // M1's keyboard routes are the dock's Float and Close buttons, its tabs and the shortcut map.
    function kddwDragArea(item) {
        const p = item.parent
        return String(item).startsWith("QQuickMouseArea") && p
               && (p.kddwSeparator !== undefined || p.titleBarCpp !== undefined || p.tabBarCpp !== undefined)
    }

    function test_the_shell_chrome_passes_the_walk() { // spec: APP-156
        const shell = makeShell("")
        showShell(shell)
        checkDefaultLayout(shell)
        verify(walk.interactiveCount(shell.contentItem, kddwDragArea) >= 12,
               "the walk sees the title-bar buttons and the tabs: "
               + walk.interactiveCount(shell.contentItem, kddwDragArea))
        compare(walk.report(shell.contentItem, kddwDragArea), [])
    }

    function test_dock_buttons_work_from_the_keyboard() { // spec: APP-156
        const shell = makeShell("")
        showShell(shell)
        shell.requestActivate()
        tryVerify(() => shell.active, 5000)
        const close = findItem(shell.contentItem, item => String(item).startsWith("LIconButton")
                                                           && item.text === "Close Hardware")
        verify(close, "the Close Hardware button")
        close.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => close.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        tryVerify(() => !shell.docks.hardware.isOpen, 5000, "Space closes Hardware")
    }

    // At the window's first width the right area is too narrow for its tabs' whole names.
    function test_every_tab_of_a_narrow_bar_can_be_clicked() { // spec: APP-001
        const shell = makeShell("")
        showShell(shell)
        for (const p of Panels.all.filter(p => p.area === "right")) {
            const tab = findItem(shell.contentItem, item => item.tabIndex !== undefined && item.title === p.title)
            verify(tab, p.title + "'s tab")
            const bar = tab.parent.parent
            const left = tab.mapToItem(bar, 0, 0).x
            verify(left >= 0 && left + tab.width <= bar.width,
                   p.title + "'s tab is in the bar: " + left + " to " + (left + tab.width) + " of " + bar.width)
            mouseClick(bar, left + tab.width / 2, bar.height / 2)
            tryVerify(() => shown(shell, p.id), 5000, "a click shows " + p.title)
        }
    }

    // The first item under `root` for which `test` holds.
    function findItem(root, test) {
        if (test(root))
            return root
        for (let i = 0; i < root.children.length; ++i) {
            const found = findItem(root.children[i], test)
            if (found)
                return found
        }
        return null
    }

    // The shell's side of ARCH-116: floating and docking back moves the panel's own item, so whatever
    // it holds stays. Every panel is real now; each also checks its own state (tst_settings and the rest).
    function test_float_and_redock_keeps_the_panel_s_own_item() { // spec: ARCH-116
        const shell = makeShell("")
        showShell(shell)
        const dock = shell.docks.settings
        const panel = dock.content
        dock.setAsCurrentTab()
        tryVerify(() => panel.visible && panel.width > 0, 5000, "Settings is in front")
        panel.objectName = "kept"
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell, 5000,
                  "Settings floats in its own window")
        tryVerify(() => panel.Window.window.visible, 5000)
        verify(dock.content === panel, "the same panel item")
        compare(panel.objectName, "kept")
        dock.isFloating = false
        tryVerify(() => panel.Window.window === shell, 5000, "Settings docks back")
        verify(dock.content === panel, "still the same panel item")
        compare(panel.objectName, "kept")
    }

    // --- The recovery sheet holds the close ------------------------------------------------------

    // A recovery sheet open in the shell's Backups panel, printed and saved by a fake: no test
    // prints.
    function openSheet(shell) {
        const panel = shell.docks.backups.content
        panel.sheetOut = {print: (text, window) => true, writeTo: (url, text) => true}
        panel.added({id: "dst_0000000a", label: "Blue drive"}, "LILITH backup recovery sheet\nPassword: TEST TEST TEST")
        tryVerify(() => shell.docks.backups.isOpen && panel.view === "sheet" && panel.sheetLoader.item, 5000,
                  "the sheet is open")
        tryVerify(() => panel.shown, 5000, shell.docks.backups.onScreenTerms())
        return panel
    }

    // The main window's close asked for as its title bar's button does: the window is active (the
    // floating window the sheet is in had the keys).
    function askedToClose(shell) {
        shell.requestActivate()
        tryVerify(() => shell.activeFocusItem !== null, 2000, "the main window has the keys")
        shell.close()
        verify(shell.visible, "the close is held")
        tryVerify(() => shell.quitAsk.opened, 2000, "the ask shows")
        tryVerify(() => shell.quitAsk.backButton.activeFocus, 2000, "Back has the keyboard")
    }

    function sheetInFront(shell, panel) {
        verify(shell.visible, "the window stays open")
        verify(!shell.quitAsk.visible, "the ask is gone")
        verify(shell.docks.backups.isOpen)
        compare(panel.view, "sheet")
        tryVerify(() => panel.sheetLoader.item && panel.sheetLoader.item.printButton.activeFocus, 2000,
                  "the sheet has the keyboard")
        verify(panel.sheetPending, "still unstored")
    }

    function test_an_unstored_recovery_sheet_holds_the_close() { // spec: OPS-050, APP-156
        const shell = makeShell()
        showShell(shell)
        const panel = openSheet(shell)
        verify(panel.sheetPending)
        askedToClose(shell)
        const ask = shell.quitAsk
        verify(shell.docks.backups.isOpen && shell.docks.home.isOpen, "the docks stay as they are")
        compare(ask.title, "Your recovery sheet isn't stored yet.")
        compare(ask.message, "LILITH shows the backup password only once. If you quit now, you can't see it again, "
                             + "and these backups can't be restored on another PC.")
        compare(ask.backButton.text, "Back to the recovery sheet")
        compare(ask.quitButton.text, "Quit anyway")
        compare(walk.report(ask.contentItem), [], "the ask passes the walk")
        compare([ask.backButton.Accessible.name, ask.quitButton.Accessible.name],
                ["Back to the recovery sheet", "Quit anyway"])
        keyClick(Qt.Key_Tab)
        verify(ask.quitButton.activeFocus, "Tab reaches Quit anyway")
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(ask.backButton.activeFocus, "and back")
        // Escape is Back.
        keyClick(Qt.Key_Escape)
        sheetInFront(shell, panel)
        // So is the button, with the panel closed meanwhile.
        shell.docks.backups.close()
        tryVerify(() => !shell.docks.backups.isOpen, 2000)
        askedToClose(shell)
        ask.backButton.click()
        tryVerify(() => shell.docks.backups.isOpen, 2000, "Back opens the panel again")
        sheetInFront(shell, panel)
        // Quit anyway closes.
        askedToClose(shell)
        ask.quitButton.click()
        tryVerify(() => !shell.visible, 2000, "Quit anyway lets the close through")
        verify(!ask.visible)
        dropShell(shell)
    }

    // The end of the session (a logoff or a shutdown) as the commitDataRequest handler runs it, with
    // the session manager's answer given (DockLayout.sessionEnding): no real end is faked.
    function test_an_unstored_recovery_sheet_holds_the_end_of_the_session() { // spec: OPS-050, APP-002
        const dir = TestFiles.newDir("session-end")
        const shell = makeShell(dir)
        showShell(shell)
        const file = dir + "/layout.json"
        shell.docks.diagnostics.setAsCurrentTab()
        tryVerify(() => shown(shell, "diagnostics"), 5000, "Diagnostics is the tab in front")
        // No sheet: saved, not held.
        verify(!DockLayout.sessionEnding(true), "nothing holds it")
        verify(TestFiles.read(file), "the layout is saved")
        verify(!shell.quitAsk.visible)
        const panel = openSheet(shell)   // the layout changes: Backups opens
        // The session manager won't let the app ask: saved, not held.
        verify(TestFiles.write(file, ""))
        verify(!DockLayout.sessionEnding(false), "no interaction, no hold")
        verify(TestFiles.read(file), "saved again")
        wait(50)
        verify(!shell.quitAsk.visible, "no ask")
        // It may ask: saved, then held, and the same ask shows. (A save writes only a changed layout.)
        shell.docks.usage.setAsCurrentTab()
        tryVerify(() => shown(shell, "usage"), 5000, "Usage is the tab in front")
        verify(TestFiles.write(file, ""))
        shell.requestActivate()
        verify(DockLayout.sessionEnding(true), "held")
        verify(TestFiles.read(file), "saved once more, the hold notwithstanding")
        tryVerify(() => shell.quitAsk.opened, 2000, "the ask shows")
        tryVerify(() => shell.quitAsk.backButton.activeFocus, 2000, "Back has the keyboard")
        verify(shell.visible && shell.docks.backups.isOpen, "nothing closed")
        shell.quitAsk.backButton.click()
        sheetInFront(shell, panel)
        // Stored, it isn't held.
        panel.sheetLoader.item.storedBox.click()
        verify(!DockLayout.sessionEnding(true), "a stored sheet doesn't hold it")
        wait(50)
        verify(!shell.quitAsk.visible)
        dropShell(shell)
    }

    function test_a_minimized_window_is_shown_again_for_the_ask() { // spec: OPS-050
        const shell = makeShell()
        showShell(shell)
        const panel = openSheet(shell)
        shell.showMinimized()
        tryVerify(() => shell.visibility === Window.Minimized, 2000, "minimized")
        shell.close()
        tryVerify(() => shell.quitAsk.opened, 2000, "the ask shows")
        tryVerify(() => shell.visibility !== Window.Minimized && shell.visibility !== Window.Hidden, 2000,
                  "the window is shown again: " + shell.visibility)
        compare(shell.visibility, Window.Windowed, "as it was")
        verify(shell.visible)
        shell.quitAsk.backButton.click()
        tryVerify(() => !shell.quitAsk.visible, 2000)
        panel.sheetLoader.item.storedBox.click()
        dropShell(shell)
    }

    // The newest call `name` the shared fake has had.
    function lastCall(name) {
        let call = null
        tryVerify(() => {
            const all = fake.calls.filter(c => c.name === name)
            call = all.length > 0 ? all[all.length - 1] : null
            return call !== null
        }, 5000, name + " is called")
        return call
    }

    function test_an_add_still_out_holds_the_close() { // spec: OPS-050, OPS-051
        const shell = makeShell()
        showShell(shell)
        shell.openPanelOn("backups", "", "", true)
        const panel = shell.docks.backups.content
        tryVerify(() => panel.shown, 5000, shell.docks.backups.onScreenTerms())
        panel.sheetOut = {print: (text, window) => true, writeTo: (url, text) => true}
        const before = fake.calls.length
        panel.addButton.click()
        compare(panel.view, "add")
        const read = lastCall("backup.destinations")
        verify(fake.calls.indexOf(read) >= before)
        const guid = "{aaaaaaaa-0000-0000-0000-000000000001}"
        verify(fake.respond(read.id, Shapes.backupDestinations([], [Shapes.backupCandidate(guid, "X:\\", "Spare",
                                                                                          1073741824, null)])))
        tryCompare(panel.addDrive.candidateRepeater, "count", 1)
        panel.addDrive.candidateRepeater.itemAt(0).pickButton.click()
        panel.addDrive.addButton.click()
        const add = lastCall("backup.destination_add")
        verify(fake.calls.indexOf(add) >= before)
        // Out, with no sheet yet: the close is held all the same, and the ask says why.
        verify(panel.sheetAwaited && panel.sheetPending)
        verify(!panel.sheetLoader.item, "no sheet yet")
        panel.showView("main")   // gone elsewhere in the panel meanwhile
        askedToClose(shell)
        const ask = shell.quitAsk
        verify(ask.awaitedText.visible)
        compare(ask.awaitedText.text, "A backup drive is still being added. If that makes the backup password, the "
                                      + "recovery sheet shows when it's done.")
        compare(walk.report(ask.contentItem), [])
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        verify(shell.visible, "the window stays open")
        tryVerify(() => shell.docks.backups.isOpen && panel.view === "add", 2000, "the add's view is in front")
        compare(panel.addDrive.candidateRepeater.count, 1, "as it stood, not read again")
        // The add answers with the sheet: it shows, and still holds the close.
        verify(fake.respond(add.id, Shapes.backupAdded(Shapes.backupRecord("dst_0000000000000001", "Spare", "5f1e", guid),
                                                       {password: "unused here", text: "LILITH backup recovery sheet"})))
        tryVerify(() => panel.view === "sheet" && panel.sheetLoader.item, 2000, "the sheet follows")
        verify(!panel.sheetAwaited && panel.sheetPending)
        verify(!ask.awaitedText.visible)
        panel.sheetLoader.item.storedBox.click()
        verify(!panel.sheetPending)
        dropShell(shell)
    }

    // The newest call `name` made since the fake had `since` calls.
    function newCall(name, since) {
        let call = null
        tryVerify(() => {
            const all = fake.calls.slice(since).filter(c => c.name === name)
            call = all.length > 0 ? all[all.length - 1] : null
            return call !== null
        }, 5000, name + " is called")
        return call
    }

    // The shell's Backups panel in front, its status answered with `destinations`, the add view's
    // `backup.destinations` with `records` (none by default), and the drive "Spare" picked: the add
    // not sent yet.
    function backupsReady(shell, destinations, since, records) {
        shell.openPanelOn("backups", "", "", true)
        const panel = shell.docks.backups.content
        tryVerify(() => panel.shown, 5000, shell.docks.backups.onScreenTerms())
        panel.sheetOut = {print: (text, window) => true, writeTo: (url, text) => true}
        const status = newCall("backup.status", since)
        verify(fake.respond(status.id, Shapes.backupStatus(destinations.length > 0 ? "ok" : "none", "Backups",
                                                           destinations)))
        tryVerify(() => panel.destinations.length === destinations.length, 2000, "the status is read")
        panel.addButton.click()
        const read = newCall("backup.destinations", since)
        verify(fake.respond(read.id, Shapes.backupDestinations(records || [], [Shapes.backupCandidate(spareGuid, "X:\\",
                                                                                   "Spare", 1073741824, null)])))
        tryCompare(panel.addDrive.candidateRepeater, "count", 1)
        panel.addDrive.candidateRepeater.itemAt(0).pickButton.click()
        return panel
    }

    readonly property string spareGuid: "{aaaaaaaa-0000-0000-0000-000000000001}"
    readonly property var blueRecord: Shapes.backupRecord("dst_0000000000000001", "Blue drive", "5f1d",
                                                          "{aaaaaaaa-0000-0000-0000-000000000009}")

    // Sends the add: its call, unanswered.
    function sendAdd(panel, since) {
        verify(panel.addDrive.addButton.enabled)
        const before = fake.calls.length
        panel.addDrive.addButton.click()
        const add = newCall("backup.destination_add", Math.max(since, before))
        verify(panel.sheetPending, "an add out holds")
        return add
    }

    function test_the_ask_says_what_an_add_out_means() { // spec: OPS-050, OPS-051
        // A destination listed, the add running: it goes on whatever happens to the app.
        let since = fake.calls.length
        let shell = makeShell()
        showShell(shell)
        let panel = backupsReady(shell, [Shapes.backupDestination("dst_0000000000000001", "Blue drive")], since,
                                 [blueRecord])
        let add = sendAdd(panel, since)
        compare(panel.addDrive.addingLine.text, "Adding Spare\u2026")
        verify(panel.addDrive.addingLine.visible)
        compare(panel.addDrive.addingLine.textFormat, Text.PlainText)
        askedToClose(shell)
        let ask = shell.quitAsk
        compare(ask.form, "adding")
        compare(ask.title, "A backup drive is still being added.")
        compare(ask.message, "If you quit now, LILITH still finishes adding it, and Backups shows it next time.")
        compare(ask.backButton.text, "Back to Backups")
        verify(!ask.awaitedText.visible)
        compare(walk.report(ask.contentItem), [])
        compare(ask.backButton.Accessible.name, "Back to Backups")
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        tryVerify(() => shell.docks.backups.isOpen && panel.view === "add", 2000, "the add's view")
        verify(fake.respond(add.id, Shapes.backupAdded(Shapes.backupRecord("dst_0000000000000002", "Spare", "5f1e",
                                                                           spareGuid), null)))
        tryVerify(() => !panel.sheetPending, 2000, "an add with no sheet releases it")
        dropShell(shell)

        // No destination listed, the add waiting for its confirmation: quitting means it isn't added.
        since = fake.calls.length
        shell = makeShell()
        showShell(shell)
        panel = backupsReady(shell, [], since)
        panel.addDrive.nameField.text = "Green <b>drive</b>"
        add = sendAdd(panel, since)
        compare(panel.addDrive.addingLine.text, "Adding Green <b>drive</b>\u2026", "the name typed, as plain text")
        verify(fake.respond(add.id, Shapes.pendingConfirmation("cf_00000000000000d1", "rt_d1")))
        tryCompare(panel, "awaitedConfirmation", "cf_00000000000000d1")
        compare(panel.addDrive.addingLine.text, "Waiting for your answer in Confirmations.")
        askedToClose(shell)
        ask = shell.quitAsk
        compare(ask.form, "confirmation")
        compare(ask.title, "A backup drive is still being added.")
        compare(ask.message, "It's waiting for your answer in Confirmations. If you quit now, it isn't added: add it "
                             + "again later.")
        compare(ask.backButton.text, "Back to Confirmations")
        verify(!ask.awaitedText.visible)
        compare(walk.report(ask.contentItem), [])
        // Back goes to Confirmations.
        shell.showPanel("home")
        tryVerify(() => shown(shell, "home"), 5000)
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        tryVerify(() => shell.docks.confirmations.isOpen && shown(shell, "confirmations"), 5000,
                  "Confirmations comes forward")
        verify(shell.visible)
        // Approved: it runs, and with no destination listed the ask has the sheet's words.
        fake.emit("confirmations", "event", Shapes.confirmationEvent("answered",
            Shapes.confirmation("cf_00000000000000d1", "backup.destination_add", "2026-12-20T00:00:00Z",
                                {state: "approved"})))
        tryCompare(panel, "awaitedConfirmation", "")
        compare(panel.addDrive.addingLine.text, "Adding Green <b>drive</b>\u2026")
        askedToClose(shell)
        compare(ask.form, "first")
        compare(ask.title, "Your recovery sheet isn't stored yet.")
        compare(ask.backButton.text, "Back to the recovery sheet")
        verify(ask.awaitedText.visible)
        // The add answers with no sheet: the hold ends, and the ask closes by itself.
        verify(fake.respond(add.id, Shapes.backupAdded(Shapes.backupRecord("dst_0000000000000003", "Green", "5f1f",
                                                                           spareGuid), null)))
        tryVerify(() => !panel.sheetPending, 2000)
        tryVerify(() => !ask.visible, 2000, "the ask closes")
        verify(shell.visible, "and nothing quits")
        dropShell(shell)
    }

    // The status lists a destination but the add view's own list has none (the status is stale):
    // the sheet's words, since this add may make the password.
    function test_a_destination_listed_only_by_the_status_keeps_the_sheet_words() { // spec: OPS-050
        const since = fake.calls.length
        const shell = makeShell()
        showShell(shell)
        const panel = backupsReady(shell, [Shapes.backupDestination("dst_0000000000000001", "Blue drive")], since, [])
        verify(panel.destinations.length === 1 && !panel.hasDestination)
        const add = sendAdd(panel, since)
        askedToClose(shell)
        compare(shell.quitAsk.form, "first")
        compare(shell.quitAsk.title, "Your recovery sheet isn't stored yet.")
        verify(shell.quitAsk.awaitedText.visible)
        verify(fake.respond(add.id, Shapes.refusal("backup.same_disk", "A backup can't live on the disk it protects")))
        tryVerify(() => !shell.quitAsk.visible, 2000)
        dropShell(shell)
    }

    // A logoff or shutdown (DockLayout.sessionEnding, the session-end handler's step) ends the core
    // too: the add's words say it stops; a plain close keeps the close's words.
    function test_a_session_end_says_the_add_stops() { // spec: OPS-050, APP-002
        const since = fake.calls.length
        const shell = makeShell()
        showShell(shell)
        const panel = backupsReady(shell, [Shapes.backupDestination("dst_0000000000000001", "Blue drive")], since,
                                   [blueRecord])
        verify(panel.hasDestination)
        const add = sendAdd(panel, since)
        const ask = shell.quitAsk
        // Running, at a session end.
        shell.requestActivate()
        verify(DockLayout.sessionEnding(true), "held")
        tryVerify(() => ask.opened, 2000)
        verify(ask.sessionEnd)
        compare(ask.form, "adding")
        compare(ask.title, "A backup drive is still being added.")
        compare(ask.message, "Signing out or shutting down now stops it before it's done: add the drive again later.")
        compare(walk.report(ask.contentItem), [])
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        // The same at a plain close.
        askedToClose(shell)
        verify(!ask.sessionEnd)
        compare(ask.message, "If you quit now, LILITH still finishes adding it, and Backups shows it next time.")
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        // Waiting for its confirmation, at a session end, then at a close.
        verify(fake.respond(add.id, Shapes.pendingConfirmation("cf_00000000000000f1", "rt_f1")))
        tryCompare(panel, "awaitedConfirmation", "cf_00000000000000f1")
        shell.requestActivate()
        verify(DockLayout.sessionEnding(true))
        tryVerify(() => ask.opened, 2000)
        compare(ask.form, "confirmation")
        compare(ask.message, "It's waiting for your answer in Confirmations. If Windows signs out or shuts down now, "
                             + "it isn't added: add it again later.")
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        askedToClose(shell)
        compare(ask.message, "It's waiting for your answer in Confirmations. If you quit now, it isn't added: add it "
                             + "again later.")
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        // The add ends; a sheet at a session end keeps the sheet's words.
        fake.emit("confirmations", "event", Shapes.confirmationEvent("answered",
            Shapes.confirmation("cf_00000000000000f1", "backup.destination_add", "2026-12-20T00:00:00Z",
                                {state: "approved"})))
        verify(fake.respond(add.id, Shapes.backupAdded(Shapes.backupRecord("dst_0000000000000002", "Spare", "5f1e",
                                                                           spareGuid),
                                                       {password: "unused here", text: "LILITH backup recovery sheet"})))
        tryVerify(() => panel.view === "sheet" && panel.sheetLoader.item, 2000)
        shell.requestActivate()
        verify(DockLayout.sessionEnding(true))
        tryVerify(() => ask.opened, 2000)
        compare(ask.form, "sheet")
        compare(ask.title, "Your recovery sheet isn't stored yet.")
        compare(ask.message, "LILITH shows the backup password only once. If you quit now, you can't see it again, "
                             + "and these backups can't be restored on another PC.")
        panel.sheetLoader.item.storedBox.click()
        tryVerify(() => !ask.visible, 2000, "stored: the ask closes by itself")
        dropShell(shell)
    }

    // A newer hold while the ask is open gives it its words: a close then a session end, and a
    // session end then a close.
    function test_an_open_ask_takes_the_newest_holds_words() { // spec: OPS-050, APP-002
        const since = fake.calls.length
        const shell = makeShell()
        showShell(shell)
        const panel = backupsReady(shell, [Shapes.backupDestination("dst_0000000000000001", "Blue drive")], since,
                                   [blueRecord])
        const add = sendAdd(panel, since)
        const ask = shell.quitAsk
        const closing = "If you quit now, LILITH still finishes adding it, and Backups shows it next time."
        const ending = "Signing out or shutting down now stops it before it's done: add the drive again later."
        // A close, then a session end.
        askedToClose(shell)
        compare(ask.form, "adding")
        compare(ask.message, closing)
        verify(DockLayout.sessionEnding(true))
        tryVerify(() => ask.sessionEnd, 2000, "the session end's words")
        verify(ask.opened, "the same ask, still open")
        compare(ask.message, ending)
        // Then a close again: back to the close's words.
        shell.close()
        verify(shell.visible)
        tryVerify(() => !ask.sessionEnd, 2000, "the close's words")
        compare(ask.message, closing)
        compare(ask.form, "adding", "the destinations checked again")
        ask.backButton.click()
        tryVerify(() => !ask.visible, 2000)
        // A session end, then a close.
        shell.requestActivate()
        verify(DockLayout.sessionEnding(true))
        tryVerify(() => ask.opened && ask.sessionEnd, 2000)
        compare(ask.message, ending)
        shell.close()
        tryVerify(() => !ask.sessionEnd, 2000)
        compare(ask.message, closing)
        verify(fake.respond(add.id, Shapes.refusal("backup.same_disk", "A backup can't live on the disk it protects")))
        tryVerify(() => !ask.visible, 2000)
        dropShell(shell)
    }

    // Events may have been missed (a snapshot, or resync_required): the add reads its confirmation
    // again, and waits only while it is still pending.
    function test_a_confirmations_resync_reads_the_wait_again() { // spec: OPS-051, APP-033
        const since = fake.calls.length
        const shell = makeShell()
        showShell(shell)
        const panel = backupsReady(shell, [], since)
        const add = sendAdd(panel, since)
        const id = "cf_00000000000000f2"
        verify(fake.respond(add.id, Shapes.pendingConfirmation(id, "rt_f2")))
        tryCompare(panel, "awaitedConfirmation", id)
        const row = state => Shapes.confirmation(id, "backup.destination_add", "2026-12-20T00:00:00Z", {state: state})
        // Still pending: the wait goes on.
        let before = fake.calls.length
        fake.emit("confirmations", "snapshot", {})
        let read = newCall("app/confirmation.get", before)
        compare(read.args, {confirmation_id: id})
        verify(fake.respond(read.id, Shapes.app({confirmation: row("pending")})))
        wait(50)
        compare(panel.awaitedConfirmation, id, "still pending: still waiting")
        compare(panel.addDrive.addingLine.text, "Waiting for your answer in Confirmations.")
        // Unknown to the core: still waiting (as the app's Core keeps waiting on one).
        before = fake.calls.length
        fake.emit("confirmations", "snapshot", {})
        read = newCall("app/confirmation.get", before)
        verify(fake.respond(read.id, Shapes.refusal("confirm.unknown", "No such confirmation.")))
        wait(50)
        compare(panel.awaitedConfirmation, id, "unknown: still waiting")
        compare(panel.addDrive.addingLine.text, "Waiting for your answer in Confirmations.")
        // No longer pending: the wait ends, and the line moves on.
        before = fake.calls.length
        fake.emit("confirmations", "resync_required", null)
        read = newCall("app/confirmation.get", before)
        verify(fake.respond(read.id, Shapes.app({confirmation: row("approved")})))
        tryCompare(panel, "awaitedConfirmation", "")
        compare(panel.addDrive.addingLine.text, "Adding Spare\u2026")
        verify(panel.sheetPending, "the add itself is still out")
        verify(fake.respond(add.id, Shapes.refusal("backup.same_disk", "A backup can't live on the disk it protects")))
        tryVerify(() => !panel.sheetPending, 2000)
        dropShell(shell)
    }

    function test_an_add_that_ends_releases_the_hold() { // spec: OPS-050, OPS-051
        const since = fake.calls.length
        const shell = makeShell()
        showShell(shell)
        const panel = backupsReady(shell, [], since)
        const ask = shell.quitAsk
        const endings = [
            {what: "refused", end: add => verify(fake.respond(add.id, Shapes.refusal("backup.same_disk",
                                                       "A backup can't live on the disk it protects")))},
            {what: "denied", end: add => {
                verify(fake.respond(add.id, Shapes.pendingConfirmation("cf_00000000000000e1", "rt_e1")))
                tryCompare(panel, "awaitedConfirmation", "cf_00000000000000e1")
                fake.emit("confirmations", "event", Shapes.confirmationEvent("answered",
                    Shapes.confirmation("cf_00000000000000e1", "backup.destination_add", "2026-12-20T00:00:00Z",
                                        {state: "denied"})))
            }},
            {what: "failed", end: add => {
                verify(fake.respond(add.id, Shapes.pendingConfirmation("cf_00000000000000e2", "rt_e2")))
                fake.emit("confirmations", "event", Shapes.confirmationEvent("answered",
                    Shapes.confirmation("cf_00000000000000e2", "backup.destination_add", "2026-12-20T00:00:00Z",
                                        {state: "approved"})))
                tryCompare(panel, "awaitedConfirmation", "")
                verify(panel.sheetPending, "approved, it runs")
                verify(fake.respond(add.id, Shapes.refusal("backup.tool", "The backup tool failed.")))
            }},
        ]
        for (const e of endings) {
            const add = sendAdd(panel, since)
            askedToClose(shell)
            e.end(add)
            tryVerify(() => !panel.sheetPending, 2000, e.what + ": the hold ends")
            tryVerify(() => !ask.visible, 2000, e.what + ": the ask closes by itself")
            verify(shell.visible, e.what + ": nothing quits")
            verify(panel.addDrive.problemText.visible, e.what + ": the add says why")
            compare(panel.addDrive.awaitedConfirmation, "")
        }
        shell.close()
        verify(!shell.visible, "with nothing out, it closes")
        dropShell(shell)
    }

    function test_a_stored_sheet_or_none_closes_without_asking() { // spec: OPS-050
        let shell = makeShell()
        showShell(shell)
        const panel = openSheet(shell)
        panel.sheetLoader.item.storedBox.click()
        verify(!panel.sheetPending, "stored")
        shell.close()
        verify(!shell.visible, "it closes")
        verify(!shell.quitAsk.visible, "with no ask")
        dropShell(shell)
        shell = makeShell()
        showShell(shell)
        verify(!shell.docks.backups.content.sheetPending)
        shell.close()
        verify(!shell.visible, "no sheet: it closes")
        verify(!shell.quitAsk.visible)
        dropShell(shell)
    }

    function test_window_title_names_the_project() { // spec: APP-164
        // The title follows the bar's project, and with no workspace there is no project (APP-016).
        const shell = makeShell("")
        compare(shell.title, "LILITH")
        // Another workspace forgets the project (ARCH-088), so it is set after.
        fake.workspace = {id: "ws1", path: "D:/art/harbor"}
        fake.project = "sketchbook"
        compare(shell.title, "LILITH — sketchbook")
        fake.project = "storyboard"
        compare(shell.title, "LILITH — storyboard")
        fake.project = ""
        compare(shell.title, "LILITH")
        fake.workspace = null
        fake.project = "sketchbook"
    }

    function test_shortcuts_show_their_panels() { // spec: APP-011
        const shell = makeShell("")
        showShell(shell)
        shell.requestActivate()
        tryVerify(() => shell.active, 5000, "the shell is the active window")
        keySequence("Ctrl+3")
        tryVerify(() => shown(shell, "confirmations"), 5000, "Ctrl+3 shows Confirmations")
        verify(shell.docks.confirmations.panelHasFocus, "and focuses it")
        keySequence("Ctrl+,")
        tryVerify(() => shown(shell, "settings"), 5000, "Ctrl+, shows Settings")
        keySequence("Ctrl+1")
        keyClick(Qt.Key_Comma, Qt.ControlModifier)
        tryVerify(() => shell.docks.settings.panelHasFocus, 5000, "Ctrl and the comma key show Settings")
        keySequence("Ctrl+1")
        tryVerify(() => shell.docks.home.panelHasFocus, 5000, "Ctrl+1 focuses Home")
        keySequence("F6")
        tryVerify(() => shell.docks.jobs.panelHasFocus && shown(shell, "jobs"), 5000, "F6 moves to Jobs")
        keySequence("Shift+F6")
        tryVerify(() => shell.docks.home.panelHasFocus, 5000, "Shift+F6 moves back to Home")
        pauseSpy.target = shell
        keySequence("Ctrl+Shift+P")
        compare(pauseSpy.count, 1, "Ctrl+Shift+P asks to pause or resume GPU work")
    }

    function test_the_shortcut_starts_the_picker() { // spec: QA-091
        const shell = makeShell("")
        verify(shell.bindings.some(b => b.scope === "global" && b.keys === "Ctrl+Shift+N" && b.action === "notes.pick"))
        showShell(shell)
        shell.requestActivate()
        tryVerify(() => shell.active, 5000, "the shell is the active window")
        // "Show Point and note" off hides the button only: the key still works.
        shell.topBar.showPointAndNote = false
        verify(!shell.topBar.pointButton.visible)
        keySequence("Ctrl+Shift+N")
        verify(LilShim.picker.active, "Ctrl+Shift+N starts pointing")
        // Pressed again while pointing, it does nothing: still pointing, nothing picked.
        shell.runAction("notes.pick")
        keySequence("Ctrl+Shift+N")
        verify(LilShim.picker.active)
        compare(LilShim.picker.picks, [])
        // Esc stays the picker's cancel.
        keyClick(Qt.Key_Escape)
        verify(!LilShim.picker.active, "Esc cancels")
    }

    // A layout saved with the four new panels closed (and `alsoClosed`), written back as plan 4a's
    // version 1 file would hold it: `layout` 1, no `known`, and KDDockWidgets' lists without the four,
    // which plan 4a never had. `arrange(shell)`, if given, changes the layout before it is saved.
    function writeVersion1(dir, alsoClosed, arrange) {
        const closed = newPanels.concat(alsoClosed || [])
        const shell = makeShell(dir)
        showShell(shell)
        for (const id of closed) {
            if (shell.docks[id].isOpen)
                shell.docks[id].forceClose()
        }
        tryVerify(() => closed.every(id => !shell.docks[id].isOpen), 5000, "closed: " + closed)
        if (arrange)
            arrange(shell)
        compare(shell.saveLayout(), "", "the layout is saved")
        const file = JSON.parse(TestFiles.read(dir + "/layout.json"))
        dropShell(shell)
        const isNew = x => newPanels.indexOf(typeof x === "string" ? x : (x ? x.uniqueName : "")) >= 0
        for (const key of ["allDockWidgets", "closedDockWidgets"]) {
            if (Array.isArray(file.kddw[key]))
                file.kddw[key] = file.kddw[key].filter(x => !isNew(x))
        }
        const blob = JSON.stringify(file.kddw)
        for (const id of newPanels)
            verify(blob.indexOf('"' + id + '"') < 0, "the version 1 blob doesn't name " + id + ": " + blob)
        verify(TestFiles.write(dir + "/layout.json", JSON.stringify({layout: 1, windows: file.windows, kddw: file.kddw})))
    }

    function test_version_1_docks_the_new_panels_at_their_defaults() { // spec: APP-002, APP-004
        const dir = TestFiles.newDir("version1")
        writeVersion1(dir)
        const shell = makeShell(dir)
        compare(shell.layoutOpened, "restored", "a version 1 file is a layout like any other")
        showShell(shell)
        for (const id of ["browser", "inspector", "review"]) {
            verify(shell.docks[id].isOpen, id + " is open")
            verify(!shell.docks[id].isFloating, id + " is docked")
        }
        verify(!shell.docks.libraries.isOpen, "Libraries stays closed")
        for (const id of ["browser", "review"]) {
            verify(shell.docks[id].tabHolder() === shell.docks.home.tabHolder(), id + " is a tab beside Home")
            verify(!shell.docks[id].content.visible, id + " is a tab behind Home")
        }
        tryVerify(() => shown(shell, "home"), 5000, "Home stays in front")
        verify(shell.docks.inspector.tabHolder() === shell.docks.jobs.tabHolder(), "the Inspector is a tab beside Jobs")
        tryVerify(() => shown(shell, "inspector"), 5000, "the Inspector is the right area's front tab")
        verify(!shell.docks.jobs.content.visible, "Jobs is behind it")
        // Saved again, the file is version 2 and knows every panel.
        shell.docks.usage.setAsCurrentTab()
        tryVerify(() => shown(shell, "usage"), 5000, "a change")
        compare(shell.saveLayout(), "", "the save")
        const saved = JSON.parse(TestFiles.read(dir + "/layout.json"))
        compare(saved.layout, 2)
        compare(saved.known, Panels.all.map(p => p.id))
    }

    function test_a_new_panel_in_an_empty_area_is_its_first_dock() { // spec: APP-002, APP-004
        const dir = TestFiles.newDir("emptyarea")
        writeVersion1(dir, ["jobs", "confirmations"])
        const shell = makeShell(dir)
        compare(shell.layoutOpened, "restored")
        showShell(shell)
        verify(!shell.docks.jobs.isOpen && !shell.docks.confirmations.isOpen, "Jobs and Confirmations stay closed")
        verify(shell.docks.inspector.isOpen && !shell.docks.inspector.isFloating, "the Inspector is docked")
        tryVerify(() => shown(shell, "inspector"), 5000, "the Inspector shows")
        verify(shell.docks.inspector.tabHolder() !== shell.docks.home.tabHolder(), "in a place of its own")
        const area = shell.dockingArea
        const home = shell.docks.home.content
        const inspector = shell.docks.inspector.content
        const homeEnd = home.mapToItem(area, home.width, 0).x
        const inspectorAt = inspector.mapToItem(area, 0, 0)
        verify(inspectorAt.x >= homeEnd, "right of Home: " + inspectorAt.x + " against " + homeEnd)
        verify(inspectorAt.x + inspector.width > 0.98 * area.width, "at the right edge")
        verify(inspectorAt.y < 0.1 * area.height && inspectorAt.y + inspector.height > 0.98 * area.height,
               "at the full height: from " + inspectorAt.y + " for " + inspector.height + " of " + area.height)
    }

    // A restore docks a new panel beside a peer in the main window only: Jobs and Confirmations
    // floating together, as tabs of one window, don't take the Inspector, which goes to the Default
    // layout's place for its area.
    function test_a_new_panel_joins_no_floating_peer() { // spec: APP-002, APP-004
        const dir = TestFiles.newDir("floatingpeers")
        writeVersion1(dir, [], shell => {
            const jobs = shell.docks.jobs
            jobs.isFloating = true
            tryVerify(() => jobs.content.Window.window && jobs.content.Window.window !== shell, 5000, "Jobs floats")
            jobs.addDockWidgetAsTab(shell.docks.confirmations)
            tryVerify(() => shell.docks.confirmations.tabHolder() === jobs.tabHolder(), 5000,
                      "Confirmations is a tab of Jobs' floating window")
            verify(!jobs.isFloating, "a dock sharing a floating window doesn't count as floating")
        })
        const shell = makeShell(dir)
        compare(shell.layoutOpened, "restored")
        showShell(shell)
        const floating = shell.docks.jobs.content.Window.window
        verify(floating && floating !== shell, "Jobs is restored in a floating window")
        verify(shell.docks.confirmations.tabHolder() === shell.docks.jobs.tabHolder(), "with Confirmations")
        verify(shell.docks.inspector.isOpen, "the Inspector is open")
        tryVerify(() => shell.docks.inspector.content.Window.window === shell, 5000, "in the main window")
        tryVerify(() => shown(shell, "inspector"), 5000, "the Inspector shows")
        const inFloating = Object.keys(shell.docks)
            .filter(id => shell.docks[id].isOpen && shell.docks[id].content.Window.window === floating)
        compare(inFloating.sort(), ["confirmations", "jobs"], "the floating window holds exactly Jobs and Confirmations")
        const area = shell.dockingArea
        const home = shell.docks.home.content
        const inspector = shell.docks.inspector.content
        const homeEnd = home.mapToItem(area, home.width, 0).x
        const inspectorAt = inspector.mapToItem(area, 0, 0)
        verify(inspectorAt.x >= homeEnd, "right of Home: " + inspectorAt.x + " against " + homeEnd)
        verify(inspectorAt.x + inspector.width > 0.98 * area.width, "at the right edge")
    }

    function test_version_2_keeps_a_closed_inspector_closed() { // spec: APP-002
        const dir = TestFiles.newDir("version2")
        let shell = makeShell(dir)
        showShell(shell)
        shell.docks.inspector.forceClose()
        tryVerify(() => !shell.docks.inspector.isOpen, 5000, "the Inspector closes")
        compare(shell.saveLayout(), "", "the layout is saved")
        const saved = JSON.parse(TestFiles.read(dir + "/layout.json"))
        compare(saved.layout, 2)
        compare(saved.known, Panels.all.map(p => p.id), "it knows every panel")
        dropShell(shell)
        shell = makeShell(dir)
        compare(shell.layoutOpened, "restored")
        showShell(shell)
        verify(!shell.docks.inspector.isOpen, "the Inspector stays closed")
        for (const id of ["browser", "review", "jobs", "confirmations"])
            verify(shell.docks[id].isOpen, id + " stays open")
    }

    function test_scope_bindings_are_not_application_shortcuts() { // spec: APP-143
        const shell = makeShell("")
        const global = shell.bindings.filter(b => b.scope === "global")
        verify(shell.bindings.some(b => b.scope === "browser_review" && b.keys === "P"), "the map has the scope's keys")
        compare(shell.shortcuts.count, global.length, "one application shortcut for each global key, no more")
        for (let i = 0; i < shell.shortcuts.count; ++i)
            compare(shell.shortcuts.objectAt(i).sequence, global[i].keys)
        for (const [keys, action] of [["Ctrl+7", "panel.browser"], ["Ctrl+8", "panel.inspector"],
                                      ["Ctrl+9", "panel.review"], ["Ctrl+0", "panel.libraries"]])
            verify(global.some(b => b.keys === keys && b.action === action), keys + " opens " + action)
    }

    function test_new_panels_wait_for_shown() { // spec: APP-136
        failOnWarning(/non-existent property/)
        const dir = TestFiles.newDir("shown")
        const shell = makeShell(dir)
        for (const id of newPanels)
            compare(shell.docks[id].content.shown, false, id + " isn't shown before the window is")
        // Each takes the state folder when its entry asks for it and the panel declares it (Settings
        // since it holds the Loupe's setting).
        for (const id of ["home", "browser", "review", "jobs", "settings"])
            compare(shell.docks[id].content.stateDir, dir, id + "'s stateDir")
        for (const id of ["inspector", "libraries"])
            verify(!("stateDir" in shell.docks[id].content), id + " declares no stateDir")
        showShell(shell)
        // The Default layout: the Inspector is its area's front tab; the Asset browser and Review are
        // open tabs behind Home, and Libraries is closed. Only the Inspector is shown.
        tryVerify(() => shell.docks.inspector.content.shown, 5000, "the Inspector, in front, is shown")
        tryVerify(() => shown(shell, "home"), 5000, "Home is in front")
        wait(300)   // past the dock's settle
        for (const id of ["browser", "review"]) {
            verify(shell.docks[id].isOpen, id + " is open")
            verify(!shell.docks[id].content.visible, id + " is a tab behind Home")
            compare(shell.docks[id].content.shown, false, id + ", behind a tab, isn't shown")
        }
        compare(shell.docks.libraries.content.shown, false, "Libraries, closed, isn't")
        // The Asset browser's tab brought to the front: shown, once, and for good.
        const browser = shell.docks.browser.content
        const spy = createTemporaryObject(spyComponent, tc, {target: browser, signalName: "shownChanged"})
        shell.docks.browser.setAsCurrentTab()
        tryVerify(() => browser.shown, 5000, "the Asset browser in front is shown")
        shell.docks.home.setAsCurrentTab()
        tryVerify(() => shown(shell, "home") && !browser.visible, 5000, "Home is in front again")
        wait(300)
        verify(browser.shown, "the Asset browser stays shown behind Home")
        compare(spy.count, 1, "shown was set once")
        compare(shell.docks.review.content.shown, false, "Review still isn't")
        // Plan 4a's panels keep their own `shown`: Diagnostics and Settings, behind Hardware, aren't.
        tryVerify(() => !shell.docks.diagnostics.content.shown && !shell.docks.settings.content.shown, 5000,
                  "Diagnostics and Settings behind a tab")
        shell.requestActivate()
        tryVerify(() => shell.active, 5000, "the shell is the active window")
        keySequence("Ctrl+0")
        tryVerify(() => shell.docks.libraries.isOpen && shell.docks.libraries.content.visible, 5000,
                  "Ctrl+0 opens Libraries")
        tryVerify(() => shell.docks.libraries.content.shown, 5000, "Libraries is shown")
        shell.docks.libraries.forceClose()
        tryVerify(() => !shell.docks.libraries.isOpen, 5000, "Libraries closes")
        verify(shell.docks.libraries.content.shown, "and stays shown: its reads have started")
    }

    // The shared panels keep one state (Appendix J): the Asset browser, Review, Settings (the
    // Loupe's setting in browser.json) and Jobs take the shared folder; Home keeps the app's.
    function test_shared_panels_take_the_shared_state_folder() { // spec: APP-157, APP-114
        const dir = TestFiles.newDir("app-state")
        const shared = TestFiles.newDir("shared-state")
        const shell = createTemporaryObject(shellComponent, tc, {stateDir: dir, sharedStateDir: shared})
        verify(shell, "ShellWindow created")
        for (const id of ["browser", "review", "jobs", "settings"])
            compare(shell.docks[id].content.stateDir, shared, id + "'s stateDir is the shared folder")
        compare(shell.docks.home.content.stateDir, dir, "Home keeps the app's")
        compare(Panels.all.filter(p => p.sharedState).map(p => p.id).sort(), ["browser", "generate", "jobs", "review", "settings"])
    }

    // A window that starts minimised shows no panel: `shown` waits until the window is restored.
    function test_shown_waits_for_a_restored_window() { // spec: APP-136
        const shell = makeShell(TestFiles.newDir("minimised"))
        shell.showMinimized()
        tryVerify(() => shell.visibility === Window.Minimized, 5000, "the window is minimised")
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        wait(300)   // past the dock's settle
        compare(shell.docks.inspector.content.shown, false, "the Inspector isn't shown in a minimised window")
        shell.showNormal()
        tryVerify(() => shell.visibility !== Window.Minimized, 5000, "the window is restored")
        tryVerify(() => shell.docks.inspector.content.shown, 5000, "the Inspector is shown once it is")
    }

    // A panel brought to the front that still isn't shown 1 s later is one warning naming each term of
    // the dock's on-screen test with its value, and whether its settle timer runs (here the window is
    // minimised, so the Asset browser can't be shown).
    function test_a_panel_not_shown_after_showPanel_is_one_warning() { // spec: APP-136
        const shell = makeShell(TestFiles.newDir("not-shown"))
        shell.showMinimized()
        tryVerify(() => shell.visibility === Window.Minimized, 5000, "the window is minimised")
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        ignoreWarning(new RegExp("^panel_not_shown: browser isn't shown 1 s after it was brought to the front: "
                                 + "isOpen=true item=true item\\.visible=(true|false) width=[\\d.]+ height=[\\d.]+ "
                                 + "window=true window\\.visible=true window\\.visibility=Minimized "
                                 + "window\\.active=(true|false) settle\\.running=false$"))
        failOnWarning(/panel_not_shown/)   // a second one
        shell.showPanel("browser")
        wait(1300)   // past the check
        compare(shell.docks.browser.shown, false, "the Asset browser isn't shown in a minimised window")
    }

    // A panel brought to the front that is shown writes nothing.
    function test_a_panel_shown_after_showPanel_writes_nothing() { // spec: APP-136
        failOnWarning(/panel_not_shown/)
        const shell = makeShell(TestFiles.newDir("shown-quiet"))
        showShell(shell)
        compare(shell.docks.browser.shown, false, "the Asset browser, behind Home, isn't shown yet")
        shell.showPanel("browser")
        tryVerify(() => shell.docks.browser.shown, 5000, "the Asset browser is shown")
        wait(1300)   // past the check
    }

    // A panel finds `stateDir` and `shown` already set in its Component.onCompleted, as it finds `core`;
    // one that declares neither is made with no warning. The panels are written for the test.
    function test_a_panel_has_stateDir_and_shown_when_it_completes() { // spec: APP-136
        failOnWarning(/non-existent property/)
        const dir = TestFiles.newDir("probe")
        verify(TestFiles.write(dir + "/ProbePanel.qml", [
            "import QtQuick",
            "Item {",
            "    required property var core",
            "    required property string title",
            "    property string stateDir",
            "    property bool shown",
            "    property var atCompletion: null",
            "    Component.onCompleted: atCompletion = {stateDir: stateDir, shown: shown, title: title}",
            "}"].join("\n")))
        verify(TestFiles.write(dir + "/BarePanel.qml", [
            "import QtQuick",
            "Item {",
            "    required property var core",
            "    required property string title",
            "}"].join("\n")))
        const entry = (id, file) => ({id: id, title: "Probe", source: "file:///" + dir + "/" + file, area: "",
                                      action: "", wantsStateDir: true, wantsShown: true})
        const probe = dockedComponent.createObject(tc, {panel: entry("probe-declares", "ProbePanel.qml"), core: fake,
                                                        stateDir: "D:/state", shown: true})
        const bare = dockedComponent.createObject(tc, {panel: entry("probe-bare", "BarePanel.qml"), core: fake,
                                                       stateDir: "D:/state", shown: true})
        madeDocks = [probe, bare].filter(dock => dock)
        verify(probe && probe.content, "the probe panel")
        compare(probe.content.atCompletion, {stateDir: "D:/state", shown: true, title: "Probe"})
        verify(bare && bare.content, "a panel that declares neither")
    }

    Component {
        id: dockedComponent
        DockedPanel {}
    }

    function test_one_selection_reaches_every_panel_that_declares_it() { // spec: APP-145
        failOnWarning(/non-existent property/)
        const shell = makeShell("")
        const selection = shell.selection
        verify(selection, "the shell's Selection")
        compare(selection.refs, [])
        compare(selection.rows, [])
        compare(selection.active, "")
        compare(selection.scope, "grid")
        compare(selection.source, "")
        const declaring = Panels.all.filter(p => "selection" in shell.docks[p.id].content).map(p => p.id)
        for (const id of ["browser", "inspector", "review"])
            verify(declaring.indexOf(id) >= 0, id + " declares selection: " + declaring)
        for (const id of declaring)
            verify(shell.docks[id].content.selection === selection, id + " has the shell's Selection")
        // The browser writes; the Inspector and Review read the same object, and Review writes the scope.
        const spy = createTemporaryObject(spyComponent, tc, {target: selection, signalName: "selectionChanged"})
        const fromBrowser = shell.docks.browser.content.selection
        fromBrowser.refs = ["ref-a", "ref-b"]
        fromBrowser.rows = [{name: "a"}, {name: "b"}]
        fromBrowser.active = "ref-b"
        fromBrowser.source = "project:sketchbook"
        fromBrowser.selectionChanged()
        compare(spy.count, 1)
        const inInspector = shell.docks.inspector.content.selection
        compare(inInspector.refs, ["ref-a", "ref-b"])
        compare(inInspector.rows.map(r => r.name), ["a", "b"])
        compare(inInspector.active, "ref-b")
        compare(inInspector.source, "project:sketchbook")
        shell.docks.review.content.selection.scope = "active"
        compare(inInspector.scope, "active")
    }

    // Point and note (plan 4e, Task 8): the context a note records, from what the shell shows.
    function test_note_context_names_what_the_app_shows() { // spec: QA-093
        const shell = makeShell("")
        showShell(shell)
        verify(shell.notes, "the shell's NotesBridge")
        compare(shell.notes.core, fake)
        compare(shell.notes.eventLog, shell.eventLog)
        fake.workspace = {id: "ws1", path: "D:/art/harbor"}
        shell.selection.rows = [{ref: "ref-a", asset_id: "as_a", approved_version: "v3"}]
        shell.selection.refs = ["ref-a"]
        shell.selection.active = "ref-a"
        const c = shell.noteContext()
        compare(c.visiblePanels, Panels.all.filter(p => shell.docks[p.id].isOpen).map(p => p.id))
        verify(c.visiblePanels.length > 0, "some panels are open")
        compare(c.workspaceId, "ws1")
        compare(c.selection, {assetId: "as_a", version: "v3"})
        compare(c.reviewView, shell.docks.review.isOpen ? String(shell.docks.review.content.view) : null)
        compare(c.theme, "dark")
        compare(c.window, {w: shell.width, h: shell.height, scale: shell.Screen.devicePixelRatio})
        shell.selection.active = ""
        compare(shell.noteContext().selection, null)
        fake.workspace = null
        compare(shell.noteContext().workspaceId, null)
    }

    Component {
        id: spyComponent
        SignalSpy {}
    }
}
