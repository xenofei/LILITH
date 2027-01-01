// The Asset browser's large pictures (APP-112, APP-143, APP-156; Appendix J "Large pictures"): a double
// click opens an asset, a take of an open stack or an Inbox item in the picture window; what isn't a
// double click (slow, with Ctrl or Shift, on the stack button); a first click scrolls nothing until
// the second can't come; and BrowserPicture, which follows the grid's current tile or the stack's
// take. Offscreen only: these windows take the keyboard.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

LargePictureCase {
    id: tc
    name: "BrowserLarge"

    readonly property string run: "r_20261201_0900"
    // What the fake core lists: project p's assets, and the Inbox's items.
    property var listed: []
    property var inbox: []

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property string stateDir: ""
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
                stateDir: host.stateDir
                stateWriteMs: 60000
            }
        }
    }

    // ---- the panel ----------------------------------------------------------------------------

    function iid(n) {
        return "in_" + n.toString(16).padStart(16, "0")
    }

    // `hero` has a round of three takes waiting; 39 plain assets follow it, more than the grid shows.
    function init() {
        compare(Qt.platform.pluginName, "offscreen", "these windows take the keyboard")
        listed = [Shapes.assetSummary("p", "hero", {runs_waiting: 1, status: "in_review"})]
        for (let i = 1; i < 40; ++i)
            listed.push(Shapes.assetSummary("p", "plain" + String(i).padStart(2, "0")))
        inbox = [1, 2, 3].map(n => Shapes.inboxEntry(iid(n), "ComfyUI_0000" + n + "_.png"))
    }

    function answerLists(t) {
        for (const c of open(t.core, "assets.query"))
            t.core.respond(c.id, t.core.assetsQueryAnswer(c.args, listed))
        for (const c of open(t.core, "projects.list"))
            t.core.respond(c.id, Shapes.projectsList([{project: "p", name: "P", status: "active", assets: listed.length}]))
        for (const c of open(t.core, "collections.list"))
            t.core.respond(c.id, Shapes.collectionsList([Shapes.quickCollection()]))
        for (const c of open(t.core, "inbox.list"))
            t.core.respond(c.id, Shapes.inboxListPage(inbox, null, {state: "on", folder: "C:/ComfyUI/output"}))
    }

    function listedAre(t, n) {
        tryVerify(() => {
            answerLists(t)
            return t.panel.assets.loaded && t.panel.grid.count === n
        }, 5000, "the list is in")
        settle(t)
    }

    function browse(stateDir) {
        const t = makeHost(hostComponent, {stateDir: stateDir || ""})
        listedAre(t, listed.length)
        t.panel.grid.forceActiveFocus(Qt.TabFocusReason)
        return t
    }

    function browseInbox() {
        const t = browse()
        t.panel.chooseSource("inbox")
        listedAre(t, inbox.length)
        t.panel.grid.forceActiveFocus(Qt.TabFocusReason)
        return t
    }

    function heroDetail(flags, ratings) {
        const files = [1, 2, 3].map(n => Shapes.runFile(run, "take" + n + ".png",
                                                        {take: n, primary: true, flag: (flags || {})[n], rating: (ratings || {})[n]}))
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", "hero"),
                                         {candidate_runs: [Shapes.candidateRun(run, "open", "2026-12-01T09:00:00Z", files)]}))
    }

    // `hero`'s stack open, its takes read.
    function openStack(t) {
        t.panel.grid.selectRow(0, "only")
        readStack(t)
    }

    // The same with `hero` the current tile, whatever is selected.
    function readStack(t) {
        keyClick(Qt.Key_Return)
        tryVerify(() => {
            for (const c of open(t.core, "asset.get"))
                t.core.respond(c.id, heroDetail({2: "pick"}, {2: 4}))
            return t.panel.takeStack.ready && t.panel.takeStack.takeCount === 3
        }, 3000, "the stack is read")
        settle(t)
    }

    function tile(t, row) {
        const item = t.panel.grid.itemAtIndex(row)
        verify(item, "row " + row + "'s tile")
        return item
    }

    // A click in the middle of a picture, and two of them.
    function click(item, modifiers) {
        mouseClick(item, 60, 90, Qt.LeftButton, modifiers || Qt.NoModifier)
    }

    function doubleClick(item, modifiers) {
        click(item, modifiers)
        click(item, modifiers)
    }

    function slowly() {
        wait(Qt.styleHints.mouseDoubleClickInterval + 50)
    }

    function assetPath(id) {
        return "projects/p/assets/" + id + "/" + id + ".png"
    }

    function shows(t, path, line) {
        tryCompare(part(t, "pictureView"), "path", path)
        compare(part(t, "pictureLine").text, line)
    }

    // ---- the double click -------------------------------------------------------------------------

    // The browser stays in front: no other panel is asked for.
    function test_a_double_click_opens_the_asset_in_its_window() { // spec: APP-112, APP-147
        const t = browse()
        const calls = t.core.calls.length
        doubleClick(tile(t, 2))
        isOpen(t)
        shows(t, assetPath("plain02"), "plain02")
        compare(t.panel.shell.opened, [])
        compare(t.panel.grid.selectedRefs(), [ref("plain02")], "the first click chose it")
        compare(t.core.calls.slice(calls).filter(c => c.name !== "app/thumbs.request"), [], "nothing is sent")
        // One click on another tile shows that one there, and a double click brings the window to the
        // front.
        const w = win(t)
        t.host.requestActivate()
        tryVerify(() => t.host.active, 2000)
        click(tile(t, 4))
        shows(t, assetPath("plain04"), "plain04")
        wait(50)
        verify(!w.active, "a click takes no keyboard")
        click(tile(t, 4))
        isOpen(t)
        compare(win(t), w)
    }

    function test_what_is_no_double_click_data() {
        return [
            {tag: "slow", by: t => { click(tile(t, 2)); slowly(); click(tile(t, 2)) }, selected: ["plain02"]},
            {tag: "two tiles", by: t => { click(tile(t, 1)); click(tile(t, 2)) }, selected: ["plain02"]},
            {tag: "Ctrl", by: t => { click(tile(t, 1)); doubleClick(tile(t, 2), Qt.ControlModifier) }, selected: ["plain01"]},
            {tag: "Shift", by: t => { click(tile(t, 1)); doubleClick(tile(t, 3), Qt.ShiftModifier) },
             selected: ["plain01", "plain02", "plain03"]},
            {tag: "a click, then Ctrl", by: t => { click(tile(t, 2)); click(tile(t, 2), Qt.ControlModifier) }, selected: []}
        ]
    }

    function test_what_is_no_double_click(row) { // spec: APP-147
        const t = browse()
        row.by(t)
        wait(30)
        verify(!win(t))
        compare(t.panel.grid.selectedRefs(), row.selected.map(ref))
    }

    function test_the_stack_button_doesnt_count() { // spec: APP-147
        const t = browse()
        const hero = tile(t, 0)
        const b = hero.stackButtonRect()
        verify(b, "hero has a stack button")
        click(hero)
        mouseClick(hero, b.x + b.width / 2, b.y + b.height / 2)
        compare(t.panel.grid.expandedRef, ref("hero"), "the stack opened")
        verify(!win(t))
    }

    // The tile under the pointer stays there for the second click; then it is scrolled into view.
    function test_a_cut_off_tile_waits_with_scrolling() { // spec: APP-112, APP-147
        const t = browse()
        const g = t.panel.grid
        const row = Math.floor(g.height / g.cellHeight) * g.columns
        const cut = tile(t, row)
        const y = cut.mapToItem(g, 0, 0).y
        verify(y < g.height - 40 && y + cut.height > g.height, "row " + row + " is cut off")
        mouseClick(cut, 60, 20)
        wait(50)
        compare(g.contentY, 0, "it hasn't moved")
        mouseClick(cut, 60, 20)
        isOpen(t)
        compare(g.currentRef, g.refAt(row))
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => g)
        // One click alone: in view once no second one can come.
        slowly()
        g.contentY = 0
        mouseClick(tile(t, row), 60, 20)
        compare(g.contentY, 0)
        tryVerify(() => g.contentY > 0 && cut.mapToItem(g, 0, 0).y + cut.height <= g.height + 0.5, 2000, "then it is in view")
        // A key doesn't wait.
        g.contentY = 0
        mouseClick(tile(t, row), 60, 20)
        keyClick(Qt.Key_Right)
        verify(g.contentY > 0, "the next tile is in view at once")
    }

    // Scrolled away from in the time a second click has: it isn't scrolled back.
    function test_the_wheel_after_a_click_has_the_last_word() { // spec: APP-112, APP-147
        const t = browse()
        const g = t.panel.grid
        click(tile(t, 1))
        for (let i = 0; i < 6; ++i)
            mouseWheel(g, g.width / 2, g.height / 2, 0, -120)
        slowly()
        tryVerify(() => !g.moving, 3000, "the wheel's scrolling is over")
        const y = g.contentY
        verify(tile(t, 1).mapToItem(g, 0, 0).y < 0, "the tile is cut off at the top: " + y)
        slowly()
        compare(g.contentY, y, "and stays there")
        compare([g.currentIndex, g.selectedRefs()], [1, [ref("plain01")]], "it is still the one chosen")
    }

    // The same for the takes of an open stack, which scroll sideways.
    function test_the_wheel_on_the_takes_has_the_last_word() { // spec: APP-112, APP-163
        const t = browse()
        t.host.width = 620
        openStack(t)
        const stack = t.panel.takeStack
        const flick = find(stack, "takeFlick")
        tryVerify(() => flick.interactive, 2000, "the takes don't fit")
        click(stack.itemForTake(1))
        for (let i = 0; i < 6; ++i)
            mouseWheel(flick, flick.width / 2, flick.height / 2, 0, -120)
        const x = flick.contentX
        verify(x > 30, "take 1 is cut off: " + x)
        slowly()
        compare([flick.contentX, stack.currentTake], [x, 1])
    }

    function test_a_double_click_opens_the_stacks_take() { // spec: APP-112, APP-163
        const t = browse()
        openStack(t)
        const calls = t.core.calls.length
        doubleClick(t.panel.takeStack.itemForTake(3))
        isOpen(t)
        compare(part(t, "pictureLine").text, "hero · Round 1, take 3 of 3 · not flagged · not rated")
        compare(t.panel.takeStack.currentTake, 3)
        compare(t.core.calls.slice(calls).filter(c => c.name !== "app/thumbs.request"), [], "nothing is sent")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        doubleClick(t.panel.takeStack.itemForTake(1), Qt.ControlModifier)
        click(t.panel.takeStack.itemForTake(1))
        click(t.panel.takeStack.itemForTake(2))
        wait(30)
        verify(!win(t), "with Ctrl, and on two takes, it is two clicks")
    }

    function test_a_double_click_opens_an_inbox_item_in_its_window() { // spec: APP-112, CORE-179
        const t = browseInbox()
        doubleClick(tile(t, 1))
        isOpen(t)
        settle(t)
        compare(part(t, "pictureLine").text, "ComfyUI_00002_.png (untrusted Inbox item)")
        ready(t)
        compare(t.panel.shell.opened, [])
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
    }

    // ---- the picture window ---------------------------------------------------------------------

    function test_w_shows_the_tile_and_the_arrows_move_the_grid() { // spec: APP-112, APP-143
        const t = browse()
        const g = t.panel.grid
        keyClick(Qt.Key_W)
        verify(!win(t), "no tile is current")
        g.selectRow(2, "only")
        openWindow(t)
        shows(t, assetPath("plain02"), "plain02")
        ready(t)
        keyClick(Qt.Key_Right)
        compare([g.currentIndex, g.selectedRefs()], [3, [ref("plain03")]])
        shows(t, assetPath("plain03"), "plain03")
        keyClick(Qt.Key_End)
        compare(g.currentIndex, 39)
        shows(t, assetPath("plain39"), "plain39")
        mouseClick(part(t, "pictureNext"))
        compare(g.currentIndex, 39, "the last one stays")
        keyClick(Qt.Key_Home)
        mouseClick(part(t, "pictureNext"))
        compare(g.currentIndex, 1)
        mouseClick(part(t, "picturePrevious"))
        shows(t, assetPath("hero"), "hero")
        keyClick(Qt.Key_W)
        closedOnto(t, () => g)
        compare(g.currentIndex, 0)
        compare(t.panel.shell.opened, [])
    }

    // One with no picture shows none, not the one before.
    function test_an_asset_without_a_picture() { // spec: APP-112
        listed[2] = Shapes.assetSummary("p", "plain02", {display: null, status: "planned"})
        const t = browse()
        t.panel.grid.selectRow(1, "only")
        openWindow(t)
        ready(t)
        keyClick(Qt.Key_Right)
        shows(t, "", "plain02")
        verify(!!win(t))
        keyClick(Qt.Key_Right)
        shows(t, assetPath("plain03"), "plain03")
        ready(t)
    }

    function test_with_a_stack_it_shows_the_take() { // spec: APP-112, APP-163
        const t = browse()
        openStack(t)
        const stack = t.panel.takeStack
        openWindow(t)
        const path = n => "projects/p/assets/hero/candidates/" + run + "/take" + n + ".png"
        shows(t, path(1), "hero · Round 1, take 1 of 3 · not flagged · not rated")
        keyClick(Qt.Key_Right)
        shows(t, path(2), "hero · Round 1, take 2 of 3 · picked · rated 4 of 5")
        keyClick(Qt.Key_End)
        compare(stack.currentTake, 3)
        keyClick(Qt.Key_Home)
        compare([stack.currentTake, t.panel.grid.currentIndex], [1, 0])
        // A flag goes to the take as in the panel, once; Shift+P moves on.
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        compare(argsOf(t.core, "asset.mark"), [{project: "p", asset_id: "hero", run_id: run, take: 1, flag: "pick", review_view: "grid"}])
        shows(t, path(2), "hero · Round 1, take 2 of 3 · picked · rated 4 of 5")
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.refusal("store.io", "The round is locked."))
        tryCompare(part(t, "pictureMessage"), "text", "1 edit wasn't applied: The round is locked.")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        compare([t.panel.grid.expandedRef, stack.currentTake], [ref("hero"), 2], "the stack is still open")
    }

    function test_the_culling_keys() { // spec: APP-112, APP-143
        const t = browse()
        t.panel.grid.selectRow(2, "only")
        openWindow(t)
        keyClick(Qt.Key_4)
        compare(argsOf(t.core, "asset.mark"), [{project: "p", asset_id: "plain02", rating: 4}])
        keyClick(Qt.Key_P)
        compare(argsOf(t.core, "asset.mark").length, 1)
        verify(part(t, "pictureMessage").text.startsWith("A flag goes on a take"), part(t, "pictureMessage").text)
        keyClick(Qt.Key_Space)
        compare([t.panel.quickLookRef, !!win(t)], ["", true], "Space does nothing here")
    }

    // The selection is behind the picture window, where nobody sees it.
    function test_a_key_acts_on_the_picture_shown_alone_data() {
        return [
            {tag: "the tile shown isn't selected", selected: [1], choose: t => {
                t.panel.grid.selectRow(1, "only")
                keyClick(Qt.Key_Right, Qt.ControlModifier)
            }},
            {tag: "five are selected", selected: [2, 3, 4, 5, 6], choose: t => {
                t.panel.grid.selectRow(6, "only")
                for (let i = 0; i < 4; ++i)
                    keyClick(Qt.Key_Left, Qt.ShiftModifier)
            }}
        ]
    }

    function test_a_key_acts_on_the_picture_shown_alone(row) { // spec: APP-112, APP-143
        const t = browse()
        const selected = row.selected.map(i => t.panel.grid.refAt(i))
        row.choose(t)
        compare([t.panel.grid.currentIndex, t.panel.grid.selectedRefs()], [2, selected])
        openWindow(t)
        shows(t, assetPath("plain02"), "plain02")
        const marks = [{rating: 0}, {rating: 1}, {rating: 2}, {rating: 3}, {rating: 4}, {rating: 5},
                       {label: "red"}, {label: "yellow"}, {label: "green"}, {label: "blue"}]
        marks.forEach((mark, i) => {
            const before = argsOf(t.core, "asset.mark").length
            keyClick(Qt.Key_0 + i)
            compare(argsOf(t.core, "asset.mark").slice(before), [Object.assign({project: "p", asset_id: "plain02"}, mark)], "key " + i)
            t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
        })
        keyClick(Qt.Key_B)
        compare(argsOf(t.core, "collection.save").map(a => a.add), [["p/plain02"]])
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        compare(t.panel.grid.selectedRefs(), selected, "the selection is as it was")
        // In the panel the same key acts on the selection.
        const before = argsOf(t.core, "asset.mark").length
        keyClick(Qt.Key_5)
        compare(argsOf(t.core, "asset.mark").slice(before).map(a => t.panel.grid.refAt(0).replace("hero", a.asset_id)), selected)
    }

    function test_with_a_stack_a_key_acts_on_its_asset_alone() { // spec: APP-112, APP-143, APP-163
        const t = browse()
        t.panel.grid.selectRow(3, "only")
        keyClick(Qt.Key_Home, Qt.ShiftModifier)
        const selected = ["hero", "plain01", "plain02", "plain03"].map(ref)
        readStack(t)
        compare(t.panel.grid.selectedRefs(), selected)
        openWindow(t)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_3)
        compare(argsOf(t.core, "asset.mark"), [{project: "p", asset_id: "hero", rating: 3}])
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
        keyClick(Qt.Key_7)
        keyClick(Qt.Key_B)
        compare(argsOf(t.core, "asset.mark").slice(1), [{project: "p", asset_id: "hero", label: "yellow"}])
        compare(argsOf(t.core, "collection.save").map(a => a.add), [["p/hero"]])
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
        keyClick(Qt.Key_X)
        compare(argsOf(t.core, "asset.mark").slice(2), [{project: "p", asset_id: "hero", run_id: run, take: 2, flag: "reject",
                                                         review_view: "grid"}], "a flag goes to the take shown")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        compare(t.panel.grid.selectedRefs(), selected)
    }

    function test_x_in_the_inbox_dismisses_the_item_shown_alone_data() {
        return [
            {tag: "the item shown isn't selected", selected: [1], choose: t => {
                t.panel.grid.selectRow(0, "only")
                keyClick(Qt.Key_Right, Qt.ControlModifier)
            }},
            {tag: "all are selected", selected: [1, 2, 3], choose: t => {
                keyClick(Qt.Key_Home)
                keyClick(Qt.Key_End, Qt.ShiftModifier)
                keyClick(Qt.Key_Left, Qt.ControlModifier)
            }}
        ]
    }

    function test_x_in_the_inbox_dismisses_the_item_shown_alone(row) { // spec: APP-112, CORE-179
        const t = browseInbox()
        row.choose(t)
        const selected = t.panel.grid.selectedRefs()
        compare(selected.length, row.selected.length)
        openWindow(t)
        compare(part(t, "pictureLine").text, "ComfyUI_00002_.png (untrusted Inbox item)")
        keyClick(Qt.Key_X)
        compare(argsOf(t.core, "inbox.dismiss"), [{import_ids: [iid(2)]}])
        compare(t.panel.grid.selectedRefs(), selected, "the selection is as it was")
        // It leaves the list: a second X is for none of the others.
        t.core.respond(open(t.core, "inbox.dismiss")[0].id, Shapes.inboxDismissed([iid(2)]))
        inbox.splice(1, 1)
        t.core.emit("inbox", "event", Shapes.inboxEvent("dismissed", iid(2)))
        listedAre(t, 2)
        keysDoNothing(t)
        compare(argsOf(t.core, "inbox.dismiss").length, 1)
        // (The Inbox is listed anew, and no item is current then: an arrow begins at the first.)
        says(t, gone, escHint)
        keyClick(Qt.Key_Right)
        compare(part(t, "pictureLine").text, "ComfyUI_00001_.png (untrusted Inbox item)")
        keyClick(Qt.Key_X)
        compare(argsOf(t.core, "inbox.dismiss").slice(1), [{import_ids: [iid(1)]}])
    }

    // The asset shown goes from elsewhere, with others selected beside it.
    function test_the_asset_shown_goes() { // spec: APP-112, APP-143
        const t = browse()
        t.panel.grid.selectRow(1, "only")
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        keyClick(Qt.Key_Left, Qt.ControlModifier)
        openWindow(t)
        shows(t, assetPath("plain02"), "plain02")
        let atOnce = false
        t.panel.assets.rowsRemoved.connect(() => { atOnce = true; keysDoNothing(t) })
        t.core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "plain02", change: "trashed"})
        tryVerify(() => t.panel.grid.count === 39 && t.panel.grid.selectedRefs().length === 2, 3000)
        verify(atOnce, "the keys came in the turn of the loss too")
        wait(30)
        keysDoNothing(t)
        says(t, gone, nextHint)
        keyClick(Qt.Key_Right)
        shows(t, assetPath("plain03"), "plain03")
        keyClick(Qt.Key_0)
        compare(argsOf(t.core, "asset.mark"), [{project: "p", asset_id: "plain03", rating: 0}])
    }

    // A ref that names nothing any more is for nothing else, whoever hands it in.
    function test_a_key_for_a_picture_that_is_gone_does_nothing_data() {
        return [{tag: "no tile is current", ref: ""}, {tag: "not listed any more", ref: ref("gone")}]
    }

    function test_a_key_for_a_picture_that_is_gone_does_nothing(row) { // spec: APP-112, APP-143
        const t = browse()
        t.panel.grid.selectRow(1, "only")
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        for (const key of ["rate.3", "label.red", "quick.toggle"])
            t.panel._cullKey(key, row.ref)
        compare([argsOf(t.core, "asset.mark"), argsOf(t.core, "collection.save")], [[], []])
        const i = browseInbox()
        i.panel.grid.selectRow(0, "only")
        i.panel._cullKey("flag.reject", row.ref)
        compare(argsOf(i.core, "inbox.dismiss"), [])
    }

    // Review's views are asked of the shell, which brings them to the front
    // (tst_picture_window_shell.qml).
    function test_a_views_key_data() {
        return [{tag: "E", key: Qt.Key_E, view: "loupe"}, {tag: "C", key: Qt.Key_C, view: "compare"},
                {tag: "N", key: Qt.Key_N, view: "survey"}]
    }

    function test_a_views_key(row) { // spec: APP-112, APP-143
        const t = browse()
        t.panel.grid.selectRow(2, "only")
        openWindow(t)
        keyClick(row.key)
        compare(t.panel.shell.opened, [{id: "review", method: "showView", arg: {ref: ref("plain02"), view: row.view}, focus: true}])
        verify(!!win(t))
    }

    function test_g_goes_to_the_grid() { // spec: APP-112, APP-143
        const t = browse()
        t.panel.grid.selectRow(2, "only")
        openWindow(t)
        keyClick(Qt.Key_G)
        homeOnto(t, () => t.panel.grid)
    }

    // The browser behind another tab: the window goes on with its list, and with the stack's takes.
    function test_it_stays_while_the_browser_is_covered() { // spec: APP-112, APP-143, APP-163
        const t = browse()
        openStack(t)
        openWindow(t)
        t.panel.visible = false
        wait(50)
        verify(win(t) && win(t).active)
        keyClick(Qt.Key_Right)
        compare(part(t, "pictureLine").text, "hero · Round 1, take 2 of 3 · picked · rated 4 of 5")
        keyClick(Qt.Key_U)
        compare(argsOf(t.core, "asset.mark"), [{project: "p", asset_id: "hero", run_id: run, take: 2, flag: null, review_view: "grid"}])
        keyClick(Qt.Key_G)
        compare(t.panel.shell.opened, [{id: "browser", method: "", arg: "", focus: true}])
        win(t).close()
        tryVerify(() => !win(t) && t.panel.grid.expandedRef === "" && !t.panel.detail.active, 2000, "the stack closes with it")
    }

    // Keep's dialog opens in the browser's window, in front.
    function test_keep_in_the_inbox() { // spec: APP-112, CORE-179
        const t = browseInbox()
        t.panel.grid.selectRow(0, "only")
        openWindow(t)
        keyClick(Qt.Key_Right)
        compare(part(t, "pictureLine").text, "ComfyUI_00002_.png (untrusted Inbox item)")
        keyClick(Qt.Key_P)
        tryVerify(() => t.panel.keepDialog && t.panel.keepDialog.opened && t.host.active, 2000, "the dialog is open, in front")
        verify(!!win(t))
        keyClick(Qt.Key_Escape)
        tryVerify(() => !t.panel.keepDialog.visible, 2000)
        compare(OpenPrompts.count, 0)
    }

    function test_it_closes_with_its_panel() { // spec: APP-112
        const t = browse()
        t.panel.grid.selectRow(1, "only")
        openWindow(t)
        t.panel.parent = null
        tryVerify(() => !win(t), 3000, "closed")
    }

    // The list changes as a whole, and no tile is current then. The user does that in LILITH's window; it
    // can come from elsewhere too, with the user in the picture window.
    function test_another_list_data() {
        const ends = {
            "another source": t => t.panel.chooseSource("inbox"),
            "another filter": t => t.panel.setFilters({status: ["approved"]}),
            // With an asset of every name of this one's.
            "another workspace": t => {
                listed = listed.map(a => Object.assign({}, a, {ref: a.ref.replace("0123456789abcdef", "fedcba9876543210")}))
                t.core.workspace = {id: "fedcba9876543210", path: "D:/art/other"}
                t.core.emit("workspace", "snapshot", {})
            }
        }
        const rows = []
        for (const name in ends)
            rows.push({tag: name, end: ends[name], inIt: false}, {tag: name + ", in the window", end: ends[name], inIt: true})
        return rows
    }

    function test_another_list(row) { // spec: APP-112
        const t = browse()
        t.panel.chooseSource("all")
        listedAre(t, 40)
        t.panel.grid.selectRow(2, "only")
        const w = openWindow(t)
        if (!row.inIt)
            leave(t)
        row.end(t)
        if (row.inIt)
            keysDoNothing(t)
        tryVerify(() => {
            answerLists(t)
            return t.panel.assets.loaded && !part(t, "pictureView").path
        }, 5000)
        says(t, row.inIt ? gone : "No picture is chosen in the Asset browser.", row.inIt ? escHint : "")
        compare(win(t), w)
        enter(t)
        keysDoNothing(t)
    }

    // The stack's take goes, or a new round takes its place: the take of the same number there is another
    // picture. A flag, a rating or a take beside it changes nothing.
    function test_the_stacks_take_goes_data() {
        const files = (run, takes) => takes.map(n => Shapes.runFile(run, "take" + n + ".png", {take: n, primary: true}))
        const answer = runs => Shapes.tool(Object.assign(Shapes.assetGetResult("p", "hero"), {candidate_runs: runs}))
        const first = state => Shapes.candidateRun(run, state, "2026-12-01T09:00:00Z", files(run, [1, 2, 3]))
        const next = "r_20261202_0900"
        return [
            {tag: "a new round", next: "hero · Round 2, take 2 of 3 · not flagged · not rated", answer: answer([first("open"),
                Shapes.candidateRun(next, "open", "2026-12-02T09:00:00Z", files(next, [1, 2, 3]))])},
            {tag: "the take is gone", next: "hero · Round 1, take 1 of 2 · not flagged · not rated", answer: answer([
                Shapes.candidateRun(run, "open", "2026-12-01T09:00:00Z", files(run, [1, 3]))])},
            {tag: "the round is signed off", next: "hero", answer: answer([first("selected")])},
            {tag: "another flag", next: "", answer: heroDetail({2: "reject"}, {2: 1})},
            {tag: "a take beside it is gone", next: "", answer: answer([
                Shapes.candidateRun(run, "open", "2026-12-01T09:00:00Z", files(run, [2, 3]))])}
        ]
    }

    function test_the_stacks_take_goes(row) { // spec: APP-112, APP-163
        const t = browse()
        openStack(t)
        openWindow(t)
        keyClick(Qt.Key_Right)
        const zoom = part(t, "pictureView")
        const was = zoom.path
        t.panel.detail.reload()
        tryVerify(() => open(t.core, "asset.get").length === 1, 3000)
        t.core.respond(open(t.core, "asset.get")[0].id, row.answer)
        if (row.next === "") {
            wait(60)
            compare([zoom.path, part(t, "pictureLine").text.indexOf("take 2 of") > 0], [was, true])
            return
        }
        keysDoNothing(t)
        wait(50)
        keysDoNothing(t)
        says(t, gone, nextHint)
        keyClick(Qt.Key_Right)
        compare(part(t, "pictureLine").text, row.next)
    }

    // Another asset gone, and a reload that still lists the one shown: it stays.
    function test_it_stays_while_its_asset_does() { // spec: APP-112
        const t = browse()
        t.panel.grid.selectRow(2, "only")
        openWindow(t)
        t.core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "plain01", change: "trashed"})
        tryVerify(() => t.panel.grid.count === 39, 3000)
        listed.splice(1, 1)
        listed.push(Shapes.assetSummary("p", "zebra"))
        t.core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "zebra", change: "created"})
        listedAre(t, 40)
        verify(!!win(t))
        shows(t, assetPath("plain02"), "plain02")
    }

    function test_the_walk() { // spec: APP-156
        const t = browse()
        t.panel.grid.selectRow(2, "only")
        openWindow(t)
        ready(t)
        compare(walk.report(win(t).contentItem), [])
    }
}
