// "Open from LILITH" (Task 20; APP-010, Appendix J "Shared dialogs"): the dialog's search (which
// waits for a pause in the typing, as the browser's), its type choice, its first page and its
// "Search to narrow the list."; the version or take of the asset chosen, read with one AssetDetail;
// what it returns (a version's ref, a take's ref, a loose file's path); its two openers (the Asset
// browser's toolbar and Home), which hand that to the shell's openTarget; typing in it reaching no
// panel's keys (Review Focus 2); and the accessibility walk. The answers are the core's own shapes
// (FakeCore, CoreShapes.js).
import QtQuick
import QtQuick.Dialogs
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "OpenFromLilith"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"

    Component {
        id: fakeComponent
        FakeCore {
            project: "p"
            workspace: ({id: "0123456789abcdef", path: "D:/art/harbor"})
        }
    }

    Component {
        id: selectionComponent
        Selection {}
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            readonly property alias panel: panel
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            BrowserPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Asset browser"
                shown: true
            }
        }
    }

    // The shell, for the openers' routing.
    FakeCore {
        id: shellCore
        project: "p"
    }
    QtObject {
        id: fakeShim
        function activate(window, takeFocus) {}
    }
    Component {
        id: shellComponent
        ShellWindow {
            core: shellCore
            shim: fakeShim
        }
    }

    // A record of `chosen`.
    QtObject {
        id: chosenSpy
        property var got: []
        function take(refOrPath) {
            got = got.concat([refOrPath])
        }
    }

    A11yWalk { id: walk }

    property var answered: ({})
    // The dialogs `chosenSpy` already hears.
    property var spied: []

    function init() {
        wait(100)
        answered = {}
        chosenSpy.got = []
    }

    function cleanup() {
        Thumbs.core = null
    }

    function makeCore() {
        return fakeComponent.createObject(tc)
    }

    function makePanel(core) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window is active")
        return host.panel
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && !answered[c.id] && core.cancelled.indexOf(c.id) < 0)
    }

    // The matches of an `assets.query` over `all`, as the core filters them by `text` and `type`
    // (FakeCore's answer leaves those to the test).
    function matches(args, all) {
        const text = String(args.text || "").toLowerCase()
        return all.filter(a => (text === "" || a.asset_id.indexOf(text) >= 0)
                               && (!args.type || a.type === args.type))
    }

    function answerQueries(core, all) {
        let n = 0
        for (const c of open(core, "assets.query")) {
            answered[c.id] = true
            if (core.respond(c.id, core.assetsQueryAnswer(c.args, matches(c.args, all))))
                ++n
        }
        return n
    }

    function answerGets(core) {
        for (const c of open(core, "asset.get")) {
            answered[c.id] = true
            core.respond(c.id, Shapes.tool(Shapes.assetGetResult(c.args.project, c.args.asset_id)))
        }
    }

    // The dialog asks over every project: its queries name none.
    function dialogQueries(core) {
        return core.calls.filter(c => c.name === "assets.query" && c.args.project === undefined)
    }

    function sample() {
        return [Shapes.assetSummary("p", "chr_crane", {approved_version: "1.1.0", status: "approved"}),
                Shapes.assetSummary("p", "chr_lamp", {type: "audio"}),
                Shapes.assetSummary("q", "env_harbor"),
                Shapes.assetSummary("q", "sfx_crane", {type: "audio"})]
    }

    function openDialog(panel) {
        panel.toolbar.openButton.clicked()
        const d = panel.openDialog
        verify(d, "the dialog is made at first use")
        tryVerify(() => d.opened, 2000, "the dialog opens")
        if (spied.indexOf(d) < 0) {
            d.chosen.connect(chosenSpy.take)
            spied.push(d)
        }
        return d
    }

    function loaded(core, d, all, rows) {
        tryVerify(() => {
            answerQueries(core, all)
            return d.list && d.list.loaded && d.rows.length === rows
        }, 3000, "the list shows " + rows + " rows")
    }

    // ---- the brief's three ----------------------------------------------------------------------

    function test_search_type_filter_and_choice() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const before = dialogQueries(core).length
        compare(before, 0, "no list before the dialog opens: nothing idle")
        const d = openDialog(panel)
        const all = sample()
        loaded(core, d, all, 4)
        compare(dialogQueries(core)[0].args.limit === undefined || dialogQueries(core)[0].args.limit === 200, true)
        compare(d.typeBox.model, ["All types", "image", "audio"], "the types the facets name")
        tryVerify(() => d.searchField.activeFocus, 2000, "the search field has the keyboard")
        // The search waits for a pause, then asks with the trimmed text.
        const asked = dialogQueries(core).length
        keyClick("c")
        keyClick("r")
        keyClick("a")
        compare(dialogQueries(core).length, asked, "nothing asked while typing")
        keyClick("n")
        keyClick("e")
        keyClick(Qt.Key_Space)
        tryVerify(() => dialogQueries(core).length === asked + 1, 2000, "asked after the pause")
        compare(dialogQueries(core)[asked].args.text, "crane", "trimmed")
        loaded(core, d, all, 2)
        compare(d.rows.map(r => r.asset_id), ["chr_crane", "sfx_crane"])
        // The type: audio only.
        d.typeBox.activated(2)
        tryVerify(() => dialogQueries(core).some(c => c.args.type === "audio" && c.args.text === "crane"), 2000,
                  "the type is asked")
        loaded(core, d, all, 1)
        compare(d.rows[0].asset_id, "sfx_crane")
        compare(d.typeBox.model, ["All types", "image", "audio"], "the types seen stay")
        d.typeBox.activated(0)
        loaded(core, d, all, 2)
        // The choice: the asset chosen, its versions and takes.
        compare(d.chosenRow.asset_id, "chr_crane", "the first row is chosen")
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "its detail is read")
        compare(open(core, "asset.get")[0].args, {project: "p", asset_id: "chr_crane"})
        answerGets(core)
        tryVerify(() => d.choices.length === 4, 2000, "two versions and the two takes of the open round")
        compare(d.choices.map(c => c.text), ["Version 1.1.0, approved", "Version 1.0.0",
                                             "Take 1 of round 3 (x.exr)", "Take 2 of round 3 (y.png)"])
        compare(d.chosenRef, ws + "p/chr_crane@1.1.0#sha256=" + "b".repeat(64), "the approved version is the default")
        compare(d.choices[2].ref, ws + "p/chr_crane@candidate/r_20261201_0900/x.exr")
        // Another asset: its own detail.
        d.resultList.currentIndex = 1
        compare(d.choices, [], "nothing until its detail is in")
        verify(!d.openButton.enabled, "nothing to open yet")
        tryVerify(() => open(core, "asset.get").some(c => c.args.asset_id === "sfx_crane"), 2000)
        d.close()
        tryVerify(() => !d.detail.active, 2000, "the detail rests once closed")
        compare(d.list, null, "and the list is gone: nothing idle")
    }

    function test_returns_a_ref_or_a_path() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        let d = openDialog(panel)
        const all = sample()
        loaded(core, d, all, 4)
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        answerGets(core)
        tryVerify(() => d.choices.length === 4, 2000)
        // A version: its ref as the core gives it.
        d.openButton.clicked()
        compare(chosenSpy.got, [ws + "p/chr_crane@1.1.0#sha256=" + "b".repeat(64)])
        verify(!d.visible, "it closes")
        // A take, from the keyboard.
        d = openDialog(panel)
        loaded(core, d, all, 4)
        tryVerify(() => {
            answerGets(core)
            return d.detail.loaded && d.choices.length === 4
        }, 3000, "its detail is read again")
        d.choiceBox.currentIndex = 3
        d.resultList.forceActiveFocus()
        keyClick(Qt.Key_Return)
        compare(chosenSpy.got[1], ws + "p/chr_crane@candidate/r_20261201_0900/y.png")
        verify(!d.visible)
        // Cancel and Escape: nothing chosen, the keyboard back on the button.
        d = openDialog(panel)
        d.cancelButton.clicked()
        verify(!d.visible)
        tryVerify(() => panel.toolbar.openButton.activeFocus, 2000, "the keyboard is back on its opener")
        d = openDialog(panel)
        tryVerify(() => d.searchField.activeFocus, 2000)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !d.visible, 2000, "Escape closes it")
        tryVerify(() => panel.toolbar.openButton.activeFocus, 2000, "the keyboard is back on its opener")
        compare(chosenSpy.got.length, 2, "neither chose anything")
        // A loose file: the native dialog (the offscreen platform's own here), then its path.
        d = openDialog(panel)
        d.looseButton.clicked()
        tryVerify(() => d.fileDialog.item !== null, 2000, "the file dialog is made")
        compare(d.fileDialog.item.fileMode, FileDialog.OpenFile, "it opens one file")
        d.fileDialog.item.reject()
        verify(d.visible, "cancelling it keeps this one open")
        d.chooseLoose("file:///D:/art/loose/crane%20b.png")
        compare(chosenSpy.got[2], "D:/art/loose/crane b.png")
        verify(!d.visible)
        // An asset with nothing to open: Open stays off and says why.
        d = openDialog(panel)
        loaded(core, d, all, 4)
        d.resultList.currentIndex = 2
        tryVerify(() => open(core, "asset.get").some(c => c.args.asset_id === "env_harbor"), 2000)
        for (const c of open(core, "asset.get")) {
            answered[c.id] = true
            core.respond(c.id, Shapes.tool(Shapes.assetGetResult("q", "env_harbor", {versions: [], candidate_runs: [],
                                                                                     approved_version: null})))
        }
        tryVerify(() => d.detail.loaded, 2000)
        compare(d.choices, [])
        verify(!d.openButton.enabled)
        compare(find(d.contentItem, "openChoiceLine").text, "This asset has no version or take to open yet.")
        d.close()
    }

    // Decision 22: the dialog holds OpenPrompts while it is open (the shell's shortcuts wait), and
    // lets go on every way out.
    function test_the_dialog_holds_the_open_prompts_while_open() { // spec: APP-010, P4a-R10
        const core = makeCore()
        const panel = makePanel(core)
        const base = OpenPrompts.count
        const all = sample()
        // Open.
        let d = openDialog(panel)
        compare(OpenPrompts.count, base + 1, "held while open")
        loaded(core, d, all, 4)
        tryVerify(() => {
            answerGets(core)
            return d.detail.loaded && d.choices.length === 4
        }, 3000)
        d.openButton.clicked()
        compare(OpenPrompts.count, base, "let go on Open")
        // Cancel.
        d = openDialog(panel)
        compare(OpenPrompts.count, base + 1)
        d.cancelButton.clicked()
        compare(OpenPrompts.count, base, "let go on Cancel")
        // Escape.
        d = openDialog(panel)
        tryVerify(() => d.searchField.activeFocus, 2000)
        compare(OpenPrompts.count, base + 1)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !d.visible, 2000)
        compare(OpenPrompts.count, base, "let go on Escape")
        // "Loose file…": held while the file dialog is open; its Cancel keeps this one open and held,
        // a file accepted closes it and lets go.
        d = openDialog(panel)
        d.looseButton.clicked()
        tryVerify(() => d.fileDialog.item !== null, 2000)
        compare(OpenPrompts.count, base + 1, "held under the file dialog")
        d.fileDialog.item.reject()
        verify(d.visible)
        compare(OpenPrompts.count, base + 1, "still held once the file dialog is cancelled")
        // A file accepted: the file dialog's onAccepted, as the test above reaches it (the offscreen
        // platform's dialog picks no file).
        d.looseButton.clicked()
        d.fileDialog.item.reject()
        d.chooseLoose("file:///D:/art/loose/c.png")
        tryVerify(() => !d.visible, 2000, "a file accepted closes it")
        compare(chosenSpy.got[chosenSpy.got.length - 1], "D:/art/loose/c.png")
        compare(OpenPrompts.count, base, "let go on a file accepted")
        // The opener destroyed while it is open.
        const other = makePanel(core)
        d = openDialog(other)
        compare(OpenPrompts.count, base + 1)
        other.Window.window.destroy()
        tryVerify(() => OpenPrompts.count === base, 2000, "let go when its opener goes")
    }

    function test_a11y() { // spec: APP-156, APP-163
        const core = makeCore()
        const panel = makePanel(core)
        const d = openDialog(panel)
        const all = sample()
        all[1].status = "candidate"
        loaded(core, d, all, 4)
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        answerGets(core)
        tryVerify(() => d.choices.length === 4, 2000)
        compare(walk.report(d.contentItem), [])
        compare(d.resultList.Accessible.role, Accessible.List)
        compare(d.resultList.itemAtIndex(0).Accessible.name, "chr_crane, p · image · Approved")
        // A candidate is a take waiting (APP-163), in the row's text and its name alike.
        const take = d.resultList.itemAtIndex(1)
        compare(take.Accessible.name, "chr_lamp, p · audio · Take waiting")
        compare(take.children[0].text, "chr_lamp   p · audio · Take waiting")
        // The tab chain: search, type, list, version or take, Loose file…, Cancel, Open.
        d.searchField.forceActiveFocus()
        const order = [d.typeBox, d.resultList, d.choiceBox, d.looseButton, d.cancelButton, d.openButton]
        for (const next of order) {
            keyClick(Qt.Key_Tab)
            verify(next.activeFocus, "Tab reaches " + next.objectName)
        }
        // The arrow keys move in the list.
        d.resultList.forceActiveFocus()
        compare(d.resultList.currentIndex, 0)
        keyClick(Qt.Key_Down)
        compare(d.resultList.currentIndex, 1)
        d.close()
    }

    function test_only_the_first_page_is_shown() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const d = openDialog(panel)
        const all = []
        for (let i = 0; i < 250; ++i)
            all.push(Shapes.assetSummary("p", "a" + String(i).padStart(4, "0")))
        loaded(core, d, all, 200)
        const line = find(d.contentItem, "openListLine")
        compare(line.text, "Search to narrow the list.")
        verify(line.visible)
        d.resultList.positionViewAtEnd()
        d.resultList.currentIndex = 199
        wait(300)
        compare(dialogQueries(core).filter(c => !!c.args.cursor).length, 0, "no second page is asked")
        compare(d.rows.length, 200)
        d.close()
    }

    // ---- decision 24 ----------------------------------------------------------------------------

    function test_typing_in_the_search_fires_no_panel_key() { // spec: APP-143, Review Focus 2
        const core = makeCore()
        const panel = makePanel(core)
        const browserAll = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "a0001"),
                            Shapes.assetSummary("p", "a0002")]
        tryVerify(() => {
            answerQueries(core, browserAll)
            return panel.assets.loaded && panel.grid.count === 3
        }, 3000, "the browser lists its rows")
        panel.grid.forceActiveFocus()
        panel.grid.selectRow(1, "only")
        const tile = panel.tilePx
        const d = openDialog(panel)
        tryVerify(() => d.searchField.activeFocus, 2000)
        const n = core.calls.length
        // Letters (the view, culling and keep keys among them), digits (ratings, labels) and Space
        // (quick look).
        for (const k of ["g", "e", "c", "n", "p", "x"])
            keyClick(k)
        for (const k of [Qt.Key_0, Qt.Key_1, Qt.Key_5, Qt.Key_6, Qt.Key_9])
            keyClick(k)
        keyClick(Qt.Key_Space)
        keyClick("P", Qt.ShiftModifier)
        compare(d.searchField.text, "gecnpx01569 P", "every key reaches the field")
        compare(panel.grid.currentIndex, 1, "the grid's current row stays")
        compare(panel.tilePx, tile)
        compare(panel.quickLookRef, "", "no quick look")
        verify(panel.selection.refs.length === 1, "the selection stays")
        const sent = core.calls.slice(n).map(c => c.name).filter(name => name !== "assets.query" && name !== "asset.get")
        compare(sent, [], "no mark, rating, label or keep was sent")
        d.close()
    }

    // ---- the two openers ------------------------------------------------------------------------

    function test_both_openers_hand_the_choice_to_the_shell() { // spec: APP-010, Appendix J
        shellCore.calls = []
        shellCore.cancelled = []
        shellCore.project = "p"
        shellCore.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
        const shell = createTemporaryObject(shellComponent, tc)
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the docks are laid out")
        const home = shell.docks.home.content
        verify(home.openFromLilithButton.visible, "Home has the button")
        compare(home.openFromLilithButton.text, "Open from LILITH…")
        home.openFromLilithButton.clicked()
        const hd = home.openDialog
        tryVerify(() => hd && hd.opened, 2000, "Home's dialog opens")
        hd.chooseLoose("file:///D:/art/loose/a.png")
        tryVerify(() => shellCore.calls.some(c => c.name === "ref.resolve"), 2000, "the shell resolves it")
        compare(shellCore.calls.filter(c => c.name === "ref.resolve")[0].args, {path: "D:/art/loose/a.png"})
        // The browser's toolbar.
        shell.showPanel("browser")
        const browser = shell.docks.browser.content
        compare(browser.toolbar.openButton.text, "Open from LILITH…")
        browser.toolbar.openButton.clicked()
        const bd = browser.openDialog
        tryVerify(() => bd && bd.opened, 2000, "the browser's dialog opens")
        verify(bd !== hd, "one dialog per opener")
        bd.chooseLoose("file:///D:/art/loose/b.png")
        tryVerify(() => shellCore.calls.filter(c => c.name === "ref.resolve").length === 2, 2000)
        compare(shellCore.calls.filter(c => c.name === "ref.resolve")[1].args, {path: "D:/art/loose/b.png"})
        compare(shell.docks.inspector.content.opened.state, "resolving", "the Inspector's note waits for it")
    }

    function find(item, name) {
        if (!item)
            return null
        if (item.objectName === name)
            return item
        for (let i = 0; i < item.children.length; ++i) {
            const f = find(item.children[i], name)
            if (f)
                return f
        }
        return null
    }
}
