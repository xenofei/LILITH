// Large pictures in the whole shell (APP-112, APP-065; Appendix J "Large pictures"): a double click in
// the Asset browser opens the picture window and leaves the browser in front; the one picture window
// stays when another tab covers its panel, goes over to another panel that opens a picture, sends the
// keyboard to the shell's window for a view, a note, another panel and a confirmation, follows Review to
// an asset chosen in the browser, and closes with the shell's window. A panel whose picture has the keyboard counts as the panel that has it
// (DockedPanel).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "ConfirmShapes.js" as Confirm
import "CoreShapes.js" as Shapes

LargePictureCase {
    id: tc
    name: "PictureWindowShell"

    QtObject {
        id: fakeShim
        function activate(window, takeFocus) {}
    }

    readonly property alias fake: core

    // One for every test, since it outlives their shells.
    FakeCore {
        id: core
        project: "p"
        workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
    }

    Component {
        id: shellComponent
        ShellWindow {
            core: tc.fake
            shim: fakeShim
        }
    }

    // The shell of the test before deletes its docks later (KDDockWidgets' names are process-wide):
    // let that run first.
    function init() {
        wait(100)
        core.calls = []
    }

    function answerAll() {
        const all = [Shapes.assetSummary("p", "img_dock"), Shapes.assetSummary("p", "img_gate")]
        for (const c of open(core, "assets.query"))
            core.respond(c.id, core.assetsQueryAnswer(c.args, all))
        for (const c of open(core, "asset.get"))
            core.respond(c.id, Shapes.tool(Shapes.assetGetResult("p", "img_dock")))
        answerThumbs(core)
    }

    // {core, host: the shell, panel: the browser}, the browser in front with img_dock chosen.
    function browse() {
        Thumbs.core = core
        const shell = createTemporaryObject(shellComponent, tc)
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.onScreen && shell.layoutSettled,
                  5000, "the docks are laid out")
        shell.requestActivate()
        shell.openPanelOn("browser", "showAsset", ref("img_dock"), true)
        const panel = shell.docks.browser.content
        tryVerify(() => {
            answerAll()
            return panel.grid.currentRef === ref("img_dock") && panel.grid.activeFocus && panel.grid.itemAtIndex(0)
        }, 5000, "the browser has the keyboard")
        return {core: core, host: shell, panel: panel}
    }

    function test_a_double_click_leaves_the_browser_in_front() { // spec: APP-112, APP-147
        const t = browse()
        const tile = t.panel.grid.itemAtIndex(0)
        mouseClick(tile, 60, 90)
        mouseClick(tile, 60, 90)
        isOpen(t)
        wait(50)
        verify(t.panel.visible && !t.host.docks.review.content.visible)
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
    }

    function test_nothing_without_the_focus_covers_it() { // spec: APP-065, APP-112
        const t = browse()
        const docks = t.host.docks
        const other = t.host.openPanels().find(d => d !== docks.browser && d.tabHolder() === docks.browser.tabHolder())
        verify(other, "a panel in the browser's tabs")
        openWindow(t)
        verify(docks.browser.panelHasFocus, "the browser counts as the panel with the keyboard")
        t.host.openPanelOn(other.uniqueName, "", "", false)
        wait(100)
        verify(t.panel.visible && !!win(t), other.uniqueName + " stays behind")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
    }

    // {core, host, panel: Review}, img_dock's take in its Large view, with Review in front.
    function reviewing(t) {
        t.host.openPanelOn("review", "showView", {ref: ref("img_dock"), view: "loupe"}, true)
        const review = t.host.docks.review.content
        tryVerify(() => {
            answerAll()
            return review.visible && review.loupe && review.loupe.activeFocus && review.hasOpenRound
                   && review.loupe.zoomView.pictureState === "ready"
        }, 5000, "Review's Large view has the keyboard")
        return {core: core, host: t.host, panel: review}
    }

    // Another tab in front of Review.
    function cover(r) {
        const docks = r.host.docks
        const other = r.host.openPanels().find(d => d !== docks.review && d.tabHolder() === docks.review.tabHolder())
        verify(other, "a panel in Review's tabs")
        r.host.showPanel(other.uniqueName)
        tryVerify(() => !r.panel.visible && r.host.active, 3000, other.uniqueName + " covers Review")
        return other
    }

    function test_a_key_for_another_panel_brings_the_shell_to_the_front_data() {
        return [{tag: "F6", key: Qt.Key_F6, modifiers: Qt.NoModifier}, {tag: "Ctrl+1", key: Qt.Key_1, modifiers: Qt.ControlModifier}]
    }

    function test_a_key_for_another_panel_brings_the_shell_to_the_front(row) { // spec: APP-112, APP-143
        const t = browse()
        const w = openWindow(t)
        keyClick(row.key, row.modifiers)
        tryVerify(() => t.host.active && !w.active, 3000, "the shell's window has the keyboard")
        verify(t.host.openPanels().some(d => d.panelHasFocus))
        compare(win(t), w, "the picture window stays open")
        if (row.key === Qt.Key_F6)
            verify(!t.host.docks.browser.panelHasFocus, "on from the picture's panel")
    }

    function test_it_stays_while_another_tab_covers_its_panel() { // spec: APP-112, APP-143, APP-165
        const r = reviewing(browse())
        const w = openWindow(r)
        cover(r)
        enter(r)
        compare(win(r), w)
        // A view, then a note: Review comes to the front with the keyboard there.
        keyClick(Qt.Key_G)
        homeOnto(r, () => r.panel.grid)
        cover(r)
        r.panel.showView({ref: ref("img_dock"), view: "loupe"}, false)
        settle(r)
        enter(r)
        keyClick(Qt.Key_A)
        homeOnto(r, () => r.panel.noteEditor || r.panel.grid, "the note has the keyboard")
        verify(!!r.panel.noteEditor)
    }

    function test_a_view_from_the_browsers_picture() { // spec: APP-112, APP-143
        const t = browse()
        openWindow(t)
        keyClick(Qt.Key_E)
        const review = t.host.docks.review.content
        tryVerify(() => {
            answerAll()
            return review.visible && review.loupe && review.loupe.activeFocus && t.host.active
        }, 5000, "Review's Large view has the keyboard")
        verify(!!OpenPicture.window)
    }

    // One window for the app, whichever panel opens it.
    function test_another_panel_takes_the_window_over() { // spec: APP-112
        const t = browse()
        const w = openWindow(t)
        const r = reviewing(t)
        openWindow(r)
        compare([win(r), win(t)], [w, null])
        tryCompare(part(r, "pictureView"), "path", r.panel.pictureWindow.picture.path)
        // What the browser does now is none of the window's business.
        t.panel.chooseSource("all")
        wait(50)
        compare(win(r), w)
    }

    // Review's picture open, and another asset chosen in the browser: one click shows that one in the
    // window, as Review does; a double click takes the same window over.
    function test_another_asset_in_the_browser() { // spec: APP-112, APP-147
        const t = browse()
        const r = reviewing(t)
        const w = openWindow(r)
        t.host.openPanelOn("browser", "", "", true)
        tryVerify(() => t.panel.visible && t.host.active, 3000)
        const gate = t.panel.grid.itemAtIndex(t.panel.grid.rowOf(ref("img_gate")))
        mouseClick(gate, 60, 90)
        tryVerify(() => {
            for (const c of open(core, "asset.get"))
                core.respond(c.id, Shapes.tool(Shapes.assetGetResult("p", "img_gate")))
            return win(r) && part(r, "pictureView").path.indexOf("/img_gate/") > 0
        }, 3000, "it follows Review to the other asset")
        compare([win(r), t.host.active], [w, true])
        wait(Qt.styleHints.mouseDoubleClickInterval + 50)
        mouseClick(gate, 60, 90)
        mouseClick(gate, 60, 90)
        isOpen(t)
        compare([win(t), win(r)], [w, null])
        compare(part(t, "pictureLine").text, "img_gate")
    }

    // Still open, it would keep the app running with no window of its own.
    function test_it_closes_with_the_shells_window() { // spec: APP-112
        const t = browse()
        const w = openWindow(t)
        t.host.close()
        compare([t.host.visible, w.visible, OpenPicture.window], [false, false, null], "in the same turn")
    }

    function test_a_confirmation_gets_no_key_meant_for_the_picture() { // spec: APP-112, P4a-R10
        const r = reviewing(browse())
        const panel = r.host.docks.confirmations.content
        const view = Confirm.view({id: "cf_0000000000000101"})
        r.host.openPanelOn("confirmations", "", "", true)
        tryVerify(() => {
            Confirm.answerLists(core, [view], [])
            return panel.list.loaded
        }, 3000)
        r.host.showPanel("review")
        tryVerify(() => r.panel.visible, 3000)
        r.panel._takeKeyboard()
        openWindow(r)
        panel.showConfirmation(view.id)
        for (const key of [Qt.Key_Return, Qt.Key_P, Qt.Key_Return, Qt.Key_X])
            keyClick(key)
        tryVerify(() => r.host.active && panel.dialogPopup.visible, 3000, "the confirmation is in front")
        for (const key of [Qt.Key_P, Qt.Key_Return, Qt.Key_X])
            keyClick(key)
        wait(50)
        verify(panel.dialogPopup.visible, "not answered")
        compare([Confirm.answers(core), argsOf(core, "asset.mark")], [[], []])
        verify(!!win(r))
        panel.dialogPopup.close()
        tryVerify(() => OpenPrompts.count === 0, 2000)
    }
}
