// Large pictures in the whole window (APP-112, APP-065; Appendix J "Large pictures"): a double click in
// the Asset browser brings Review forward with the keyboard in its Large view; and a panel whose full
// screen has the keyboard counts as the panel that has it (DockedPanel), so nothing opened without the
// focus covers it, which would close the full screen under the user's hands.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

LargePictureCase {
    id: tc
    name: "FullScreenShell"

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

    function test_a_double_click_brings_review_forward() { // spec: APP-112, APP-147
        const t = browse()
        const tile = t.panel.grid.itemAtIndex(0)
        mouseClick(tile, 60, 90)
        mouseClick(tile, 60, 90)
        const review = t.host.docks.review.content
        tryVerify(() => {
            answerAll()
            return review.visible && review.loupe && review.loupe.activeFocus
        }, 5000, "Review's Large view has the keyboard")
        compare(review.detail.assetRef, ref("img_dock"))
    }

    function test_nothing_without_the_focus_covers_it() { // spec: APP-065, APP-112
        const t = browse()
        const docks = t.host.docks
        const other = t.host.openPanels().find(d => d !== docks.browser && d.tabHolder() === docks.browser.tabHolder())
        verify(other, "a panel in the browser's tabs")
        openFull(t)
        verify(docks.browser.panelHasFocus, "the browser counts as the panel with the keyboard")
        t.host.openPanelOn(other.uniqueName, "", "", false)
        wait(100)
        verify(t.panel.visible && !!full(t), other.uniqueName + " stays behind")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        // A key for another panel does cover it, and full screen goes with its panel.
        openFull(t)
        t.host.showPanel(other.uniqueName)
        tryVerify(() => !full(t) && !t.panel.visible, 3000, "closed with its panel")
        tryVerify(() => other.panelHasFocus, 3000, "the keyboard is in the panel asked for")
    }
}
