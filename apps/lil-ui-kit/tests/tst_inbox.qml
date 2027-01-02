// The Asset browser's Inbox (CORE-179, APP-010, APP-143, APP-156, ARCH-060; Appendix H "ComfyUI
// inbox"; Appendix J "Asset browser" and "Shared dialogs"): the Inbox bar (the watch line, New /
// Kept / Dismissed, "Keep…" and "Dismiss"), X and P on the Inbox, Dismiss in calls of at most 500,
// Keep through "Save to project" and `inbox.keep`'s answers, `keepInboxItem`, refused items, the
// `inbox` events, closing on a change of workspace, connection or source, untrusted text as plain
// text, and the accessibility walk. The panel runs in a window of its own at the shell's
// 1280 x 800, on FakeCore and the core's own shapes (CoreShapes.js).
import QtQuick
import QtQuick.Templates as T
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "Inbox"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string folder: "D:\\ComfyUI\\output"

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            workspace: ({id: "ws1", path: "D:/art/harbor"})
        }
    }

    Component {
        id: selectionComponent
        Selection {}
    }

    Component {
        id: shellComponent
        QtObject {
            property var opened: []
            function openPanelOn(id, method, arg, focus) {
                opened = opened.concat([{id: id, method: method, arg: arg, focus: focus}])
            }
        }
    }

    Component {
        id: hostComponent
        Window {
            id: host
            required property var core
            property string stateDir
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

    // A second window, as a floating dock's (the panel item moved into it).
    Component {
        id: floatComponent
        Window {
            width: 1280
            height: 800
            visible: true
            color: Theme.bg
        }
    }

    // The panel in a Loader, so a test can take it away; `overlay` is the window's popup layer.
    Component {
        id: loaderHostComponent
        Window {
            id: lhost
            required property var core
            readonly property alias loader: loader
            readonly property Item overlay: probe.overlay
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            Item {
                id: probe
                readonly property Item overlay: T.Overlay.overlay
            }

            Loader {
                id: loader
                anchors.fill: parent
                sourceComponent: Component {
                    BrowserPanel {
                        core: lhost.core
                        title: "Asset browser"
                        shown: true
                        stateWriteMs: 60000
                    }
                }
            }
        }
    }

    // The dialog, held by a guarded reference: null once it is destroyed.
    property QtObject heldDialog: null

    A11yWalk { id: walk }

    // The walk's exemption, as tst_browser's: a tile's stack button is a button for a screen
    // reader but not a tab stop, as the grid is one (APP-156).
    function stackButtons(item) {
        return item.objectName === "stackButton"
    }

    function cleanup() {
        Thumbs.core = null
        heldDialog = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function makeCore() {
        return fakeComponent.createObject(tc)
    }

    function makePanel(core, stateDir) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core, stateDir: stateDir || ""})
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = shellComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window is active")
        return host.panel
    }

    function iid(n) {
        return "in_" + n.toString(16).padStart(16, "0")
    }

    function entry(n, name, over) {
        return Shapes.inboxEntry(iid(n), name, over)
    }

    function refused(n, name, code, over) {
        return entry(n, name, Object.assign({sha256: null, refused: code, metadata_state: "none", metadata: undefined}, over || {}))
    }

    // What the fake core holds: the Inbox's entries (`any`: a page lists them whatever its state
    // asks), the watch, the projects, and the assets the types are counted over. `holdWatch`: the
    // watch reads are the test's to answer.
    function world(over) {
        return Object.assign({list: [], any: false, watch: {state: "on", folder: folder}, holdWatch: false,
                              projects: [{project: "harbor", name: "Harbor", status: "active", assets: 1},
                                         {project: "sketchbook", name: "Sketchbook", status: "active", assets: 2}],
                              assets: [Shapes.assetSummary("harbor", "brief_a", {type: "prompt_brief"}),
                                       Shapes.assetSummary("sketchbook", "b", {type: "image"}),
                                       Shapes.assetSummary("sketchbook", "c", {type: "image"})]}, over || {})
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function callsOf(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    // The three kinds of `inbox.list` read: the source list's count (500), the watch line's (1),
    // and the list's pages.
    function isCount(c) { return c.name === "inbox.list" && c.args.limit === 500 }
    function isWatch(c) { return c.name === "inbox.list" && c.args.limit === 1 }
    function isPage(c) { return c.name === "inbox.list" && !isCount(c) && !isWatch(c) }

    function pageReads(core) { return core.calls.filter(isPage).length }
    function countReads(core) { return core.calls.filter(isCount).length }
    function watchReads(core) { return core.calls.filter(isWatch).length }
    function openWatch(core) { return open(core, "inbox.list").filter(isWatch) }

    // `inbox.list`'s answer over the world's entries: by state (unless `any`), in pages of the
    // call's limit with a cursor of its own.
    function inboxAnswer(args, w) {
        const listed = w.list.filter(e => w.any || !args.state || e.state === args.state)
        const at = args.cursor ? Number(args.cursor.slice(1)) : 0
        const size = args.limit || 100
        const more = at + size < listed.length
        return Shapes.inboxListPage(listed.slice(at, at + size), more ? "c" + (at + size) : null, w.watch)
    }

    // Answers what is open.
    function answerOpen(core, w) {
        for (const c of core.calls) {
            if (!(c.id in core._open))
                continue
            if (c.name === "projects.list")
                core.respond(c.id, Shapes.projectsList(w.projects))
            else if (c.name === "collections.list")
                core.respond(c.id, Shapes.collectionsList([Shapes.quickCollection()]))
            else if (c.name === "inbox.list" && !(w.holdWatch && isWatch(c)))
                core.respond(c.id, inboxAnswer(c.args, w))
            else if (c.name === "assets.query")
                core.respond(c.id, core.assetsQueryAnswer(c.args, w.assets))
        }
    }

    // The panel on its first source (project sketchbook), the source list's lists read.
    function start(core, panel, w) {
        tryVerify(() => {
            answerOpen(core, w)
            return panel.assets.loaded && panel.sources.collectionsRead && panel.sources.projectsRead
        }, 5000, "the first source is listed")
    }

    // The Inbox shown, `n` rows listed (page after page).
    function showInbox(core, panel, w, n) {
        panel.chooseSource("inbox")
        compare(panel.source, "inbox")
        const top = panel.assets.index(-1, -1)
        tryVerify(() => {
            answerOpen(core, w)
            if (panel.assets.loaded && panel.grid.count < n && panel.assets.canFetchMore(top))
                panel.assets.fetchMore(top)
            return panel.assets.source === "inbox" && panel.assets.loaded && panel.grid.count === n
        }, 20000, "the Inbox is listed")
    }

    // Shows another state of the Inbox and waits for its `n` rows.
    function showState(core, panel, w, index, n) {
        const choice = find(panel.inboxBar, "inboxStateChoice")
        choice.currentIndex = index
        choice.activated(index)
        tryVerify(() => {
            answerOpen(core, w)
            return panel.assets.loaded && panel.grid.count === n
        }, 5000, "the state's rows")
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

    function focusGrid(panel) {
        panel.grid.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.grid.activeFocus, 2000, "the grid has the keyboard")
    }

    function line(panel) {
        return panel.sources.message
    }

    // P on the current tile, and the dialog open with its reads answered.
    function openKeep(core, panel, w) {
        focusGrid(panel)
        keyClick(Qt.Key_P)
        tryVerify(() => panel.keepDialog && panel.keepDialog.opened, 2000, "the dialog opens")
        const d = panel.keepDialog
        tryVerify(() => {
            answerOpen(core, w)
            return open(core, "projects.list").length === 0 && open(core, "assets.query").length === 0
        }, 2000, "its reads answered")
        wait(20)
        return d
    }

    function keptRef(project, id, name) {
        return ws + project + "/" + id + "@candidate/r_20261211_0900/" + name
    }

    // ---- tests --------------------------------------------------------------------------------

    function test_lists_new_by_default_with_kept_and_dismissed_filters() { // spec: CORE-179, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png", {state: "kept", kept_as: keptRef("sketchbook", "b", "b.png")}),
                                entry(3, "c.png", {state: "dismissed"})]})
        start(core, panel, w)
        compare(panel.inboxBar, null, "no bar off the Inbox")
        showInbox(core, panel, w, 1)
        const pages = () => core.calls.filter(isPage)
        compare(pages()[pages().length - 1].args.state, "new", "new items by default")
        verify(panel.inboxBar !== null, "the bar shows on the Inbox")
        const choice = find(panel.inboxBar, "inboxStateChoice")
        compare(choice.displayText, "New")
        compare(choice.Accessible.name, "Show: New")
        verify(panel.inboxBar.mapToItem(panel, 0, panel.inboxBar.height).y <= panel.grid.y, "the bar is above the grid")

        // Kept, from the keyboard.
        choice.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        compare(panel.filters, {state: "kept"})
        tryVerify(() => {
            answerOpen(core, w)
            return panel.assets.loaded && panel.grid.count === 1 && panel.grid.refAt(0) === iid(2)
        }, 3000, "the kept item")
        compare(pages()[pages().length - 1].args.state, "kept")
        compare(choice.Accessible.name, "Show: Kept")

        // Dismissed.
        showState(core, panel, w, 2, 1)
        compare(panel.grid.refAt(0), iid(3))
        compare(pages()[pages().length - 1].args.state, "dismissed")

        // Kept per source, as other filters are; no bar elsewhere.
        panel.chooseSource("project:sketchbook")
        tryVerify(() => panel.inboxBar === null, 2000, "the bar goes with the Inbox")
        panel.chooseSource("inbox")
        compare(panel.filters, {state: "dismissed"})
        tryVerify(() => panel.inboxBar !== null, 2000)
        compare(find(panel.inboxBar, "inboxStateChoice").displayText, "Dismissed")
        // The setter takes only the three states.
        panel.setInboxState("other")
        compare(panel.filters, {state: "dismissed"})
        panel.setInboxState("new")
        compare(panel.filters, {state: "new"})
    }

    function test_keep_opens_save_to_project_and_calls_inbox_keep() { // spec: APP-010, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "ComfyUI_00001_.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        const projectReads = callsOf(core, "projects.list").length

        keyClick(Qt.Key_P)
        tryVerify(() => panel.keepDialog && panel.keepDialog.opened, 2000, "P opens Save to project")
        const d = panel.keepDialog
        compare(d.title, "Save to project")
        compare(find(d.contentItem, "saveItemName").text, "ComfyUI_00001_.png", "the item kept is named")
        // The projects read again; the types from one assets.query over every project.
        tryVerify(() => callsOf(core, "projects.list").length === projectReads + 1, 2000, "the projects are read again")
        const typeReads = open(core, "assets.query").filter(c => c.args.facets)
        compare(typeReads.length, 1)
        compare(typeReads[0].args, {facets: true, limit: 1})
        answerOpen(core, w)
        tryVerify(() => d.types.length === 2, 2000, "the types the index knows")
        compare(d.types.slice().sort(), ["image", "prompt_brief"])
        tryVerify(() => d.chosenProject === "sketchbook", 2000, "sketchbook by default")
        compare(d.assetId, "comfyui_00001")
        tryVerify(() => d.chosenType === "image", 2000, "the type of its media kind")
        compare(d.typeBox.displayText, "image")
        compare(d.typeBox.count, 3, "the types, then Other…")
        verify(d.keepButton.enabled)

        mouseClick(d.keepButton)
        const keep = open(core, "inbox.keep")
        compare(keep.length, 1)
        compare(keep[0].args, {import_id: iid(1), project: "sketchbook", asset_id: "comfyui_00001", type: "image"})
        verify(d.busy, "busy until the answer")
        verify(!d.keepButton.enabled)
        const k = keptRef("sketchbook", "comfyui_00001", "ComfyUI_00001_.png")
        core.respond(keep[0].id, Shapes.inboxKept(k, "ComfyUI_00001_.png", ["the thumbnail couldn't be made"]))
        tryVerify(() => !d.visible, 2000, "closed")
        compare(line(panel), "Kept as " + k + ". the thumbnail couldn't be made")
        compare(panel.grid.count, 1, "no change until the model reloads")
        compare(panel.grid.refAt(0), iid(1))

        // With no warning: the ref alone.
        keyClick(Qt.Key_P)
        tryVerify(() => d.opened, 2000)
        answerOpen(core, w)
        mouseClick(d.keepButton)
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxKept(k, "ComfyUI_00001_.png"))
        tryVerify(() => !d.visible, 2000)
        compare(line(panel), "Kept as " + k + ".")

        // The button and Shift+P open it too; Escape cancels.
        const button = find(panel.inboxBar, "inboxKeep")
        mouseClick(button)
        tryVerify(() => d.opened, 2000, "the button opens it")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !d.visible, 2000, "Escape cancels")
        focusGrid(panel)
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        tryVerify(() => d.opened, 2000, "Shift+P opens it")
        mouseClick(d.cancelButton)
        tryVerify(() => !d.visible, 2000)
        compare(open(core, "inbox.keep").length, 0, "nothing sent by a cancel")

        // Sketchbook not listed: the first project.
        w.projects = [{project: "harbor", name: "Harbor", status: "active", assets: 1}]
        focusGrid(panel)
        keyClick(Qt.Key_P)
        tryVerify(() => d.opened, 2000)
        answerOpen(core, w)
        tryVerify(() => d.chosenProject === "harbor", 2000, "the first listed")
        d.close()
    }

    function test_already_kept() { // spec: CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const k = keptRef("sketchbook", "b", "b.png")
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png", {state: "kept", kept_as: k})]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")

        // Kept by someone else meanwhile: the core answers its kept_as.
        const d = openKeep(core, panel, w)
        mouseClick(d.keepButton)
        const other = keptRef("harbor", "a_other", "a.png")
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxAlreadyKept(other))
        tryVerify(() => !d.visible, 2000)
        compare(line(panel), "Already kept as " + other + ".")

        // A kept item opens no dialog.
        showState(core, panel, w, 1, 1)
        panel.grid.selectRow(0, "only")
        focusGrid(panel)
        panel.sources.message = ""
        keyClick(Qt.Key_P)
        wait(50)
        verify(!d.visible, "no dialog for a kept item")
        compare(line(panel), "Already kept as " + k + ".")

        // Only new items are dismissed.
        keyClick(Qt.Key_X)
        compare(callsOf(core, "inbox.dismiss").length, 0)
        compare(line(panel), "Only new items can be dismissed.")
    }

    function test_keep_inbox_item_opens_the_dialog() { // spec: APP-010, CORE-179, P4c-R29
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "first.png"), entry(2, "second.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        panel.grid.selectRow(0, "only")

        panel.keepInboxItem({import_id: iid(2)}, true)
        tryVerify(() => panel.keepDialog && panel.keepDialog.opened, 2000, "the dialog opens for that item")
        const d = panel.keepDialog
        compare(d.assetId, "second")
        answerOpen(core, w)
        tryVerify(() => d.keepButton.enabled, 2000)
        mouseClick(d.keepButton)
        compare(open(core, "inbox.keep")[0].args.import_id, iid(2))
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxKept(keptRef("sketchbook", "second", "second.png"), "second.png"))
        tryVerify(() => !d.visible, 2000)

        // Anything else than {import_id: <a non-empty string>} changes nothing.
        panel.sources.message = ""
        const keeps = callsOf(core, "inbox.keep").length
        for (const bad of [undefined, null, {}, {import_id: ""}, {import_id: 5}, iid(1), {id: iid(1)}]) {
            panel.keepInboxItem(bad, true)
            verify(!d.visible, "nothing opens for " + JSON.stringify(bad))
        }
        compare(line(panel), "")
        compare(callsOf(core, "inbox.keep").length, keeps)

        // With focus: the dialog's name field has the keyboard, and the grid has it back after.
        // (Elsewhere first: the state choice, as the search is off on the Inbox.)
        const elsewhere = find(panel.inboxBar, "inboxStateChoice")
        elsewhere.forceActiveFocus()
        tryVerify(() => elsewhere.activeFocus, 2000)
        panel.keepInboxItem({import_id: iid(1)}, true)
        tryVerify(() => d.opened, 2000)
        tryVerify(() => d.nameField.activeFocus, 2000, "the name field has the keyboard")
        d.close()
        tryVerify(() => !d.visible, 2000)
        tryVerify(() => panel.grid.activeFocus, 2000, "the grid has the keyboard after")

        // Not listed: an item gone, or another source; with focus, the grid takes the keyboard.
        elsewhere.forceActiveFocus()
        tryVerify(() => elsewhere.activeFocus, 2000)
        panel.keepInboxItem({import_id: iid(9)}, true)
        verify(!d.visible)
        compare(line(panel), "That Inbox item isn't listed any more.")
        tryVerify(() => panel.grid.activeFocus, 2000, "focus: the grid")
        elsewhere.forceActiveFocus()
        tryVerify(() => elsewhere.activeFocus, 2000)
        panel.keepInboxItem({import_id: iid(9)}, false)
        wait(20)
        verify(elsewhere.activeFocus, "no focus: the keyboard stays")
        panel.chooseSource("project:sketchbook")
        panel.sources.message = ""
        panel.keepInboxItem({import_id: iid(1)}, true)
        verify(!d.visible)
        compare(line(panel), "That Inbox item isn't listed any more.")
    }

    function test_dismiss_many_in_calls_of_500() { // spec: CORE-179, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const list = []
        for (let i = 0; i < 1103; ++i)
            list.push(entry(i + 1, "out_" + i + ".png", i === 0 || i === 600 || i === 1102 ? {state: "kept", kept_as: "x"} : {}))
        const w = world({list: list, any: true})
        start(core, panel, w)
        showInbox(core, panel, w, 1103)
        const fresh = list.filter(e => e.state === "new").map(e => e.import_id)
        compare(fresh.length, 1100)
        const selectAll = () => {
            panel.grid.selectRow(0, "only")
            panel.grid.selectRow(panel.grid.count - 1, "range")
        }
        focusGrid(panel)
        selectAll()

        keyClick(Qt.Key_X)
        let calls = open(core, "inbox.dismiss")
        compare(calls.length, 1, "one call at a time")
        compare(calls[0].args.import_ids, fresh.slice(0, 500), "the new ones only, 500 a call")
        // Another X (or Shift+X) while it is out sends nothing.
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(callsOf(core, "inbox.dismiss").length, 1)
        compare(line(panel), "Still dismissing.")
        core.respond(calls[0].id, Shapes.inboxDismissed(calls[0].args.import_ids))
        calls = open(core, "inbox.dismiss")
        compare(calls.length, 1, "the next once answered")
        compare(calls[0].args.import_ids, fresh.slice(500, 1000))
        core.respond(calls[0].id, Shapes.inboxDismissed(calls[0].args.import_ids))
        calls = open(core, "inbox.dismiss")
        compare(calls[0].args.import_ids, fresh.slice(1000))
        panel.sources.message = ""
        core.respond(calls[0].id, Shapes.inboxDismissed(calls[0].args.import_ids))
        compare(open(core, "inbox.dismiss").length, 0)
        compare(callsOf(core, "inbox.dismiss").length, 3)
        compare(line(panel), "", "success says nothing")
        verify(!panel.dismissing)

        // A failure stops the rest; the line counts what wasn't dismissed.
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        calls = open(core, "inbox.dismiss")
        compare(calls.length, 1, "Shift+X dismisses as X does")
        core.respond(calls[0].id, Shapes.refusal("store.io", "The disk is full."))
        compare(open(core, "inbox.dismiss").length, 0, "the rest isn't sent")
        compare(line(panel), "1100 entries weren't dismissed: The disk is full.", "the call that failed and the rest")

        // The button does what X does.
        mouseClick(find(panel.inboxBar, "inboxDismiss"))
        calls = open(core, "inbox.dismiss")
        compare(calls.length, 1, "the button")
        compare(calls[0].args.import_ids.length, 500)

        // The connection lost: what wasn't sent is dropped, and said.
        core.applyState({connection: "reconnecting"})
        tryVerify(() => line(panel) === "600 entries weren't dismissed: the core isn't connected, so nothing was sent.", 2000)
        core.respond(calls[0].id, Shapes.inboxDismissed(calls[0].args.import_ids))
        compare(open(core, "inbox.dismiss").length, 0, "nothing more is sent")
        core.applyState({connection: "ready"})

        // A workspace change likewise.
        tryVerify(() => {
            answerOpen(core, w)
            return panel.assets.loaded && !panel.assets.stale && panel.grid.count === 1103
        }, 20000, "listed again")
        focusGrid(panel)
        selectAll()
        keyClick(Qt.Key_X)
        calls = open(core, "inbox.dismiss")
        compare(calls.length, 1)
        core.workspace = {id: "ws2", path: "D:/art/quay"}
        tryVerify(() => line(panel) === "600 entries weren't dismissed: the workspace changed, so nothing was sent.", 2000)
        core.respond(calls[0].id, Shapes.inboxDismissed(calls[0].args.import_ids))
        compare(open(core, "inbox.dismiss").length, 0, "nothing more is sent")
    }

    function test_refused_items_say_why_and_only_dismiss() { // spec: CORE-179, ARCH-060, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "ok.png"), refused(2, "huge.mov", "too_large", {media_kind: "video"}),
                                refused(3, "lnk.png", "link"), refused(4, "bad.png", "path_invalid"),
                                refused(5, "CLAUDE.md", "instruction_surface", {media_kind: "text"}),
                                refused(6, "odd.png", "some_new_code")]})
        start(core, panel, w)
        showInbox(core, panel, w, 6)

        compare(panel.refusedWords("too_large"), "too large")
        compare(panel.refusedWords("link"), "a link, not a file")
        compare(panel.refusedWords("path_invalid"), "its path can't be used")
        compare(panel.refusedWords("instruction_surface"), "named like an agent's instruction file")
        compare(panel.refusedWords("some_new_code"), "some_new_code", "another code as it is")

        const tile = i => panel.grid.itemAtIndex(i)
        tryVerify(() => tile(5) !== null, 2000)
        compare(find(tile(0), "untrustedBadge").text, "untrusted")
        compare(tile(0).Accessible.name, "ok.png, untrusted Inbox item")
        compare(find(tile(1), "untrustedBadge").text, "not copied")
        compare(tile(1).Accessible.name, "huge.mov, untrusted Inbox item, not copied: too large")
        compare(tile(4).Accessible.name, "CLAUDE.md, untrusted Inbox item, not copied: named like an agent's instruction file")
        compare(tile(5).Accessible.name, "odd.png, untrusted Inbox item, not copied: some_new_code")
        // The tooltip.
        panel.grid.hoveredIndex = 2
        tryVerify(() => panel.grid.tooltip.text === "lnk.png\nInbox item, not copied: a link, not a file", 2000)
        panel.grid.hoveredIndex = 0
        tryVerify(() => panel.grid.tooltip.text === "ok.png\nInbox item (untrusted)", 2000)
        panel.grid.hoveredIndex = -1

        // Keep… is off while the current item is refused; P says why.
        const keepButton = find(panel.inboxBar, "inboxKeep")
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        verify(!keepButton.enabled, "Keep… off on a refused item")
        keyClick(Qt.Key_P)
        wait(50)
        verify(!panel.keepDialog || !panel.keepDialog.visible, "no dialog")
        compare(line(panel), "This item wasn't copied (too large), so it can only be dismissed.")
        panel.grid.selectRow(0, "only")
        verify(keepButton.enabled, "Keep… on a copied item")

        // Dismiss works on it.
        panel.grid.selectRow(1, "only")
        keyClick(Qt.Key_X)
        compare(open(core, "inbox.dismiss").map(c => c.args), [{import_ids: [iid(2)]}])
        core.respond(open(core, "inbox.dismiss")[0].id, Shapes.inboxDismissed([iid(2)]))
        panel.grid.selectRow(4, "only")
        mouseClick(find(panel.inboxBar, "inboxDismiss"))
        compare(open(core, "inbox.dismiss").map(c => c.args), [{import_ids: [iid(5)]}])
    }

    function test_inbox_unknown_and_hash_conflict_texts() { // spec: CORE-179, APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        const d = openKeep(core, panel, w)
        const error = find(d.contentItem, "saveError")

        mouseClick(d.keepButton)
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxUnknown())
        verify(d.opened, "it stays open")
        verify(!d.busy)
        verify(d.keepButton.enabled, "Keep again")
        compare(d.errorText, "There is no inbox entry with this import_id; inbox.list lists them.")
        verify(error.visible)

        mouseClick(d.keepButton)
        verify(d.errorText === "", "cleared while it asks")
        const conflict = Shapes.inboxHashConflict("inbox/" + iid(1) + "/a.png")
        core.respond(open(core, "inbox.keep")[0].id, conflict)
        verify(d.opened)
        compare(d.errorText, conflict.error.message)
        compare(error.text, conflict.error.message)
        compare(error.textFormat, Text.PlainText)
        compare(error.wrapMode, Text.Wrap)
        compare(error.maximumLineCount, 3)
        compare(d.errorTip.text, conflict.error.message, "whole in the tooltip")
        compare(error.Accessible.name, conflict.error.message)

        // A refused entry kept from elsewhere: params.invalid's words.
        mouseClick(d.keepButton)
        const words = "this inbox entry was refused and never copied, so there is no file to keep"
        core.respond(open(core, "inbox.keep")[0].id, Shapes.refusal("params.invalid", words))
        compare(d.errorText, words)
        compare(line(panel), "", "the line says nothing")
        d.close()
    }

    function test_dialog_validation() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        // A media kind with no type of its own: the first listed type.
        const w = world({list: [entry(1, "00042.png", {media_kind: "other"})],
                         assets: [Shapes.assetSummary("harbor", "brief_a", {type: "prompt_brief"})]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        const d = openKeep(core, panel, w)
        compare(d.assetId, "item_00042")
        tryVerify(() => d.chosenType === "prompt_brief", 2000, "the first listed type")
        const nameProblem = find(d.contentItem, "saveAssetNameProblem")
        const typeProblem = find(d.contentItem, "saveTypeProblem")

        const name = (text, problem) => {
            d.nameField.text = text
            compare(nameProblem.text, problem, JSON.stringify(text))
            compare(d.keepButton.enabled, problem === "", "Keep for " + JSON.stringify(text))
        }
        const rule = "A name is a lowercase letter, then lowercase letters, digits and '_', at most 63 characters."
        name("", "Give it a name.")
        name("9lives", rule)
        name("Bad-Name", rule)
        name("bad name", rule)
        name("a".repeat(64), rule)
        name("a".repeat(63), "")
        name("good_name_2", "")

        // Other…: a type of one's own.
        verify(!d.otherField.visible)
        d.typeBox.currentIndex = d.types.length
        d.typeBox.activated(d.types.length)
        verify(d.otherField.visible, "Other… shows its field")
        compare(typeProblem.text, "Give it a type.")
        verify(!d.keepButton.enabled)
        d.otherField.text = "a\u0007b"
        compare(typeProblem.text, "A type is one line of text.")
        verify(!d.keepButton.enabled)
        d.otherField.text = "  my type  "
        compare(typeProblem.text, "")
        verify(d.keepButton.enabled)
        // A later list of types keeps Other… chosen.
        d.types = ["prompt_brief", "image"]
        wait(20)
        verify(d.otherChosen, "still Other…")
        mouseClick(d.keepButton)
        compare(open(core, "inbox.keep")[0].args, {import_id: iid(1), project: "sketchbook", asset_id: "good_name_2", type: "my type"})
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxKept(keptRef("sketchbook", "good_name_2", "00042.png"), "00042.png"))
        tryVerify(() => !d.visible, 2000)

        // No type listed and none for the media kind: Other… by default.
        w.assets = []
        const d2 = openKeep(core, panel, w)
        verify(d2.otherChosen, "Other… when nothing is listed")
        compare(d2.typeBox.displayText, "Other…")
        d2.close()

        // The prefill: the stem made an asset id.
        compare(panel.suggestedAssetId("ComfyUI_00001_.png"), "comfyui_00001")
        compare(panel.suggestedAssetId("00042.png"), "item_00042")
        compare(panel.suggestedAssetId("Sunset Glow (v2).PNG"), "sunset_glow_v2")
        compare(panel.suggestedAssetId("Café crème.webp"), "cafe_creme")
        compare(panel.suggestedAssetId(".png"), "png")
        compare(panel.suggestedAssetId("日本.png"), "item")
        compare(panel.suggestedAssetId("no_extension"), "no_extension")
        compare(panel.suggestedAssetId("x".repeat(100) + ".png"), "x".repeat(63))
        compare(panel.suggestedAssetId("ab_".repeat(30)), ("ab_".repeat(21)).slice(0, 62))
        for (const n of ["ComfyUI_00001_.png", "00042.png", "日本.png", "<b>x</b>\u202E.png", "y".repeat(4000)])
            verify(/^[a-z][a-z0-9_]{0,62}$/.test(panel.suggestedAssetId(n)), "a valid id from " + n.slice(0, 20))
    }

    function test_events_new_kept_dismissed_watching() { // spec: CORE-179, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        wait(1100)
        answerOpen(core, w)

        for (const kind of ["new", "kept", "dismissed"]) {
            const pages = pageReads(core)
            const counts = countReads(core)
            const watches = watchReads(core)
            core.emit("inbox", "event", Shapes.inboxEvent(kind, iid(1)))
            tryVerify(() => {
                answerOpen(core, w)
                return pageReads(core) > pages && countReads(core) > counts
            }, 4000, kind + ": the list and the count are read again")
            compare(watchReads(core), watches, kind + ": not the watch")
            wait(1100)
            answerOpen(core, w)
        }

        // `watching`: the watch line reads it again; the list doesn't.
        const pages = pageReads(core)
        const watches = watchReads(core)
        w.watch = {state: "seeding", folder: folder}
        core.emit("inbox", "event", Shapes.watchingEvent("seeding"))
        tryVerify(() => watchReads(core) === watches + 1, 2000, "the watch is read again")
        answerOpen(core, w)
        tryVerify(() => panel.watchLine.text === "Starting…", 2000)
        wait(1100)
        answerOpen(core, w)
        compare(pageReads(core), pages, "the list isn't read again")

        // Decision 13's measure: the reads while 500 `dismissed` events arrive after one dismiss.
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1, "range")
        keyClick(Qt.Key_X)
        const call = open(core, "inbox.dismiss")[0]
        core.respond(call.id, Shapes.inboxDismissed(call.args.import_ids))
        const before = core.calls.length
        const t0 = Date.now()
        for (let i = 0; i < 500; ++i)
            core.emit("inbox", "event", Shapes.inboxEvent("dismissed", iid(i + 1)))
        const spent = Date.now() - t0
        for (let i = 0; i < 30; ++i) {
            answerOpen(core, w)
            wait(100)
        }
        const after = core.calls.slice(before)
        const reads = after.filter(c => c.name === "inbox.list").length
        console.log("decision 13: 500 dismissed events (emitted in " + spent + " ms) gave " + reads
                    + " inbox.list reads in the 3 s after (pages " + after.filter(isPage).length + ", counts "
                    + after.filter(isCount).length + ", watch " + after.filter(isWatch).length + ")")
        verify(reads >= 1 && reads < 50, "a few reads, not one an event: " + reads)
    }

    function test_watch_line_words() { // spec: CORE-179, APP-156, ARCH-060
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")], holdWatch: true})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        const wl = panel.watchLine
        verify(wl !== null)
        compare(wl.text, "", "empty before the first answer")
        let reads = openWatch(core)
        compare(reads.length, 1, "one read when the Inbox is shown")
        compare(reads[0].args, {state: "new", limit: 1})

        core.respond(reads[0].id, Shapes.inboxListPage([entry(1, "a.png")], null, {state: "on", folder: folder}))
        compare(wl.text, "Watching " + folder)
        const shownFolder = find(wl, "inboxWatchFolder")
        compare(shownFolder.text, folder)
        compare(shownFolder.elide, Text.ElideMiddle)
        compare(shownFolder.textFormat, Text.PlainText)
        compare(wl.tip, folder, "whole in the tooltip")
        compare(wl.Accessible.name, "Watching " + folder)
        compare(wl.Accessible.description, folder)

        core.emit("inbox", "event", Shapes.watchingEvent("seeding"))
        reads = openWatch(core)
        compare(reads.length, 1)
        core.respond(reads[0].id, Shapes.inboxListPage([], null, {state: "seeding", folder: folder}))
        compare(wl.text, "Starting…")

        core.emit("inbox", "event", Shapes.watchingEvent("off"))
        core.respond(openWatch(core)[0].id, Shapes.inboxListPage([], null, {state: "off"}))
        compare(wl.text, "Not watching: ComfyUI isn't set up")

        // A failed read says so; the core's words in the tooltip.
        core.emit("inbox", "event", Shapes.watchingEvent("on"))
        core.respond(openWatch(core)[0].id, Shapes.refusal("store.io", "The <b>disk</b> can't be read."))
        compare(wl.text, "The watch couldn't be read.")
        compare(wl.tip, "The <b>disk</b> can't be read.")

        // An answer asked under a connection that dropped since arrives late (the call wasn't
        // cancelled): it is dropped.
        core.emit("inbox", "event", Shapes.watchingEvent("on"))
        const late = openWatch(core)[0]
        core.applyState({connection: "reconnecting"})
        compare(wl.text, "", "nothing shown while not ready")
        verify(core.respond(late.id, Shapes.inboxListPage([], null, {state: "on", folder: "D:\\Late"})), "delivered")
        compare(wl.text, "", "the late answer is dropped")
        core.applyState({connection: "ready"})
        for (const c of openWatch(core))
            core.respond(c.id, Shapes.inboxListPage([], null, {state: "off"}))
        compare(wl.text, "Not watching: ComfyUI isn't set up")

        // When the connection is ready again: read again; the answer from before is dropped.
        core.emit("inbox", "event", Shapes.watchingEvent("on"))
        const old = openWatch(core)[0]
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready"})
        tryVerify(() => openWatch(core).length >= 1 && openWatch(core).some(c => c.id !== old.id), 2000, "read when ready")
        core.respond(old.id, Shapes.inboxListPage([], null, {state: "on", folder: "D:\\Old"}))
        verify(wl.text !== "Watching D:\\Old", "the older connection's answer is dropped")
        for (const c of openWatch(core))
            core.respond(c.id, Shapes.inboxListPage([], null, {state: "on", folder: folder}))
        compare(wl.text, "Watching " + folder)

        // Another workspace: empty, read again; the older workspace's answer is dropped.
        core.emit("inbox", "event", Shapes.watchingEvent("on"))
        const older = openWatch(core)[0]
        core.workspace = {id: "ws2", path: "D:/art/quay"}
        compare(wl.text, "", "empty for the new workspace")
        tryVerify(() => openWatch(core).some(c => c.id !== older.id), 2000, "read for the new workspace")
        core.respond(older.id, Shapes.inboxListPage([], null, {state: "on", folder: "D:\\Old"}))
        compare(wl.text, "", "dropped")
        for (const c of openWatch(core))
            core.respond(c.id, Shapes.inboxListPage([], null, {state: "seeding", folder: folder}))
        compare(wl.text, "Starting…")
    }

    function test_right_click_changes_nothing() { // spec: CORE-179, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        const t = panel.grid.itemAtIndex(1)
        mouseClick(t, t.width / 2, t.height / 3, Qt.RightButton)
        keyClick(Qt.Key_Menu)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        wait(100)
        compare(panel.grid.selectedRefs(), [iid(1)], "the selection stays")
        compare(panel.grid.currentIndex, 0)
        verify(!panel.assetMenu || !panel.assetMenu.visible, "no menu")

        // The current tile not selected: the menu keys still change nothing.
        keyClick(Qt.Key_Right, Qt.ControlModifier)
        compare(panel.grid.currentIndex, 1, "the current tile moved")
        compare(panel.grid.selectedRefs(), [iid(1)], "without selecting it")
        keyClick(Qt.Key_Menu)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        wait(100)
        compare(panel.grid.selectedRefs(), [iid(1)], "the selection stays")
        compare(panel.grid.currentIndex, 1)
        verify(!panel.assetMenu || !panel.assetMenu.visible, "no menu")
    }

    function test_closing_drops_answers() { // spec: CORE-179, APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")

        // Another workspace: closed, the keep's answer dropped.
        let d = openKeep(core, panel, w)
        mouseClick(d.keepButton)
        let keep = open(core, "inbox.keep")[0]
        core.workspace = {id: "ws2", path: "D:/art/quay"}
        tryVerify(() => !d.visible, 2000, "closed with the workspace")
        wait(20)
        let before = line(panel)
        core.respond(keep.id, Shapes.inboxKept(keptRef("sketchbook", "a", "a.png"), "a.png"))
        wait(20)
        compare(line(panel), before, "the answer is dropped, the line unchanged")
        showInbox(core, panel, w, 1)

        // Another source: closed; the types' late answer is dropped.
        panel.grid.selectRow(0, "only")
        focusGrid(panel)
        keyClick(Qt.Key_P)
        tryVerify(() => d.opened, 2000)
        panel.chooseSource("project:sketchbook")
        tryVerify(() => !d.visible, 2000, "closed with the source")
        answerOpen(core, w)
        verify(!d.visible)
        showInbox(core, panel, w, 1)

        // Another source with a keep out: its answer is dropped too.
        panel.grid.selectRow(0, "only")
        d = openKeep(core, panel, w)
        mouseClick(d.keepButton)
        keep = open(core, "inbox.keep")[0]
        panel.chooseSource("project:sketchbook")
        tryVerify(() => !d.visible, 2000, "closed with the source")
        before = line(panel)
        core.respond(keep.id, Shapes.inboxKept(keptRef("sketchbook", "a", "a.png"), "a.png"))
        wait(20)
        compare(line(panel), before, "the answer is dropped, the line unchanged")
        showInbox(core, panel, w, 1)

        // The connection lost: closed; every writing control off.
        panel.grid.selectRow(0, "only")
        d = openKeep(core, panel, w)
        mouseClick(d.keepButton)
        keep = open(core, "inbox.keep")[0]
        core.applyState({connection: "reconnecting"})
        tryVerify(() => !d.visible, 2000, "closed with the connection")
        verify(!find(panel.inboxBar, "inboxKeep").enabled)
        verify(!find(panel.inboxBar, "inboxDismiss").enabled)
        verify(!d.keepButton.enabled)
        before = line(panel)
        core.respond(keep.id, Shapes.inboxKept(keptRef("sketchbook", "a", "a.png"), "a.png"))
        wait(20)
        compare(line(panel), before, "the answer is dropped, the line unchanged")
        core.applyState({connection: "ready"})
        tryVerify(() => find(panel.inboxBar, "inboxKeep").enabled, 2000)
        verify(find(panel.inboxBar, "inboxDismiss").enabled)
    }

    function test_typing_in_the_dialog_sends_nothing() { // spec: APP-143, P4c-R16
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        const d = openKeep(core, panel, w)
        tryVerify(() => d.nameField.activeFocus, 2000, "the name field has the keyboard")
        d.nameField.text = ""
        keyClick("p")
        keyClick("x")
        keyClick("P", Qt.ShiftModifier)
        keyClick("X", Qt.ShiftModifier)
        compare(d.nameField.text, "pxPX", "the letters reach the field")
        compare(callsOf(core, "inbox.dismiss").length, 0, "no dismiss")
        compare(callsOf(core, "inbox.keep").length, 0, "no keep")
        verify(d.opened)
        d.close()
    }

    function test_hostile_text_is_plain() { // spec: ARCH-060, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const hostile = "<b>Bold</b>\u202Egnp.exe" + "y".repeat(4000) + ".png"
        const w = world({list: [entry(1, hostile)],
                         projects: [{project: "sketchbook", name: "<i>Sketch</i>\u202Ebook", status: "active", assets: 1}],
                         assets: [Shapes.assetSummary("sketchbook", "b", {type: "<u>odd</u>\u202Etype"})]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)

        // The tile's tooltip.
        panel.grid.hoveredIndex = 0
        tryVerify(() => panel.grid.tooltip.text !== "", 2000)
        const tip = panel.grid.tooltip.text
        verify(tip.indexOf("<b>Bold</b>") === 0, "as written: " + tip.slice(0, 20))
        verify(tip.indexOf("\u202E") < 0, "no direction override")
        verify(tip.length < 400, "cut: " + tip.length)
        panel.grid.hoveredIndex = -1

        // The dialog's prefill and its lists.
        panel.grid.selectRow(0, "only")
        const d = openKeep(core, panel, w)
        verify(/^[a-z][a-z0-9_]{0,62}$/.test(d.assetId), d.assetId)
        // The item's file name: plain, one line, elided in the middle, whole in its tooltip.
        const itemLine = find(d.contentItem, "saveItemName")
        compare(itemLine.textFormat, Text.PlainText)
        compare(itemLine.elide, Text.ElideMiddle)
        compare(itemLine.maximumLineCount, 1)
        verify(itemLine.text.indexOf("<b>Bold</b>") === 0, itemLine.text.slice(0, 20))
        verify(itemLine.text.indexOf("\u202E") < 0, "no direction override")
        verify(itemLine.text.length > 4000, "whole: " + itemLine.text.length)
        compare(d.itemTip.text, itemLine.text, "whole in the tooltip")
        compare(itemLine.Accessible.description, itemLine.text, "whole in the accessible description")
        compare(d.projectBox.displayText.indexOf("\u202E"), -1)
        verify(d.projectBox.displayText.indexOf("<i>Sketch</i>") === 0)
        compare(d.projectBox.contentItem.textFormat, Text.PlainText)
        verify(d.typeBox.model[0].indexOf("\u202E") < 0, "the type shown plain")

        // The message line: the core's words with markup, a newline and an override.
        mouseClick(d.keepButton)
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxKept("<i>ref</i>\n\u202E" + "z".repeat(3000), hostile))
        tryVerify(() => !d.visible, 2000)
        const said = line(panel)
        verify(said.indexOf("Kept as <i>ref</i>") === 0, said.slice(0, 30))
        verify(said.indexOf("\n") < 0 && said.indexOf("\u202E") < 0, "one line, no override")
        verify(said.length < 600, "cut: " + said.length)
        const message = find(panel.sources, "sourceMessage")
        compare(message.textFormat, Text.PlainText)
    }

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), refused(2, "big.mov", "too_large")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        panel.grid.selectRow(0, "only")
        compare(walk.report(panel, stackButtons), [])
        const bar = panel.inboxBar
        const choice = find(bar, "inboxStateChoice")
        // As the accessibility layer exposes it: one combo box, named with the state chosen.
        compare(LilShim.accessibleOf(choice).role, Accessible.ComboBox)
        compare(LilShim.accessibleOf(choice).name, "Show: New")
        for (const name of ["inboxStateChoice", "inboxKeep", "inboxDismiss"]) {
            const item = find(bar, name)
            verify(item.activeFocusOnTab || item.focusPolicy & Qt.TabFocus, name + " takes the keyboard")
            verify(item.Accessible.name !== "", name + " is named")
        }
        compare(LilShim.accessibleOf(panel.watchLine).role, Accessible.StaticText)
        compare(LilShim.accessibleOf(panel.watchLine).name, "Watching " + folder)

        // The dialog open.
        const d = openKeep(core, panel, w)
        compare(walk.report(d.contentItem), [])
        verify(walk.interactiveCount(d.contentItem) >= 4, "the walk saw the fields: " + walk.interactiveCount(d.contentItem))
        // Keep from the keyboard: Return in the name field.
        tryVerify(() => d.nameField.activeFocus, 2000)
        keyClick(Qt.Key_Return)
        compare(open(core, "inbox.keep").length, 1, "Return keeps")
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxUnknown())
        compare(walk.report(d.contentItem), [], "with the refusal shown")
        d.close()
        tryVerify(() => !d.visible, 2000)
        compare(walk.report(panel, stackButtons), [])
    }

    // ---- the dialog's choices, and the keys on the Inbox ----------------------------------------

    // P with the reads still out: the dialog opens, its reads unanswered.
    function pressKeep(core, panel) {
        focusGrid(panel)
        keyClick(Qt.Key_P)
        tryVerify(() => panel.keepDialog && panel.keepDialog.opened, 2000, "the dialog opens")
        return panel.keepDialog
    }

    function test_the_panel_owns_the_dialog() { // spec: APP-010, CORE-179
        const core = makeCore()
        Thumbs.core = core
        const host = createTemporaryObject(loaderHostComponent, tc, {core: core})
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        const w = world({list: [entry(1, "a.png")]})
        const prompts = OpenPrompts.count
        const made = () => {
            const panel = host.loader.item
            panel.selection = selectionComponent.createObject(host)
            panel.shell = shellComponent.createObject(host)
            start(core, panel, w)
            showInbox(core, panel, w, 1)
            panel.grid.selectRow(0, "only")
            return panel
        }

        // Closed: the dialog goes with its panel.
        let panel = made()
        let d = openKeep(core, panel, w)
        d.close()
        tryVerify(() => !d.visible, 2000)
        heldDialog = d
        d = null
        panel = null
        host.loader.active = false
        tryVerify(() => heldDialog === null, 2000, "no dialog left after its panel")

        // Open: gone with the panel, and nothing modal stays.
        host.loader.active = true
        panel = made()
        d = openKeep(core, panel, w)
        compare(OpenPrompts.count, prompts + 1, "held while open")
        heldDialog = d
        d = null
        panel = null
        host.loader.active = false
        tryVerify(() => heldDialog === null, 2000, "the open dialog goes with its panel")
        compare(OpenPrompts.count, prompts, "released")
        compare(host.overlay.children.filter(c => c.visible).length, 0, "nothing modal stays")
    }

    function test_a_list_landing_shows_and_sends_one_choice() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")

        // The projects land; a keep in that very turn sends what is shown.
        let d = pressKeep(core, panel)
        const types = open(core, "assets.query")[0]
        core.respond(types.id, core.assetsQueryAnswer(types.args, w.assets))
        compare(d.chosenType, "image")
        const projects = open(core, "projects.list")[0]
        core.respond(projects.id, Shapes.projectsList([{project: "aaa", name: "Aaa", status: "active", assets: 0},
                                                       {project: "sketchbook", name: "Sketchbook", status: "active", assets: 2}]))
        compare(d.projectBox.displayText, "Sketchbook", "shown in the same turn")
        compare(d.chosenProject, "sketchbook")
        d.keep()
        compare(open(core, "inbox.keep")[0].args.project, "sketchbook", "sent as shown")
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxKept(keptRef("sketchbook", "a", "a.png"), "a.png"))
        tryVerify(() => !d.visible, 2000)

        // The types land; a keep in that very turn sends what is shown.
        d = pressKeep(core, panel)
        core.respond(open(core, "projects.list")[0].id, Shapes.projectsList(w.projects))
        compare(d.chosenProject, "sketchbook")
        const t2 = open(core, "assets.query")[0]
        core.respond(t2.id, core.assetsQueryAnswer(t2.args, [Shapes.assetSummary("harbor", "x", {type: "prompt_brief"}),
                                                             Shapes.assetSummary("sketchbook", "y", {type: "image"})]))
        compare(d.typeBox.displayText, "image", "shown in the same turn")
        compare(d.chosenType, "image")
        d.keep()
        compare(open(core, "inbox.keep")[0].args.type, "image", "sent as shown")
        core.respond(open(core, "inbox.keep")[0].id, Shapes.inboxKept(keptRef("sketchbook", "a", "a.png"), "a.png"))
        tryVerify(() => !d.visible, 2000)

        // A list landing after a choice by hand keeps that choice while it is listed.
        d = pressKeep(core, panel)
        const harbor = d.projects.findIndex(p => p.project === "harbor")
        verify(harbor >= 0)
        d.projectBox.currentIndex = harbor
        d.projectBox.activated(harbor)
        compare(d.chosenProject, "harbor")
        d.typeBox.currentIndex = d.types.length
        d.typeBox.activated(d.types.length)
        verify(d.otherChosen)
        core.respond(open(core, "projects.list")[0].id,
                     Shapes.projectsList([{project: "aaa", name: "Aaa", status: "active", assets: 0}].concat(w.projects)))
        compare(d.chosenProject, "harbor", "the hand's project stays")
        compare(d.projectBox.displayText, "Harbor")
        const t3 = open(core, "assets.query")[0]
        core.respond(t3.id, core.assetsQueryAnswer(t3.args, w.assets))
        verify(d.otherChosen, "the hand's type stays")
        compare(d.typeBox.displayText, "Other…")
        d.close()
        tryVerify(() => !d.visible, 2000)
        d = pressKeep(core, panel)
        const t4 = open(core, "assets.query")[0]
        core.respond(t4.id, core.assetsQueryAnswer(t4.args, w.assets))
        const brief = d.types.indexOf("prompt_brief")
        d.typeBox.currentIndex = brief
        d.typeBox.activated(brief)
        compare(d.chosenType, "prompt_brief")
        d.types = ["video"].concat(d.types)
        compare(d.chosenType, "prompt_brief", "the hand's type stays when listed")
        compare(d.typeBox.displayText, "prompt_brief")
        d.close()
    }

    function test_no_device_names() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        // lil-schema paths.rs `is_reserved`: con, prn, aux, nul, com1-com9, lpt1-lpt9.
        compare(panel.suggestedAssetId("NUL_.png"), "nul_item")
        compare(panel.suggestedAssetId("Com1 .png"), "com1_item")
        compare(panel.suggestedAssetId("aux!.png"), "aux_item")
        compare(panel.suggestedAssetId("LPT9-.png"), "lpt9_item")
        compare(panel.suggestedAssetId("prn.png"), "prn_item")
        compare(panel.suggestedAssetId("console.png"), "console", "only the names themselves")
        compare(panel.suggestedAssetId("com10.png"), "com10")

        const w = world({list: [entry(1, "NUL_.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        const d = openKeep(core, panel, w)
        compare(d.assetId, "nul_item")
        verify(d.keepButton.enabled)
        const problem = find(d.contentItem, "saveAssetNameProblem")
        for (const typed of ["con", "nul", "com1", "lpt9"]) {
            d.nameField.text = typed
            compare(problem.text, "A name can't be one Windows keeps for a device (con, prn, aux, nul, com1 to com9, lpt1 to lpt9).", typed)
            verify(!d.keepButton.enabled, typed)
        }
        d.nameField.text = "con_x"
        compare(problem.text, "")
        verify(d.keepButton.enabled)
        d.close()
    }

    function test_keep_takes_the_current_item() { // spec: CORE-179, APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "first.png"), entry(2, "second.png"), entry(3, "third.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 3)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(2, "range")
        compare(panel.grid.selectedRefs(), [iid(1), iid(2), iid(3)])
        compare(panel.grid.currentRef, iid(3), "row 2 current")
        keyClick(Qt.Key_P)
        tryVerify(() => panel.keepDialog && panel.keepDialog.opened, 2000)
        const d = panel.keepDialog
        answerOpen(core, w)
        compare(d.assetId, "third")
        tryVerify(() => d.keepButton.enabled, 2000)
        mouseClick(d.keepButton)
        compare(open(core, "inbox.keep")[0].args.import_id, iid(3))
        d.close()
    }

    function test_every_other_key_does_nothing_on_the_inbox() { // spec: APP-143, CORE-179, P4c-R16
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        const keys = [Qt.Key_U, Qt.Key_0, Qt.Key_1, Qt.Key_2, Qt.Key_3, Qt.Key_4, Qt.Key_5, Qt.Key_6, Qt.Key_7,
                      Qt.Key_8, Qt.Key_9, Qt.Key_B, Qt.Key_E, Qt.Key_C, Qt.Key_N, Qt.Key_G]
        for (const k of keys)
            keyClick(k)
        keyClick(Qt.Key_U, Qt.ShiftModifier)
        keyClick(Qt.Key_Menu)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        wait(50)
        compare(callsOf(core, "inbox.dismiss").length, 0, "nothing dismissed")
        compare(callsOf(core, "inbox.keep").length, 0, "nothing kept")
        verify(!panel.keepDialog || !panel.keepDialog.visible, "no dialog")
        verify(!panel.assetMenu || !panel.assetMenu.visible, "no menu")
        compare(panel.shell.opened.length, 0, "nothing opened")
        compare(line(panel), "", "nothing said")
    }

    function test_the_watch_is_read_again_on_resync_and_snapshot() { // spec: CORE-179, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        answerOpen(core, w)
        tryVerify(() => panel.watchLine.text === "Watching " + folder, 2000)
        for (const kind of ["resync_required", "snapshot"]) {
            const before = watchReads(core)
            w.watch = kind === "snapshot" ? {state: "off"} : {state: "seeding", folder: folder}
            core.emit("inbox", kind, kind === "snapshot" ? {} : null)
            tryVerify(() => watchReads(core) > before, 2000, kind + ": the watch is read again")
            answerOpen(core, w)
            tryVerify(() => panel.watchLine.text === (kind === "snapshot" ? "Not watching: ComfyUI isn't set up" : "Starting…"),
                      2000, kind)
        }
    }

    function test_the_state_takes_only_its_three_values() { // spec: CORE-179, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        const choice = () => find(panel.inboxBar, "inboxStateChoice")
        panel.setFilters({state: "bogus"})
        compare(panel.filters, {state: "new"}, "bogus changes nothing")
        compare(choice().displayText, "New")
        panel.setFilters({state: "kept"})
        compare(panel.filters, {state: "kept"})
        panel.setFilters({state: "bogus"})
        compare(panel.filters, {state: "kept"}, "bogus changes nothing")
        panel.setFilters({state: "kept", status: "approved"})
        compare(panel.filters, {state: "kept"}, "no other filter")
        panel.setFilter({field: "state", value: "bogus"}, false)
        compare(panel.filters, {state: "kept"})
        tryVerify(() => {
            answerOpen(core, w)
            return panel.assets.loaded
        }, 2000)
        verify(!core.calls.some(c => c.name === "inbox.list" && c.args.state === "bogus"), "never asked")

        // A state restored from browser.json.
        const dir = TestFiles.newDir("inbox-bogus-state")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, last_source: "inbox",
                                                                      sources: {inbox: {filters: {state: "bogus"}}}})))
        const core2 = makeCore()
        const panel2 = makePanel(core2, dir)
        compare(panel2.source, "inbox")
        compare(panel2.filters, {state: "new"}, "restored: new")
        tryVerify(() => panel2.inboxBar !== null, 2000)
        compare(find(panel2.inboxBar, "inboxStateChoice").displayText, "New")
        tryVerify(() => {
            answerOpen(core2, w)
            return panel2.assets.loaded
        }, 3000)
        verify(!core2.calls.some(c => c.name === "inbox.list" && c.args.state === "bogus"), "never asked")
    }

    function test_no_project_says_so() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        w.projects = []
        const d = openKeep(core, panel, w)
        const said = find(d.contentItem, "saveProjectProblem")
        compare(d.chosenProject, "")
        verify(said.visible)
        compare(said.text, "This workspace has no project to save to.")
        compare(said.textFormat, Text.PlainText)
        verify(!d.keepButton.enabled)
        compare(walk.report(d.contentItem), [])
        d.close()
        tryVerify(() => !d.visible, 2000)
        w.projects = world().projects
        const d2 = openKeep(core, panel, w)
        verify(!said.visible, "gone with a project")
        verify(d2.keepButton.enabled)
        d2.close()
    }

    function test_the_key_hint_on_the_inbox() { // spec: APP-143, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        const hint = panel.toolbar.viewKeyHint
        compare(hint.text, "G grid · E large · C compare · N narrow down")
        showInbox(core, panel, w, 1)
        compare(hint.text, "P keep · X dismiss")
        compare(LilShim.accessibleOf(hint).name, "Inbox keys: P keep, X dismiss")
        panel.chooseSource("project:sketchbook")
        compare(hint.text, "G grid · E large · C compare · N narrow down")
    }

    // ---- the dialog's window, an emptied list, an unchanged state -------------------------------

    function test_the_dialog_opens_in_the_panels_window() { // spec: APP-010, ARCH-116
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        const first = panel.parent
        const d = openKeep(core, panel, w)
        compare(d.parent, first, "made in the first window")
        d.close()
        tryVerify(() => !d.visible, 2000)
        const prompts = OpenPrompts.count

        // The panel floats: the same item, in a window of its own.
        const float = createTemporaryObject(floatComponent, tc)
        panel.parent = float.contentItem
        float.requestActivate()
        tryVerify(() => float.active, 5000, "the float is active")
        focusGrid(panel)
        keyClick(Qt.Key_P)
        tryVerify(() => d.opened, 2000, "P opens it")
        compare(d.parent, float.contentItem, "over the float")
        tryVerify(() => d.nameField.activeFocus, 2000, "it has the keyboard")
        compare(OpenPrompts.count, prompts + 1)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !d.visible, 2000, "Escape in the float closes it")
        compare(OpenPrompts.count, prompts, "released")
    }

    function test_a_list_emptied_after_a_choice_prints_nothing() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        const d = openKeep(core, panel, w)
        failOnWarning(/SaveToProjectDialog/)
        const harbor = d.projects.findIndex(p => p.project === "harbor")
        d.projectBox.currentIndex = harbor
        d.projectBox.activated(harbor)
        compare(d.chosenProject, "harbor")
        const h = {project: "harbor", name: "Harbor", status: "active", assets: 1}
        d.projects = [{project: "aaa", name: "Aaa", status: "active", assets: 0}, h, h]
        compare(d.chosenProject, "harbor")
        d.projects = []
        compare(d.chosenProject, "")
        compare(d.projectIndex, -1)
        verify(find(d.contentItem, "saveProjectProblem").visible, "the no-project line")
        verify(!d.keepButton.enabled, "Keep off")
        // The types likewise: a hand's type, then none.
        const brief = d.types.indexOf("prompt_brief")
        d.typeBox.currentIndex = brief
        d.typeBox.activated(brief)
        d.types = ["image", "prompt_brief"]
        d.types = []
        verify(d.otherChosen, "Other… with no type")
        compare(d.chosenType, "")
        d.close()
    }

    function test_an_unchanged_state_reads_nothing() { // spec: APP-157, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png")]})
        start(core, panel, w)

        // On an asset source an unchanged setFilters reads nothing.
        const queries = callsOf(core, "assets.query").length
        panel.setFilters(JSON.parse(JSON.stringify(panel.filters)))
        wait(50)
        answerOpen(core, w)
        compare(callsOf(core, "assets.query").length, queries, "an asset source: no read")

        // On the Inbox neither, and the current tile stays.
        showInbox(core, panel, w, 2)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        const lists = pageReads(core)
        panel.setFilters({state: "new"})
        panel.setFilters({})
        panel.setFilters({state: "bogus"})
        panel.setInboxState("new")
        wait(50)
        answerOpen(core, w)
        compare(pageReads(core), lists, "the Inbox: no read")
        compare(panel.grid.currentRef, iid(2), "the current tile stays")
    }

    // ---- late and lost answers ------------------------------------------------------------------

    function test_a_keep_answer_is_never_lost() { // spec: APP-010, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "first.png"), entry(2, "second.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        const r1 = keptRef("sketchbook", "first", "first.png")

        // Keep, Cancel, P on another item, then the first answer: said, named; the dialog left alone.
        panel.grid.selectRow(0, "only")
        let d = openKeep(core, panel, w)
        mouseClick(d.keepButton)
        const k1 = open(core, "inbox.keep")[0]
        mouseClick(d.cancelButton)
        tryVerify(() => !d.visible, 2000)
        panel.grid.selectRow(1, "only")
        d = openKeep(core, panel, w)
        compare(d.assetId, "second")
        core.respond(k1.id, Shapes.inboxKept(r1, "first.png"))
        compare(line(panel), "Kept first.png as " + r1 + ".")
        verify(d.opened, "the dialog for the other item stays")
        verify(!d.busy)
        compare(d.errorText, "")

        // The same with a refusal.
        mouseClick(d.keepButton)
        const k2 = open(core, "inbox.keep")[0]
        mouseClick(d.cancelButton)
        tryVerify(() => !d.visible, 2000)
        panel.grid.selectRow(0, "only")
        d = openKeep(core, panel, w)
        compare(d.assetId, "first")
        core.respond(k2.id, Shapes.refusal("store.io", "The disk is full."))
        compare(line(panel), "second.png wasn't kept: The disk is full.")
        verify(d.opened)
        verify(!d.busy)
        compare(d.errorText, "", "no error from the other keep")

        // Keep, then keepInboxItem for another item while busy, then the first answer fails.
        mouseClick(d.keepButton)
        verify(d.busy)
        const k3 = open(core, "inbox.keep")[0]
        compare(k3.args.import_id, iid(1))
        panel.keepInboxItem({import_id: iid(2)}, false)
        tryVerify(() => d.opened && d.assetId === "second", 2000, "the dialog is for the other item")
        verify(!d.busy)
        core.respond(k3.id, Shapes.refusal("store.io", "The disk is full."))
        compare(line(panel), "first.png wasn't kept: The disk is full.")
        verify(!d.busy)
        compare(d.errorText, "")
        // And an "already kept" answer of an earlier keep.
        mouseClick(d.keepButton)
        const k4 = open(core, "inbox.keep")[0]
        panel.keepInboxItem({import_id: iid(1)}, false)
        tryVerify(() => d.opened && d.assetId === "first", 2000)
        core.respond(k4.id, Shapes.inboxAlreadyKept(r1))
        compare(line(panel), "Already kept as " + r1 + ".")
        verify(d.opened && !d.busy)
        d.close()
    }

    // PDF-R23: a keep with no answer after the slow-call wait says so in the dialog; "Hide" closes
    // it, the keep goes on, and its answer is still said on the line.
    function test_a_slow_keep_can_be_hidden() { // spec: APP-010, CORE-179, APP-034
        const core = makeCore()
        const panel = makePanel(core)
        panel.slowWaitMs = 2000
        const w = world({list: [entry(1, "first.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        panel.grid.selectRow(0, "only")
        const d = openKeep(core, panel, w)
        mouseClick(d.keepButton)
        // Before anything runs the event loop: the timer can't have fired.
        verify(!d.slowLine.visible, "no line before the slow-call wait")
        const k = open(core, "inbox.keep")[0]
        tryVerify(() => d.slowLine.visible, 5000)
        compare(d.slowLine.text, "This is taking longer than usual.")
        compare(d.slowLine.button.text, "Hide")
        verify(d.busy && !d.keepButton.enabled)

        // The line shows before the dialog is laid out again: a click sent before that misses.
        verify(waitForPolish(d.contentItem.Window.window), "laid out")
        mouseClick(d.slowLine.button)
        tryVerify(() => !d.visible, 2000, "Hide closes the dialog")
        compare(core.cancelled.indexOf(k.id), -1, "the keep goes on")
        const r = keptRef("sketchbook", "first", "first.png")
        core.respond(k.id, Shapes.inboxKept(r, "first.png"))
        compare(line(panel), "Kept first.png as " + r + ".")
    }

    // The way the real Core switches: not ready first, then ready with the other workspace.
    function switchWorkspace(core, id) {
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: id, path: "D:/art/" + id}})
    }

    // A dismiss whose connection closed may have run: its entries may not have been
    // dismissed, and only the rest, never sent, weren't.
    function test_a_dismiss_that_may_have_run_says_so() { // spec: CORE-179, APP-028
        const core = makeCore()
        const panel = makePanel(core)
        const list = []
        for (let i = 0; i < 1100; ++i)
            list.push(entry(i + 1, "out_" + i + ".png"))
        const w = world({list: list})
        start(core, panel, w)
        showInbox(core, panel, w, 1100)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1099, "range")
        keyClick(Qt.Key_X)
        const calls = open(core, "inbox.dismiss")
        compare(calls.length, 1)
        core.respond(calls[0].id, {status: "error", error: Shapes.unreachable("closed")})
        compare(open(core, "inbox.dismiss").length, 0, "the rest isn't sent")
        compare(line(panel), "500 entries may not have been dismissed: the connection closed while it was under way; it may have run."
                             + " 600 entries weren't dismissed: the core isn't connected, so nothing was sent.")
    }

    function test_the_count_survives_a_real_switch() { // spec: CORE-179, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const list = []
        for (let i = 0; i < 1100; ++i)
            list.push(entry(i + 1, "out_" + i + ".png"))
        const w = world({list: list})
        start(core, panel, w)
        showInbox(core, panel, w, 1100)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1099, "range")
        keyClick(Qt.Key_X)
        compare(open(core, "inbox.dismiss").length, 1)
        switchWorkspace(core, "ws2")
        tryCompare(panel.sources, "message", "600 entries weren't dismissed: the workspace changed, so nothing was sent.", 1000,
                   "said again once the new workspace is shown, as the workspace's change")
        wait(20)
        compare(line(panel), "600 entries weren't dismissed: the workspace changed, so nothing was sent.", "and it stays")
        // A reconnect to the same workspace afterwards doesn't say it again.
        panel.sources.message = ""
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready"})
        wait(20)
        compare(line(panel), "")
        // A later switch with nothing dropped says nothing: `ready` forgot the drop.
        switchWorkspace(core, "ws3")
        wait(50)
        compare(line(panel), "", "nothing said again in a third workspace")
    }

    function test_a_late_answer_after_a_drop_and_a_new_x() { // spec: CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const list = []
        for (let i = 0; i < 1100; ++i)
            list.push(entry(i + 1, "out_" + i + ".png"))
        const w = world({list: list})
        start(core, panel, w)
        showInbox(core, panel, w, 1100)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1099, "range")
        keyClick(Qt.Key_X)
        const old = open(core, "inbox.dismiss")[0]
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready"})
        focusGrid(panel)
        keyClick(Qt.Key_X)
        const now = open(core, "inbox.dismiss").filter(c => c.id !== old.id)
        compare(now.length, 1, "the new X's first call")
        core.respond(old.id, Shapes.inboxDismissed(old.args.import_ids))
        compare(open(core, "inbox.dismiss").length, 1, "exactly one call out")
        compare(open(core, "inbox.dismiss")[0].id, now[0].id)
    }

    function test_x_while_not_connected_and_with_nothing_selected() { // spec: CORE-179, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        focusGrid(panel)
        // Nothing selected: nothing sent, nothing said.
        panel.grid.setSelection([])
        compare(panel.grid.selectedRefs(), [])
        keyClick(Qt.Key_X)
        compare(callsOf(core, "inbox.dismiss").length, 0)
        compare(line(panel), "")
        // Not connected: nothing sent, and said.
        panel.grid.selectRow(0, "only")
        core.applyState({connection: "reconnecting"})
        focusGrid(panel)
        keyClick(Qt.Key_X)
        compare(callsOf(core, "inbox.dismiss").length, 0, "nothing sent")
        compare(line(panel), "Nothing was dismissed: the core isn't connected.")
    }

    function test_a_dismiss_carries_on() { // spec: CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const list = []
        for (let i = 0; i < 1100; ++i)
            list.push(entry(i + 1, "out_" + i + ".png"))
        const w = world({list: list})
        start(core, panel, w)
        showInbox(core, panel, w, 1100)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1099, "range")
        keyClick(Qt.Key_X)
        let out = open(core, "inbox.dismiss")
        compare(out.length, 1)
        // Another source: the next call goes all the same.
        panel.chooseSource("project:sketchbook")
        core.respond(out[0].id, Shapes.inboxDismissed(out[0].args.import_ids))
        out = open(core, "inbox.dismiss")
        compare(out.length, 1, "the second call, from another source")
        // The panel hidden: the last one goes too.
        panel.visible = false
        core.respond(out[0].id, Shapes.inboxDismissed(out[0].args.import_ids))
        out = open(core, "inbox.dismiss")
        compare(out.length, 1, "the third call, hidden")
        compare(out[0].args.import_ids.length, 100)
        core.respond(out[0].id, Shapes.inboxDismissed(out[0].args.import_ids))
        compare(callsOf(core, "inbox.dismiss").length, 3)
        verify(!panel.dismissing)
        panel.visible = true
    }

    function test_x_reads_no_whole_row() { // spec: CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const list = []
        for (let i = 0; i < 300; ++i)
            list.push(entry(i + 1, "out_" + i + ".png", i === 5 ? {state: "kept", kept_as: "x"} : {}))
        const w = world({list: list, any: true})
        start(core, panel, w)
        showInbox(core, panel, w, 300)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(299, "range")
        // A reload (an event) forgets the grid's row maps.
        wait(1100)
        const pages = pageReads(core)
        core.emit("inbox", "event", Shapes.inboxEvent("new", iid(999)))
        tryVerify(() => {
            answerOpen(core, w)
            return pageReads(core) > pages && panel.assets.loaded
        }, 4000, "read again")
        tryVerify(() => Object.keys(panel.grid._maps).length === 0, 2000, "the maps are cold")
        keyClick(Qt.Key_X)
        const sent = open(core, "inbox.dismiss")[0].args.import_ids
        compare(sent.length, 299, "the new ones")
        verify(sent.indexOf(iid(6)) < 0, "not the kept one")
        compare(Object.keys(panel.grid._maps).length, 0, "no whole row read")
    }

    function test_the_watch_line_is_empty_while_not_ready() { // spec: CORE-179, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 1)
        answerOpen(core, w)
        const wl = panel.watchLine
        tryVerify(() => wl.text === "Watching " + folder, 2000)
        core.applyState({connection: "reconnecting"})
        compare(wl.text, "", "nothing while not ready")
        compare(wl.tip, "")
        const reads = watchReads(core)
        core.applyState({connection: "ready"})
        compare(watchReads(core), reads + 1, "read again when ready")
        answerOpen(core, w)
        compare(wl.text, "Watching " + folder)
    }

    function test_quick_look_on_the_inbox_writes_nothing() { // spec: APP-143, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const w = world({list: [entry(1, "a.png"), entry(2, "b.png")]})
        start(core, panel, w)
        showInbox(core, panel, w, 2)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        const before = core.calls.length
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open, "quick look shows while Space is held")
        compare(panel.quickLookRef, iid(2))
        wait(50)
        answerOpen(core, w)
        keyRelease(Qt.Key_Space)
        verify(!panel.quickLook.open)
        const reads = /^(inbox\.list|projects\.list|collections\.list|assets\.query|asset\.get|app\/thumbs\.request)$/
        compare(core.calls.slice(before).filter(c => !reads.test(c.name)).map(c => c.name), [], "no write")
    }

    function test_a_document_defaults_to_its_type() { // spec: APP-010
        const core = makeCore()
        const panel = makePanel(core)
        // As the core gives them (lil-schema display.rs `media_kind_of`): a .lildoc has no media
        // kind of its own (other), a PDF is a document.
        const w = world({list: [entry(1, "notes.LilDoc", {media_kind: "other"}),
                                entry(2, "brief.pdf", {media_kind: "document"}),
                                entry(3, "readme.txt", {media_kind: "text"})],
                         assets: [Shapes.assetSummary("harbor", "brief_a", {type: "prompt_brief"}),
                                  Shapes.assetSummary("sketchbook", "d", {type: "document"})]})
        start(core, panel, w)
        showInbox(core, panel, w, 3)
        // A .lildoc (case ignored): type document, listed.
        panel.grid.selectRow(0, "only")
        let d = openKeep(core, panel, w)
        tryVerify(() => d.chosenType === "document", 2000, "a LILITH document's type")
        d.close()
        tryVerify(() => !d.visible, 2000)
        // A PDF: not document; the first listed.
        panel.grid.selectRow(1, "only")
        d = openKeep(core, panel, w)
        compare(d.chosenType, d.types[0])
        compare(d.chosenType, "prompt_brief")
        d.close()
        tryVerify(() => !d.visible, 2000)
        // Text has no type of its own: the first listed.
        panel.grid.selectRow(2, "only")
        d = openKeep(core, panel, w)
        compare(d.chosenType, "prompt_brief")
        verify(d.types.indexOf("text") < 0)
        d.close()
        tryVerify(() => !d.visible, 2000)

        // A .lildoc where no project lists the type: the first listed.
        w.assets = [Shapes.assetSummary("harbor", "brief_a", {type: "prompt_brief"})]
        panel.grid.selectRow(0, "only")
        d = openKeep(core, panel, w)
        compare(d.chosenType, "prompt_brief", "not offered when unlisted")
        verify(d.types.indexOf("document") < 0)
        d.close()
    }
}
