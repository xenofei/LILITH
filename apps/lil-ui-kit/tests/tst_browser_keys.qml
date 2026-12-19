// The Asset browser's culling keys and its context menu (APP-143, CORE-152, CORE-155, CORE-157,
// CORE-170, APP-156; P4c-R8, P4c-R16; Appendix H "Organising tools"; Appendix J "Shortcut map"):
// P, X and U on the open stack's current take, Shift+P and Shift+X moving on; 1 to 5 and 0, and
// 6 to 9, on the selected assets, one call each, through one queue of at most 8 unanswered calls;
// one summary line for a batch with failures; B and the quick collection; E, C and N opening
// Review; nothing while text is typed; the Inbox taking none of them; the menu (Open in Review,
// Add to collection, Copy, Copy reference, Deprecate or its undo, Move to trash) by state; Copy,
// Copy reference and a mouse drag on a tile or a take (APP-068 to APP-070); names and the core's
// words as plain text; the Inspector's rows after a batch; and the accessibility walk. The panel runs in a window of its own at the shell's 1280 x 800, on FakeCore and the
// core's own shapes (CoreShapes.js).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "BrowserKeys"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string c1: "11111111-2222-4333-8444-555555555555"
    readonly property string s1: "11111111-2222-4333-8444-666666666666"
    readonly property string noTake: "A flag goes on a take: press Return on a tile with a round waiting to see its takes."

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

    // The shell as the panel uses it: `openPanelOn`, recorded.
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
                stateWriteMs: 60000
            }
        }
    }

    A11yWalk { id: walk }

    SignalSpy {
        id: selectionSpy
        signalName: "selectionChanged"
    }

    SignalSpy {
        id: actedSpy
        signalName: "userActed"
    }

    SignalSpy {
        id: menuSpy
        signalName: "menuRequested"
    }

    function cleanup() {
        Thumbs.core = null
        Exports.dir = ""
        selectionSpy.target = null
        actedSpy.target = null
        menuSpy.target = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function makeCore(over) {
        return fakeComponent.createObject(tc, over || {})
    }

    // The panel in its window, active, with a Selection and a shell.
    function makePanel(core) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = shellComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window is active")
        return host.panel
    }

    function ref(id) {
        return ws + "p/" + id
    }

    function plain(n) {
        const list = []
        for (let i = 0; i < n; ++i)
            list.push(Shapes.assetSummary("p", "a" + String(i).padStart(4, "0")))
        return list
    }

    // The calls of `name` still open (neither answered nor cancelled).
    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function callsOf(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    // The calls that write or open something: what no key may send while text is typed.
    function writes(core) {
        return core.calls.filter(c => ["asset.mark", "asset.deprecate", "asset.trash", "collection.save"].indexOf(c.name) >= 0)
    }

    function answerQueries(core, all) {
        for (const c of open(core, "assets.query"))
            core.respond(c.id, core.assetsQueryAnswer(c.args, all))
    }

    function answerLists(core, collections) {
        for (const c of open(core, "projects.list"))
            core.respond(c.id, Shapes.projectsList([{project: "p", name: "Pier", status: "active", assets: 5}]))
        for (const c of open(core, "collections.list"))
            core.respond(c.id, Shapes.collectionsList(collections || [Shapes.quickCollection(), Shapes.collection(c1, "Moodboard"),
                                                                     Shapes.savedSearch(s1, "Approved heroes", {status: ["approved"]})]))
        for (const c of open(core, "inbox.list").filter(c => c.args.limit === 500))
            core.respond(c.id, Shapes.inboxPage([]))
    }

    // The panel listing `all` (page after page); with `lists`, the source list's reads answered too.
    function loadPanel(core, panel, all, lists) {
        const top = panel.assets.index(-1, -1)
        tryVerify(() => {
            answerQueries(core, all)
            if (lists)
                answerLists(core, lists === true ? undefined : lists)
            if (panel.assets.loaded && panel.grid.count < all.length && panel.assets.canFetchMore(top))
                panel.assets.fetchMore(top)
            return panel.assets.loaded && panel.grid.count === all.length
                   && (!lists || panel.sources.collectionsRead)
        }, 20000, "the first page is listed")
    }

    // Answers every open `asset.mark` with `answer`, as they go out.
    function answerMarks(core, answer) {
        for (let n = 0; n < 10000 && open(core, "asset.mark").length > 0; ++n) {
            for (const c of open(core, "asset.mark"))
                core.respond(c.id, answer)
        }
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

    // Selects the rows `rows` (numbers) of the grid.
    function select(panel, rows) {
        panel.grid.selectRow(rows[0], "only")
        for (const r of rows.slice(1))
            panel.grid.selectRow(r, "toggle")
    }

    // `asset.get`'s answer for `id` with one open round (round 3) of `takes` takes, after rounds 1
    // and 2, signed off.
    function detailWithOpenRound(id, takes) {
        const base = Shapes.assetGetResult("p", id)
        const run = "r_20261201_0900"
        const files = []
        for (let t = 1; t <= takes; ++t)
            files.push({path: "candidates/" + run + "/take" + t + ".png", role: "candidate", sha256: "a".repeat(64),
                        take: t, primary: true})
        const runs = base.candidate_runs.slice(0, 2).concat([{run_id: run, path: "candidates/" + run + "/", status: "open",
                                                              created: "2026-12-01T09:00:00Z", target_version: "1.2.0",
                                                              files: files, selected: null, signed_off: null}])
        return Shapes.tool(Object.assign(base, {candidate_runs: runs}))
    }

    // The stack of `id` (at `row`) opened with Return and its takes read; with `keep`, `row` is
    // current already and the selection stays as it is.
    function openStack(core, panel, row, id, takes, keep) {
        focusGrid(panel)
        if (!keep)
            panel.grid.selectRow(row, "only")
        compare(panel.grid.currentIndex, row)
        keyClick(Qt.Key_Return)
        compare(panel.grid.expandedRef, ref(id))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the takes are read")
        core.respond(open(core, "asset.get")[0].id, detailWithOpenRound(id, takes))
        tryVerify(() => panel.takeStack.ready && panel.takeStack.currentTake === 1, 2000, "the takes show")
    }

    // The last call's arguments of `name`.
    function lastArgs(core, name) {
        const list = callsOf(core, name)
        return list.length > 0 ? list[list.length - 1].args : null
    }

    function line(panel) {
        return panel.sources.message
    }

    // The menu opened from the keyboard at the current tile.
    function menuAtCurrent(panel) {
        focusGrid(panel)
        keyClick(Qt.Key_Menu)
        tryVerify(() => panel.assetMenu && panel.assetMenu.opened, 2000, "the menu opens")
        return panel.assetMenu
    }

    function closeMenu(panel) {
        if (panel.assetMenu && panel.assetMenu.visible) {
            panel.assetMenu.close()
            tryVerify(() => !panel.assetMenu.visible, 2000)
        }
    }

    // The menu's entries' texts and whether each is enabled.
    function entries(menu) {
        const out = []
        for (let i = 0; i < menu.count; ++i) {
            const it = menu.itemAt(i)
            out.push(it.text + (it.enabled ? "" : " (off)"))
        }
        return out
    }

    // ---- tests --------------------------------------------------------------------------------

    function test_flag_keys_on_an_expanded_take() { // spec: APP-143, CORE-152, P4c-R8
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "hero", {runs_waiting: 1})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")

        // No stack open: nothing is sent, and the line says where a flag goes.
        keyClick(Qt.Key_P)
        compare(callsOf(core, "asset.mark").length, 0, "no flag without a take")
        compare(line(panel), noTake)
        compare(find(panel.sources, "sourceMessage").text, noTake)

        // The stack open but its takes not read yet (not ready): the same.
        keyClick(Qt.Key_Return)
        compare(panel.grid.expandedRef, ref("hero"))
        verify(panel.takeStack.open && !panel.takeStack.ready, "open, not ready")
        panel.sources.message = ""
        keyClick(Qt.Key_P)
        compare(callsOf(core, "asset.mark").length, 0, "not ready, no flag")
        compare(line(panel), noTake)

        // The stack open on the hero's round: P, X and U on its current take.
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the takes are read")
        core.respond(open(core, "asset.get")[0].id, detailWithOpenRound("hero", 3))
        tryVerify(() => panel.takeStack.ready && panel.takeStack.currentTake === 1, 2000, "the takes show")
        keyClick(Qt.Key_P)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "hero", run_id: "r_20261201_0900", take: 1,
                                               flag: "pick", review_view: "grid"})
        // One call per asset at a time: each answered before the next key.
        answerMarks(core, Shapes.markResult(0, null, {run_id: "r_20261201_0900", take: 1, flag: "pick", rating: 0}))
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_X)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "hero", run_id: "r_20261201_0900", take: 2,
                                               flag: "reject", review_view: "grid"})
        answerMarks(core, Shapes.markResult(0, null, {run_id: "r_20261201_0900", take: 2, flag: "reject", rating: 0}))
        keyClick(Qt.Key_U)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "hero", run_id: "r_20261201_0900", take: 2,
                                               flag: null, review_view: "grid"})
        compare(callsOf(core, "asset.mark").length, 3, "one call a key")
        compare(panel.takeStack.currentTake, 2, "a plain flag stays on its take")
        // G: the browser is the grid already; the stack stays open.
        keyClick(Qt.Key_G)
        verify(panel.takeStack.open, "G leaves the stack open")
        compare(panel.grid.expandedRef, ref("hero"))

        // A refusal shows the core's words (one asset: the same line as for several).
        core.respond(open(core, "asset.mark")[0].id, Shapes.runClosed())
        compare(line(panel), "1 edit wasn't applied: This run is closed: its marks don't change after sign-off.")

        // P4c-R8: the stack shows only an open round's takes. Its round signed off since (only
        // sealed runs left), no take shows, so no flag goes out.
        const closed = Shapes.assetGetResult("p", "hero")
        panel.detail.reload()
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "read again")
        core.respond(open(core, "asset.get")[0].id, Shapes.tool(Object.assign(closed, {candidate_runs: closed.candidate_runs.slice(0, 2)})))
        tryVerify(() => panel.takeStack.round === 0, 2000, "no open round")
        const before = callsOf(core, "asset.mark").length
        keyClick(Qt.Key_P)
        compare(callsOf(core, "asset.mark").length, before, "no take, no flag")
        compare(line(panel), noTake)
    }

    function test_rating_and_label_keys_on_the_selection() { // spec: APP-143, CORE-152
        const core = makeCore()
        const all = plain(3).concat([Shapes.assetSummary("p", "hero", {runs_waiting: 1})])
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)

        // Nothing selected: nothing sent.
        panel.grid.clearSelection()
        keyClick(Qt.Key_3)
        compare(callsOf(core, "asset.mark").length, 0, "nothing selected, nothing sent")

        select(panel, [0, 2])
        const keys = [[Qt.Key_1, {rating: 1}], [Qt.Key_2, {rating: 2}], [Qt.Key_3, {rating: 3}], [Qt.Key_4, {rating: 4}],
                      [Qt.Key_5, {rating: 5}], [Qt.Key_0, {rating: 0}], [Qt.Key_6, {label: "red"}],
                      [Qt.Key_7, {label: "yellow"}], [Qt.Key_8, {label: "green"}], [Qt.Key_9, {label: "blue"}]]
        for (const [key, mark] of keys) {
            const from = core.calls.length
            keyClick(key)
            const sent = core.calls.slice(from).filter(c => c.name === "asset.mark")
            compare(sent.map(c => c.args), [Object.assign({project: "p", asset_id: "a0000"}, mark),
                                            Object.assign({project: "p", asset_id: "a0002"}, mark)],
                    "one asset-level call per selected asset for key " + key)
            for (const c of sent)
                core.respond(c.id, Shapes.markResult(mark.rating || 0, mark.label))
        }
        // The same label key again sets it again: it doesn't toggle.
        const from = core.calls.length
        keyClick(Qt.Key_9)
        compare(core.calls.slice(from).filter(c => c.name === "asset.mark").map(c => c.args.label), ["blue", "blue"])
        compare(line(panel), "", "all answered well: no line")

        // With a stack open, a rating still goes to the selection, not to the take.
        openStack(core, panel, 3, "hero", 2)
        const at = core.calls.length
        keyClick(Qt.Key_4)
        compare(core.calls.slice(at).filter(c => c.name === "asset.mark").map(c => c.args),
                [{project: "p", asset_id: "hero", rating: 4}])
    }

    function test_shift_p_and_shift_x_move_on() { // spec: APP-143
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        openStack(core, panel, 0, "hero", 3)

        keyClick(Qt.Key_P, Qt.ShiftModifier)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "hero", run_id: "r_20261201_0900", take: 1,
                                               flag: "pick", review_view: "grid"})
        compare(panel.takeStack.currentTake, 2, "on to the next take at once, before the answer")
        answerMarks(core, Shapes.markResult(0))
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(panel.takeStack.currentTake, 3, "at once")
        answerMarks(core, Shapes.markResult(0))
        compare(lastArgs(core, "asset.mark").take, 2)
        compare(lastArgs(core, "asset.mark").flag, "reject")
        // On the last take it stays.
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        compare(lastArgs(core, "asset.mark").take, 3)
        compare(panel.takeStack.currentTake, 3, "the last take stays current")
        compare(callsOf(core, "asset.mark").length, 3)
    }

    function test_b_toggles_the_quick_collection() { // spec: APP-143, CORE-155
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        select(panel, [0, 1])

        // The collections not read yet: nothing sent.
        keyClick(Qt.Key_B)
        compare(callsOf(core, "collection.save").length, 0)
        compare(line(panel), "The collections aren't read yet, so the quick collection wasn't changed.")

        // a0000 is in it already: only a0001 is added.
        answerLists(core, [Shapes.quickCollection([{ref: "p/a0000", state: "ok"}]), Shapes.collection(c1, "Moodboard")])
        tryVerify(() => panel.sources.collectionsRead, 2000)
        keyClick(Qt.Key_B)
        compare(callsOf(core, "collection.save").map(c => c.args), [{id: Shapes.quickId, add: ["p/a0001"]}],
                "one call for the whole selection")
        core.respond(open(core, "collection.save")[0].id,
                     Shapes.collectionSaved(Shapes.quickCollection([{ref: "p/a0000", state: "ok"}, {ref: "p/a0001", state: "ok"}])))
        compare(line(panel), "Added 1 to the quick collection.")

        // The core's event, then the list read again: every selected one is in, so B takes them out.
        core.emit("workspace", "event", Shapes.collectionEvent(Shapes.quickId, Shapes.quickCollection([])))
        tryVerify(() => open(core, "collections.list").length === 1, 2000)
        answerLists(core, [Shapes.quickCollection([{ref: "p/a0000", state: "ok"}, {ref: "p/a0001", state: "ok"}])])
        tryVerify(() => panel.sources.collections[0].refs.length === 2, 2000)
        keyClick(Qt.Key_B)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, remove: ["p/a0000", "p/a0001"]})
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection([])))
        compare(line(panel), "Removed 2 from the quick collection.")

        // A refusal: the core's words.
        keyClick(Qt.Key_B)
        core.respond(open(core, "collection.save")[0].id, Shapes.refusal("store.io", "The disk is full."))
        compare(line(panel), "The quick collection wasn't changed: The disk is full.")
    }

    // A moved asset is a member under where it is now: `collections.list` gives the stored old name
    // as `redirected`, `to` the live one (pipeline/collections.rs RefState). B takes out the stored
    // name, and the live one too when the collection holds both; the line counts assets.
    function test_b_on_a_moved_asset() { // spec: APP-143, CORE-155
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "b0000")]
        const panel = makePanel(core)
        loadPanel(core, panel, all, [Shapes.quickCollection([{ref: "p/a0000", state: "redirected", to: "p/b0000"}])])
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyClick(Qt.Key_B)
        compare(callsOf(core, "collection.save").map(c => c.args), [{id: Shapes.quickId, remove: ["p/a0000"]}],
                "it is in already: nothing added, the old name removed")
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection([])))
        compare(line(panel), "Removed 1 from the quick collection.")

        // The collection holds both the old name and the live one: both go, one asset.
        core.emit("workspace", "event", Shapes.collectionEvent(Shapes.quickId, Shapes.quickCollection([])))
        tryVerify(() => open(core, "collections.list").length === 1, 2000)
        answerLists(core, [Shapes.quickCollection([{ref: "p/a0000", state: "redirected", to: "p/b0000"},
                                                   {ref: "p/b0000", state: "ok"}])])
        tryVerify(() => panel.sources.collections[0].refs.length === 2, 2000)
        keyClick(Qt.Key_B)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, remove: ["p/a0000", "p/b0000"]})
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection([])))
        compare(line(panel), "Removed 1 from the quick collection.")
    }

    // B decides on what the core last answered: the save's answer replaces the held entry at once.
    function test_b_twice_before_the_event() { // spec: APP-143, CORE-155
        const core = makeCore()
        const all = plain(2)
        const panel = makePanel(core)
        loadPanel(core, panel, all, [Shapes.quickCollection([])])
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyClick(Qt.Key_B)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, add: ["p/a0000"]})
        core.respond(open(core, "collection.save")[0].id,
                     Shapes.collectionSaved(Shapes.quickCollection([{ref: "p/a0000", state: "ok"}])))
        compare(line(panel), "Added 1 to the quick collection.")
        keyClick(Qt.Key_B)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, remove: ["p/a0000"]}, "no event between: removed")
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection([])))
        compare(line(panel), "Removed 1 from the quick collection.")
        keyClick(Qt.Key_B)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, add: ["p/a0000"]}, "and added again")
        compare(callsOf(core, "collection.save").length, 3)
    }

    // The menu's "Add to collection" uses B's rule: it adds only what isn't in (a moved asset is in
    // under where it is now), and says so when all of it is.
    function test_add_to_collection_adds_only_what_isnt_in() { // spec: APP-147, CORE-155
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "b0000"), Shapes.assetSummary("p", "a0001"), Shapes.assetSummary("p", "a0002")]
        const panel = makePanel(core)
        const moved = {ref: "p/a0000", state: "redirected", to: "p/b0000"}
        loadPanel(core, panel, all, [Shapes.quickCollection(), Shapes.collection(c1, "Fire set", [moved])])
        focusGrid(panel)

        // The collection holds the asset's old name: it is in already, nothing is sent.
        panel.grid.selectRow(0, "only")
        let menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(callsOf(core, "collection.save").length, 0, "nothing sent")
        compare(line(panel), "Already in “Fire set”.")

        // A mix: only the two not in are added, and counted.
        panel.grid.selectRow(2, "range")
        menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        compare(callsOf(core, "collection.save").map(c => c.args), [{id: c1, add: ["p/a0001", "p/a0002"]}])
        core.respond(open(core, "collection.save")[0].id,
                     Shapes.collectionSaved(Shapes.collection(c1, "Fire set", [moved, {ref: "p/a0001", state: "ok"},
                                                                              {ref: "p/a0002", state: "ok"}])))
        compare(line(panel), "Added 2 to “Fire set”.")

        // All in now (the answer is held at once): nothing sent.
        menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        compare(callsOf(core, "collection.save").length, 1, "nothing more sent")
        compare(line(panel), "Already in “Fire set”.")
    }

    // ARCH-025: `collections.list` cuts a collection's refs to its first 100 (`refs_truncated`).
    // B and "Add to collection" then read the collection whole (`collection.get`) and decide on that:
    // an asset stored past the first 100 is in, so B takes it out and the menu adds nothing.
    function test_a_cut_collection_is_read_whole_before_b_or_the_menu_decide() { // spec: ARCH-025, APP-143, APP-147, CORE-155
        const core = makeCore()
        const all = plain(2)
        const panel = makePanel(core)
        const many = []
        for (let i = 0; i < 150; ++i)
            many.push({ref: "q/x" + i, state: "ok"})
        many.push({ref: "p/a0000", state: "ok"})
        const quick = Shapes.quickCollection(many)
        const fire = Shapes.collection(c1, "Fire set", many)
        loadPanel(core, panel, all, [Shapes.listedCut(quick), Shapes.listedCut(fire)])
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        const gets = () => core.calls.filter(c => c.name === "collection.get")

        keyClick(Qt.Key_B)
        compare(callsOf(core, "collection.save").length, 0, "nothing saved on a cut list")
        compare(gets().length, 1)
        compare(gets()[0].args, {id: Shapes.quickId})
        keyClick(Qt.Key_B)
        compare(gets().length, 1, "a second B while the read is out sends nothing")
        core.respond(gets()[0].id, Shapes.collectionGot(quick))
        compare(callsOf(core, "collection.save").map(c => c.args), [{id: Shapes.quickId, remove: ["p/a0000"]}],
                "in past the first 100: taken out")
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection(many.slice(0, 150))))
        compare(line(panel), "Removed 1 from the quick collection.")

        // The menu on a cut collection: read whole, and the asset is in already.
        const menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(gets().length, 2)
        compare(gets()[1].args, {id: c1})
        core.respond(gets()[1].id, Shapes.collectionGot(fire))
        compare(callsOf(core, "collection.save").length, 1, "nothing more sent")
        compare(line(panel), "Already in “Fire set”.")

        // A read that fails changes nothing and says why.
        focusGrid(panel)
        keyClick(Qt.Key_B)
        compare(gets().length, 2, "the quick collection the save answered is whole: no read")
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(quick))
        // The whole entry read replaced the held one; the list read again holds it cut once more.
        core.emit("workspace", "event", Shapes.collectionEvent(c1, fire))
        tryVerify(() => open(core, "collections.list").length === 1, 2000)
        answerLists(core, [Shapes.listedCut(quick), Shapes.listedCut(fire)])
        tryVerify(() => !!panel.sources.collections[1].refs_truncated, 2000)
        panel.grid.selectRow(1, "only")
        const again = menuAtCurrent(panel)
        again.collectionsMenu.itemAt(1).triggered()
        tryVerify(() => !again.visible, 2000)
        core.respond(gets()[2].id, Shapes.refusal("store.io", "The disk is busy."))
        compare(line(panel), "“Fire set” wasn't changed: The disk is busy.")
    }

    // A save's answer that comes after the workspace changed isn't held in the new list. [R14]
    function test_an_answer_for_another_workspace_isnt_held() { // spec: CORE-155
        const core = makeCore()
        const all = plain(1)
        const panel = makePanel(core)
        loadPanel(core, panel, all, [Shapes.quickCollection([])])
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyClick(Qt.Key_B)
        const save = open(core, "collection.save")
        compare(save.length, 1)
        core.workspace = {id: "ws2", path: "D:/art/quay"}
        tryVerify(() => {
            answerLists(core, [Shapes.quickCollection([])])
            return panel.sources.collectionsRead
        }, 2000, "the new workspace's collections are read")
        core.respond(save[0].id, Shapes.collectionSaved(Shapes.quickCollection([{ref: "p/a0000", state: "ok"}])))
        compare(panel.sources.collections[0].refs.length, 0, "the old workspace's answer isn't held")
    }

    // A call that couldn't reach the core (`core.unreachable`: not connected, or the connection
    // closed while it was out) means the queue's connection is gone: what waits is dropped, not
    // sent, even while `connection` still reads ready (lil-client tells the state apart from the
    // calls' outcomes, in no fixed order).
    function test_a_call_that_couldnt_reach_the_core_drops_the_queue() { // spec: CORE-157, APP-143
        const core = makeCore()
        const all = plain(20)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(19, "range")
        keyClick(Qt.Key_4)
        const out = open(core, "asset.mark")
        compare(out.length, 8)
        for (const c of out)
            core.respond(c.id, {status: "error", error: Shapes.unreachable("closed")})
        compare(core.connection, "ready", "the connection still reads ready")
        compare(callsOf(core, "asset.mark").length, 8, "nothing more sent")
        compare(panel._queue.length, 0, "the queue is dropped")
        compare(line(panel), "12 edits weren't applied: the core isn't connected, so nothing was sent. 8 edits may not have been applied: the connection closed while it was under way; it may have run.")
    }

    // The same with the trash's lane holding calls: the lane is dropped too.
    function test_a_call_that_couldnt_reach_the_core_drops_the_lane() { // spec: CORE-157, APP-143
        const core = makeCore()
        const all = plain(13)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(2, "range")
        const menu = menuAtCurrent(panel)
        menu.trashItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        const trash = open(core, "asset.trash")
        compare(trash.length, 1, "one trash out, two in the lane")
        focusGrid(panel)
        panel.grid.selectRow(3, "only")
        panel.grid.selectRow(12, "range")
        keyClick(Qt.Key_4)
        compare(open(core, "asset.mark").length, 8, "eight marks out, two queued")
        core.respond(trash[0].id, {status: "error", error: Shapes.unreachable("closed")})
        compare(callsOf(core, "asset.trash").length, 1, "no other trash sent")
        compare(panel._trashQueue.length, 0, "the lane is dropped")
        compare(panel._queue.length, 0, "and the queue")
        compare(line(panel), "2 edits weren't applied: the core isn't connected, so nothing was sent. 1 edit may not have been applied: the connection closed while it was under way; it may have run.")
        answerMarks(core, Shapes.markResult(4))
        compare(callsOf(core, "asset.mark").length, 8, "no queued mark sent")
    }

    // M-3: calls answered that nothing was sent (`notConnected`) count with the dropped ones, never
    // as refusals: one sentence, one reason.
    function test_calls_answered_not_sent_count_as_not_applied() { // spec: APP-143, APP-028
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(12))
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(11, "range")
        keyClick(Qt.Key_4)
        const out = open(core, "asset.mark")
        compare(out.length, 8)
        for (const c of out)
            core.respond(c.id, {status: "error", error: Shapes.unreachable("notConnected")})
        compare(callsOf(core, "asset.mark").length, 8, "nothing more sent")
        compare(line(panel), "12 edits weren't applied: the core isn't connected, so nothing was sent.")
    }

    // Any other failure still sends the next.
    function test_another_failure_still_sends_the_next() { // spec: CORE-157, APP-143
        const core = makeCore()
        const all = plain(20)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(19, "range")
        keyClick(Qt.Key_4)
        const out = open(core, "asset.mark")
        core.respond(out[0].id, Shapes.refusal("asset.trashed", "a0000 is in the trash."))
        compare(open(core, "asset.mark").length, 8, "the next went out")
        compare(callsOf(core, "asset.mark").length, 9)
        compare(panel._queue.length, 11)
    }

    // Two assets rated 4, both answered and waiting for their rows.
    function staleSetup(core, panel) {
        loadPanel(core, panel, plain(2))
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1, "range")
        selectionSpy.target = panel.selection
        selectionSpy.clear()
        keyClick(Qt.Key_4)
        answerMarks(core, Shapes.markResult(4))
        compare(panel._waitCount, 2, "both wait")
    }

    // The reload lands: one write, with the reloaded rows.
    function reloadLands(core, panel) {
        tryVerify(() => open(core, "assets.query").length > 0, 3000, "the list reloads")
        answerQueries(core, [Shapes.assetSummary("p", "a0000", {rating: 4}), Shapes.assetSummary("p", "a0001", {rating: 4})])
        tryCompare(selectionSpy, "count", 1, 2000, "one write after the reload")
        compare(panel.selection.rows.map(r => r.rating), [4, 4], "with the reloaded rows")
        compare(panel._waitCount, 0)
        wait(50)
        compare(selectionSpy.count, 1, "only one")
    }

    // A list that turns stale settles nothing: the waits stay until the reload lands, and the batch
    // writes the Selection once, then, with the reloaded rows.
    function test_a_resync_writes_after_the_reload() { // spec: APP-145, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        staleSetup(core, panel)
        core.emit("workspace", "resync_required", null)
        verify(panel.assets.stale)
        compare(selectionSpy.count, 0, "no write while stale")
        compare(panel._waitCount, 2, "still waiting")
        reloadLands(core, panel)
    }

    // The same with the connection lost and back (the core's resync on the way back).
    function test_a_lost_connection_writes_after_the_reload() { // spec: APP-145, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        staleSetup(core, panel)
        core.connection = "reconnecting"
        verify(panel.assets.stale)
        compare(selectionSpy.count, 0, "no write while the core is away")
        core.connection = "ready"
        core.emit("workspace", "resync_required", null)
        compare(selectionSpy.count, 0, "nor on the way back")
        compare(panel._waitCount, 2, "still waiting")
        reloadLands(core, panel)
    }

    // While a save of a collection is out, B (or "Add to collection" for it) sends nothing and says
    // so; once it is answered, B decides on the answer.
    function test_b_while_a_save_is_out_sends_nothing() { // spec: APP-147, CORE-155
        const core = makeCore()
        const all = plain(2)
        const panel = makePanel(core)
        loadPanel(core, panel, all, [Shapes.quickCollection([]), Shapes.collection(c1, "Fire set", [])])
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyClick(Qt.Key_B)
        keyClick(Qt.Key_B)
        const save = open(core, "collection.save")
        compare(save.map(c => c.args), [{id: Shapes.quickId, add: ["p/a0000"]}], "one call")
        compare(line(panel), "Still saving the quick collection.")
        core.respond(save[0].id, Shapes.collectionSaved(Shapes.quickCollection([{ref: "p/a0000", state: "ok"}])))
        compare(line(panel), "Added 1 to the quick collection.")
        keyClick(Qt.Key_B)
        compare(open(core, "collection.save").map(c => c.args), [{id: Shapes.quickId, remove: ["p/a0000"]}],
                "B decides on the answer")
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection([])))

        // The menu's entry for another collection, the same way.
        let menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        tryVerify(() => !menu.visible, 2000)
        menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(open(core, "collection.save").map(c => c.args), [{id: c1, add: ["p/a0000"]}], "one call")
        compare(line(panel), "Still saving “Fire set”.")

        // A save answered with an error is no longer out: the next sends again.
        core.respond(open(core, "collection.save")[0].id, Shapes.refusal("core.bug", "The core failed."))
        compare(line(panel), "“Fire set” wasn't changed: The core failed.")
        menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(open(core, "collection.save").map(c => c.args), [{id: c1, add: ["p/a0000"]}], "sent again")
    }

    // B while the core isn't connected sends nothing and says so.
    function test_b_while_not_connected_sends_nothing() { // spec: APP-147, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(1), [Shapes.quickCollection([])])
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        core.connection = "connecting"
        keyClick(Qt.Key_B)
        compare(callsOf(core, "collection.save").length, 0, "nothing sent")
        compare(line(panel), "The quick collection wasn't changed: the core isn't connected.")
        core.connection = "ready"
    }

    function test_e_c_n_open_review() { // spec: APP-143, APP-141, APP-142
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)

        // No current asset: nothing.
        keyClick(Qt.Key_E)
        compare(panel.shell.opened.length, 0, "no current asset, no Review")

        panel.grid.selectRow(1, "only")
        keyClick(Qt.Key_E)
        keyClick(Qt.Key_C)
        keyClick(Qt.Key_N)
        compare(panel.shell.opened, [
            {id: "review", method: "showView", arg: {ref: ref("a0001"), view: "loupe"}, focus: true},
            {id: "review", method: "showView", arg: {ref: ref("a0001"), view: "compare"}, focus: true},
            {id: "review", method: "showView", arg: {ref: ref("a0001"), view: "survey"}, focus: true}])
        // G: the browser is the grid already; nothing closes.
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open)
        keyClick(Qt.Key_G)
        verify(panel.quickLook.open, "G leaves quick look open")
        keyRelease(Qt.Key_Space)
        compare(panel.shell.opened.length, 3, "G opens nothing")
        compare(writes(core).length, 0)
    }

    function test_no_key_while_search_has_focus() { // spec: APP-143, APP-156, P4c-R16
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "hero", {runs_waiting: 1})]
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        select(panel, [0, 1])
        openStack(core, panel, 1, "hero", 2, true)
        const typed = ["p", "3", "6", "b", "e"]

        // The search field.
        const field = panel.toolbar.searchField
        field.forceActiveFocus()
        for (const ch of typed)
            keyClick(ch)
        compare(field.text, "p36be", "every character reached the field")
        compare(writes(core).length, 0, "no call from the search field")
        compare(panel.shell.opened.length, 0)
        field.text = ""

        // The collection dialog's name field.
        const dialog = panel.sources.dialog
        dialog.openFor("collection", "")
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.forceActiveFocus()
        tryVerify(() => dialog.nameField.activeFocus, 2000)
        for (const ch of typed)
            keyClick(ch)
        compare(dialog.nameField.text, "p36be")
        compare(writes(core).length, 0, "no call from the dialog")
        dialog.close()
        tryVerify(() => !dialog.visible, 2000)

        // An open combo box (the sort).
        const box = panel.toolbar.sortBox
        box.forceActiveFocus()
        box.popup.open()
        tryVerify(() => box.popup.opened, 2000)
        for (const ch of typed)
            keyClick(ch)
        compare(writes(core).length, 0, "no call from the combo box")
        compare(panel.shell.opened.length, 0)
        box.popup.close()

        // Back on the grid, the same keys act.
        focusGrid(panel)
        keyClick(Qt.Key_3)
        compare(callsOf(core, "asset.mark").length, 2, "from the grid they act")
        verify(panel.takeStack.open, "the stack stayed open throughout")
        answerMarks(core, Shapes.markResult(3))
        keyClick(Qt.Key_P)
        compare(lastArgs(core, "asset.mark").flag, "pick")
    }

    function test_keys_act_from_the_left_column() { // spec: APP-143, P4c-R16
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "hero", {runs_waiting: 1})]
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        select(panel, [0, 1])
        openStack(core, panel, 1, "hero", 2, true)
        // The keyboard in the source list: P, a rating and B act on the grid's stack and selection.
        panel.sources.view.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.sources.view.activeFocus, 2000)
        keyClick(Qt.Key_P)
        compare(lastArgs(core, "asset.mark").flag, "pick")
        compare(lastArgs(core, "asset.mark").asset_id, "hero")
        answerMarks(core, Shapes.markResult(0))
        keyClick(Qt.Key_2)
        compare(callsOf(core, "asset.mark").slice(1).map(c => c.args), [{project: "p", asset_id: "a0000", rating: 2},
                                                                      {project: "p", asset_id: "hero", rating: 2}])
        answerMarks(core, Shapes.markResult(2))
        keyClick(Qt.Key_B)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, add: ["p/a0000", "p/hero"]})
        // The facet panel too.
        answerMarks(core, Shapes.markResult(2))
        panel.facets.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.facets.activeFocus && !panel.grid.activeFocus, 2000, "the keyboard in the facet panel")
        keyClick(Qt.Key_5)
        compare(callsOf(core, "asset.mark").length, 5)
        answerMarks(core, Shapes.markResult(5))
        for (const c of open(core, "collection.save"))
            core.respond(c.id, Shapes.collectionSaved(Shapes.quickCollection([])))

        // A filter chip too (a filter starts the list afresh: the stack is opened again).
        panel.setFilter({field: "status", value: "draft"}, false)
        loadPanel(core, panel, all, true)
        select(panel, [0, 1])
        openStack(core, panel, 1, "hero", 2, true)
        const chip = find(panel.chips, "filterChip_status_0")
        verify(chip, "the chip")
        chip.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => chip.activeFocus, 2000, "the keyboard on the chip")
        const from = callsOf(core, "asset.mark").length
        keyClick(Qt.Key_P)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "hero", run_id: "r_20261201_0900", take: 1,
                                               flag: "pick", review_view: "grid"})
        answerMarks(core, Shapes.markResult(0))
        keyClick(Qt.Key_3)
        compare(callsOf(core, "asset.mark").slice(from + 1).map(c => c.args), [{project: "p", asset_id: "a0000", rating: 3},
                                                                             {project: "p", asset_id: "hero", rating: 3}])
        keyClick(Qt.Key_B)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, add: ["p/a0000", "p/hero"]})
        verify(chip.activeFocus, "the keyboard stayed on the chip")
    }

    function test_several_selected_one_call_each_and_one_summary_line() { // spec: APP-143, CORE-152
        const core = makeCore()
        const all = plain(4)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        select(panel, [0, 1, 3])
        keyClick(Qt.Key_4)
        const sent = open(core, "asset.mark")
        compare(sent.map(c => c.args.asset_id), ["a0000", "a0001", "a0003"], "one call each, in the selection's order")
        core.respond(sent[0].id, Shapes.markResult(4))
        core.respond(sent[1].id, Shapes.refusal("asset.in_use", "This asset is in use by a job.\nTry again <b>later</b>."))
        compare(line(panel), "", "no line before the batch's last answer")
        core.respond(sent[2].id, Shapes.refusal("store.io", "The disk is full."))
        compare(line(panel), "2 edits weren't applied: This asset is in use by a job.Try again <b>later</b>.",
                "one line: the count and the first failure's words, on one line")
        const text = find(panel.sources, "sourceMessage")
        compare(text.textFormat, Text.PlainText)
        compare(text.elide, Text.ElideRight)

        // A batch that all goes well shows nothing new; a newer failing one replaces the line.
        keyClick(Qt.Key_5)
        for (const c of open(core, "asset.mark"))
            core.respond(c.id, Shapes.markResult(5))
        keyClick(Qt.Key_6)
        const labels = open(core, "asset.mark")
        core.respond(labels[0].id, Shapes.refusal("asset.unknown", "No such asset."))
        core.respond(labels[1].id, Shapes.markResult(5, "red"))
        core.respond(labels[2].id, Shapes.markResult(5, "red"))
        compare(line(panel), "1 edit wasn't applied: No such asset.")
    }

    function test_at_most_eight_out_and_one_queue() { // spec: APP-143, CORE-152
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(11, "range")
        keyClick(Qt.Key_4)
        compare(open(core, "asset.mark").length, 8, "8 out, the rest wait")
        // An edit while calls are out joins the queue behind them.
        keyClick(Qt.Key_7)
        compare(open(core, "asset.mark").length, 8)
        // Answering lets the next go, in order, each once.
        for (let n = 0; n < 40 && open(core, "asset.mark").length > 0; ++n)
            core.respond(open(core, "asset.mark")[0].id, Shapes.markResult(4))
        const sent = callsOf(core, "asset.mark").map(c => c.args)
        compare(sent.length, 24, "every edit sent, none twice")
        compare(sent.slice(0, 12).map(a => a.rating), Array(12).fill(4))
        compare(sent.slice(12).map(a => a.label), Array(12).fill("yellow"))
        compare(sent.slice(12).map(a => a.asset_id), all.map(a => a.asset_id))

        // The connection lost: what waits is dropped, not sent, and the line says how many.
        keyClick(Qt.Key_1)
        compare(open(core, "asset.mark").length, 8)
        core.connection = "connecting"
        compare(line(panel), "4 edits weren't applied: the core isn't connected, so nothing was sent.")
        const out = open(core, "asset.mark")
        for (const c of out.slice(0, 7))
            core.respond(c.id, {status: "error", error: Shapes.unreachable("closed")})
        compare(line(panel), "4 edits weren't applied: the core isn't connected, so nothing was sent.", "nothing more before its last call out")
        core.respond(out[7].id, {status: "error", error: Shapes.unreachable("closed")})
        compare(callsOf(core, "asset.mark").length, 32, "nothing more sent")
        compare(line(panel), "4 edits weren't applied: the core isn't connected, so nothing was sent. 8 edits may not have been applied: the connection closed while it was under way; it may have run.",
                "the dropped batch says what failed too")

        // While not connected, a key sends nothing.
        keyClick(Qt.Key_2)
        compare(callsOf(core, "asset.mark").length, 32)
        compare(line(panel), "12 edits weren't applied: the core isn't connected, so nothing was sent.")

        // The workspace changed: the same.
        core.connection = "ready"
        keyClick(Qt.Key_3)
        compare(open(core, "asset.mark").length, 8)
        core.workspace = {id: "fedcba9876543210", path: "D:/art/quay"}
        tryCompare(panel.sources, "message", "4 edits weren't applied: the workspace changed, so nothing was sent.", 1000,
                   "said after the change's handlers")
        wait(20)
        compare(line(panel), "4 edits weren't applied: the workspace changed, so nothing was sent.", "and it stays")
        for (const c of open(core, "asset.mark"))
            core.respond(c.id, Shapes.markResult(3))
        compare(callsOf(core, "asset.mark").length, 40)

        // After a hide and a show the source list's handler of the change runs after the panel's:
        // the line is there all the same.
        panel.shown = false
        wait(10)
        panel.shown = true
        // This workspace's assets (one of another workspace isn't written).
        loadPanel(core, panel, all.map(a => Object.assign({}, a, {ref: "lil://fedcba9876543210/p/" + a.asset_id})), true)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(11, "range")
        keyClick(Qt.Key_4)
        compare(open(core, "asset.mark").length, 8)
        core.workspace = {id: "ws3", path: "D:/art/dock"}
        tryCompare(panel.sources, "message", "4 edits weren't applied: the workspace changed, so nothing was sent.", 1000,
                   "said after the change's handlers, in this order too")
        wait(20)
        compare(line(panel), "4 edits weren't applied: the workspace changed, so nothing was sent.", "and it stays")
        compare(panel._queue.length, 0)
    }

    // A workspace switch as the real Core makes it (not ready, then ready with the other
    // workspace, its workspace signal first): the count of the edits dropped is said again once the
    // source list has cleared its line for the new workspace.
    function test_the_dropped_edits_survive_a_real_switch() { // spec: APP-143, CORE-152
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(11, "range")
        keyClick(Qt.Key_4)
        compare(open(core, "asset.mark").length, 8)
        core.applyState({connection: "connecting"})
        compare(line(panel), "4 edits weren't applied: the core isn't connected, so nothing was sent.")
        core.applyState({connection: "ready", workspace: {id: "ws2", path: "D:/art/quay"}})
        tryCompare(panel.sources, "message", "4 edits weren't applied: the workspace changed, so nothing was sent.", 1000,
                   "said again once the new workspace is shown, as the workspace's change")
        wait(20)
        compare(line(panel), "4 edits weren't applied: the workspace changed, so nothing was sent.", "and it stays")
    }

    function test_a_batch_writes_the_selection_once() { // spec: APP-145, APP-143
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(2, "range")
        selectionSpy.target = panel.selection
        selectionSpy.clear()
        keyClick(Qt.Key_4)
        for (const c of open(core, "asset.mark"))
            core.respond(c.id, Shapes.markResult(4))
        compare(selectionSpy.count, 0, "not before the list has the new rows")
        for (const a of all)
            core.emit("workspace", "event", Shapes.assetChanged("p", a.asset_id, "mark"))
        tryVerify(() => open(core, "asset.get").length === 3, 2000, "the list reads them again")
        for (const c of open(core, "asset.get"))
            core.respond(c.id, Shapes.tool(Shapes.assetDetail(Shapes.assetSummary("p", c.args.asset_id, {rating: 4}))))
        tryVerify(() => panel.selection.rows.length === 3 && panel.selection.rows.every(r => r.rating === 4), 2000,
                  "the Inspector's rows have the new rating")
        wait(50)
        compare(selectionSpy.count, 1, "one selectionChanged for the batch")
        // A batch in which every call failed writes nothing.
        keyClick(Qt.Key_2)
        for (const c of open(core, "asset.mark"))
            core.respond(c.id, Shapes.refusal("store.io", "The disk is full."))
        wait(50)
        compare(selectionSpy.count, 1, "no write for a batch that all failed")
    }

    // 4 then 5 on the same assets before any re-read lands: the later answer settles the earlier
    // batch's wait, the re-reads settle the rest, nothing is left waiting, one write a batch at most.
    function test_a_later_batch_settles_the_earlier_wait() { // spec: APP-145, APP-143
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(2, "range")
        selectionSpy.target = panel.selection
        selectionSpy.clear()
        keyClick(Qt.Key_4)
        answerMarks(core, Shapes.markResult(4))
        compare(panel._waitCount, 3, "the 4s wait for their rows")
        keyClick(Qt.Key_5)
        answerMarks(core, Shapes.markResult(5))
        compare(panel._waitCount, 3, "the 5s' answers settled the 4s; the 5s wait")
        tryCompare(selectionSpy, "count", 1, 2000, "the 4s' batch wrote once")
        for (const a of all)
            core.emit("workspace", "event", Shapes.assetChanged("p", a.asset_id, "mark"))
        tryVerify(() => open(core, "asset.get").length === 3, 2000, "the list reads them again")
        for (const c of open(core, "asset.get"))
            core.respond(c.id, Shapes.tool(Shapes.assetDetail(Shapes.assetSummary("p", c.args.asset_id, {rating: 5}))))
        tryCompare(panel, "_waitCount", 0, 2000, "nothing waits once the re-reads land")
        tryVerify(() => panel.selection.rows.length === 3 && panel.selection.rows.every(r => r.rating === 5), 2000,
                  "the Inspector's rows have 5")
        wait(50)
        verify(selectionSpy.count <= 2, "one write a batch at most: " + selectionSpy.count)
    }

    // The list re-reads `ids` (their events, then their `asset.get`s answered with `over`).
    function reread(core, ids, over) {
        for (const id of ids)
            core.emit("workspace", "event", Shapes.assetChanged("p", id, "mark"))
        tryVerify(() => open(core, "asset.get").length === ids.length, 2000, "the list reads them again")
        for (const c of open(core, "asset.get"))
            core.respond(c.id, Shapes.tool(Shapes.assetDetail(Shapes.assetSummary("p", c.args.asset_id, over))))
    }

    // An answered asset whose row already shows the answer doesn't wait: a mark that changes
    // nothing gets no event, so nothing would re-read it. Its batch writes once all the same.
    function test_an_unchanged_asset_doesnt_wait() { // spec: APP-145, APP-143
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "a0001", {rating: 4}),
                     Shapes.assetSummary("p", "a0002")]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(2, "range")
        selectionSpy.target = panel.selection
        selectionSpy.clear()

        // One already rated 4: the two that change wait, then their events come.
        keyClick(Qt.Key_4)
        answerMarks(core, Shapes.markResult(4))
        compare(panel._waitCount, 2, "the one rated 4 already doesn't wait")
        reread(core, ["a0000", "a0002"], {rating: 4})
        tryVerify(() => panel.selection.rows.map(r => r.rating).join() === "4,4,4", 2000,
                  "the Inspector's rows: " + JSON.stringify(panel.selection.rows.map(r => r.rating)))
        wait(50)
        compare(selectionSpy.count, 1, "one write")
        compare(panel._waitCount, 0, "nothing left waiting")

        // All three rated 4 already: no event comes; one write, nothing waits.
        selectionSpy.clear()
        keyClick(Qt.Key_4)
        answerMarks(core, Shapes.markResult(4))
        compare(panel._waitCount, 0)
        tryCompare(selectionSpy, "count", 1, 2000, "one write")
        wait(50)
        compare(selectionSpy.count, 1)

        // The same for a label.
        keyClick(Qt.Key_6)
        answerMarks(core, Shapes.markResult(4, "red"))
        reread(core, ["a0000", "a0001", "a0002"], {rating: 4, label: "red"})
        tryVerify(() => panel.selection.rows.every(r => r.label === "red"), 2000, "red")
        tryCompare(panel, "_waitCount", 0, 2000)
        selectionSpy.clear()
        keyClick(Qt.Key_6)
        answerMarks(core, Shapes.markResult(4, "red"))
        compare(panel._waitCount, 0, "red already: nothing waits")
        tryCompare(selectionSpy, "count", 1, 2000, "one write")
    }

    // A waiting asset whose row is removed without a re-read (trashed) lets its batch write. [R4]
    function test_a_removed_row_settles_its_wait() { // spec: APP-145
        const core = makeCore()
        const all = plain(2)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1, "range")
        keyClick(Qt.Key_4)
        answerMarks(core, Shapes.markResult(4))
        compare(panel._waitCount, 2)
        core.emit("workspace", "event", Shapes.assetChanged("p", "a0000", "trashed"))
        tryVerify(() => panel.grid.count === 1, 2000, "the row goes")
        compare(panel._waitCount, 1, "its wait is settled")
        reread(core, ["a0001"], {rating: 4})
        tryCompare(panel, "_waitCount", 0, 2000)
        tryVerify(() => panel.selection.rows.length === 1 && panel.selection.rows[0].rating === 4, 2000,
                  "the batch wrote: " + JSON.stringify(panel.selection.rows.map(r => r.rating)))
    }

    // A batch whose calls out were all answered when a drop takes the rest ends at the drop: its
    // line, and its write. [R10]
    function test_a_batch_ends_at_the_drop() { // spec: APP-143, APP-145
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "a0001", {rating: 5}),
                     Shapes.assetSummary("p", "a0002")]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyClick(Qt.Key_4)
        panel.grid.selectRow(2, "range")
        selectionSpy.target = panel.selection
        selectionSpy.clear()
        keyClick(Qt.Key_5)
        const out = open(core, "asset.mark").filter(c => c.args.rating === 5)
        compare(out.map(c => c.args.asset_id), ["a0001", "a0002"], "a0000's 5 waits behind its 4")
        core.respond(out[0].id, Shapes.markResult(5))
        core.respond(out[1].id, Shapes.refusal("asset.unknown", "No such asset."))
        compare(line(panel), "", "not ended: a0000's 5 is still to go")
        core.connection = "connecting"
        compare(line(panel), "1 edit wasn't applied: the core isn't connected, so nothing was sent. 1 edit wasn't applied: No such asset.", "it ends at the drop")
        tryCompare(selectionSpy, "count", 1, 2000, "and writes")
    }

    // A batch's line is said once: a later settle of the same batch doesn't bring it back. [R22]
    function test_a_batch_line_is_said_once() { // spec: APP-143
        const core = makeCore()
        const all = plain(2)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1, "range")
        keyClick(Qt.Key_4)
        const out = open(core, "asset.mark")
        core.respond(out[0].id, Shapes.refusal("asset.unknown", "No such asset."))
        core.respond(out[1].id, Shapes.markResult(4))
        compare(line(panel), "1 edit wasn't applied: No such asset.")
        keyClick(Qt.Key_P)
        compare(line(panel), noTake, "a newer line")
        reread(core, ["a0001"], {rating: 4})
        tryCompare(panel, "_waitCount", 0, 2000, "the batch settles")
        wait(20)
        compare(line(panel), noTake, "the older line doesn't come back")
    }

    // An asset that left the list before its answer (a filter change) doesn't wait. [R26]
    function test_an_asset_gone_from_the_list_doesnt_wait() { // spec: APP-145
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "d0001", {status: "deprecated"})]
        const panel = makePanel(core)
        panel.filters = {deprecated: "show"}
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(1, "range")
        keyClick(Qt.Key_4)
        compare(open(core, "asset.mark").length, 2)
        panel.filters = {deprecated: "only"}
        tryVerify(() => {
            answerQueries(core, all)
            return panel.assets.loaded && panel.grid.count === 1
        }, 2000, "only the deprecated one is listed")
        selectionSpy.target = panel.selection
        selectionSpy.clear()
        answerMarks(core, Shapes.markResult(4))
        compare(panel._waitCount, 1, "only the listed one waits")
        reread(core, ["d0001"], {status: "deprecated", rating: 4})
        tryCompare(panel, "_waitCount", 0, 2000)
        tryVerify(() => selectionSpy.count >= 1, 2000, "the batch wrote")
    }

    // The wait costs nothing per thumbnail change, reads only the rows a change names, and a reset
    // settles it all.
    function test_the_wait_reads_only_the_rows_named() { // spec: APP-145, P4c-R23
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(999, "range")
        compare(panel.grid.selectedRefs().length, 1000)
        keyClick(Qt.Key_4)
        answerMarks(core, Shapes.markResult(4))
        compare(panel._waitCount, 1000, "1,000 refs wait")
        const m = panel.assets
        const reads = panel._waitRowReads
        m.dataChanged(m.index(0, 0), m.index(53, 0), [panel.grid._thumbRole])
        compare(panel._waitRowReads, reads, "a thumbnail-only change reads no row")
        compare(panel._waitCount, 1000)
        m.dataChanged(m.index(5, 0), m.index(5, 0), [])
        compare(panel._waitRowReads, reads + 1, "a row's re-read reads that row only")
        compare(panel._waitCount, 999, "and settles its wait")
        // A reset (the list asked afresh: another filter) settles every wait.
        panel.filters = {deprecated: "show"}
        answerQueries(core, all)
        tryCompare(panel, "_waitCount", 0, 5000, "nothing waits after a reset")
    }

    // One call per asset at a time: a later key on the same asset waits for the earlier answer;
    // calls for other assets pass it.
    function test_one_call_per_asset_at_a_time() { // spec: APP-143, CORE-152
        const core = makeCore()
        const all = plain(21)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyClick(Qt.Key_4)
        keyClick(Qt.Key_5)
        compare(open(core, "asset.mark").map(c => c.args), [{project: "p", asset_id: "a0000", rating: 4}],
                "the 5 waits for the 4's answer")
        panel.grid.selectRow(1, "only")
        panel.grid.selectRow(20, "range")
        keyClick(Qt.Key_1)
        const out = open(core, "asset.mark")
        compare(out.length, 8, "the other assets pass it")
        compare(out.slice(1).map(c => c.args.asset_id), ["a0001", "a0002", "a0003", "a0004", "a0005", "a0006", "a0007"])
        core.respond(out[0].id, Shapes.markResult(4))
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "a0000", rating: 5}, "then the 5 goes")
        answerMarks(core, Shapes.markResult(1))
        const sent = callsOf(core, "asset.mark")
        compare(sent.length, 22, "every edit sent once")
        compare(sent.filter(c => c.args.asset_id === "a0000").map(c => c.args.rating), [4, 5], "in the order pressed")
    }

    // The trash has a lane of its own: one call out at a time, the next when it is answered; the
    // culling keys go out meanwhile; the lane is emptied when the connection goes.
    function test_the_trash_has_a_lane_of_its_own() { // spec: CORE-157, APP-147, APP-143
        const core = makeCore()
        const all = plain(10)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        panel.grid.selectRow(9, "range")
        const menu = menuAtCurrent(panel)
        menu.trashItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        const first = open(core, "asset.trash")
        compare(first.map(c => c.args), [{project: "p", asset_id: "a0000"}], "one out")
        core.respond(first[0].id, Shapes.pendingConfirmation("cf_1", "ik_1"))
        compare(panel.shell.opened, [{id: "confirmations", method: "showConfirmation", arg: "cf_1", focus: true}],
                "one confirmation asked")

        // A rating meanwhile goes out (the asset whose trash waits holds its own).
        focusGrid(panel)
        keyClick(Qt.Key_3)
        compare(open(core, "asset.mark").map(c => c.args.asset_id), ["a0001", "a0002", "a0003", "a0004", "a0005",
                                                                     "a0006", "a0007", "a0008"])
        answerMarks(core, Shapes.markResult(3))
        compare(callsOf(core, "asset.mark").length, 9, "all but the one whose trash waits")

        // Answering the first sends the second.
        core.emit("confirmations", "event", Shapes.confirmationEvent("answered", Shapes.confirmation("cf_1", "asset.trash", "2026-12-07T00:00:00Z", {state: "approved"})))
        core.respond(first[0].id, Shapes.trashed("tr_1"))
        compare(open(core, "asset.trash").map(c => c.args), [{project: "p", asset_id: "a0001"}], "then the second")
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "a0000", rating: 3}, "and the held rating")

        // The connection goes: the lane is emptied, and the line counts it.
        core.connection = "connecting"
        compare(line(panel), "8 edits weren't applied: the core isn't connected, so nothing was sent.")
        core.respond(open(core, "asset.trash")[0].id, {status: "error", error: Shapes.unreachable("closed")})
        compare(callsOf(core, "asset.trash").length, 2, "nothing more sent")
    }

    // A key on an asset whose trash call is out is held, and says so once.
    function test_a_key_held_behind_the_trash_says_so() { // spec: APP-143, CORE-157
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        const menu = menuAtCurrent(panel)
        menu.trashItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        core.respond(open(core, "asset.trash")[0].id, Shapes.pendingConfirmation("cf_1", "ik_1"))
        focusGrid(panel)
        keyClick(Qt.Key_3)
        compare(open(core, "asset.mark").length, 0, "held behind the trash")
        compare(line(panel), "Waits for the trash confirmation.")

        // With it among three selected: two go out, the line is for one.
        panel.grid.selectRow(2, "range")
        keyClick(Qt.Key_4)
        compare(open(core, "asset.mark").map(c => c.args.asset_id), ["a0001", "a0002"])
        compare(line(panel), "Waits for the trash confirmation.")
    }

    // One call per asset, both ways: a trash waits while the asset's mark is out, and a mark while
    // its trash is out; each goes after the other's answer. (A mark still queued, not out, can be
    // passed by a trash: a known limit.) [R8]
    function test_a_trash_waits_for_a_mark_out_and_a_mark_for_a_trash_out() { // spec: APP-143, CORE-157
        const core = makeCore()
        const all = plain(2)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyClick(Qt.Key_3)
        const mark = open(core, "asset.mark")
        compare(mark.length, 1)
        const menu = menuAtCurrent(panel)
        menu.trashItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(open(core, "asset.trash").length, 0, "the trash waits for the mark's answer")
        core.respond(mark[0].id, Shapes.markResult(3))
        compare(open(core, "asset.trash").map(c => c.args), [{project: "p", asset_id: "a0000"}], "then it goes")
        core.respond(open(core, "asset.trash")[0].id, Shapes.pendingConfirmation("cf_1", "ik_1"))
        focusGrid(panel)
        keyClick(Qt.Key_4)
        compare(open(core, "asset.mark").length, 0, "a mark waits for the trash's answer")
        core.emit("confirmations", "event", Shapes.confirmationEvent("answered", Shapes.confirmation("cf_1", "asset.trash", "2026-12-07T00:00:00Z", {state: "denied"})))
        compare(open(core, "asset.mark").map(c => c.args), [{project: "p", asset_id: "a0000", rating: 4}], "then it goes")
    }

    function test_menu_opens_from_the_pointer_and_the_keyboard() { // spec: APP-156, APP-147
        const core = makeCore()
        const all = plain(4)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        verify(panel.assetMenu === null, "no menu before it is first used")
        actedSpy.target = panel.grid
        focusGrid(panel)
        select(panel, [0, 1])

        // A right click on a tile not selected selects it alone.
        const t3 = panel.grid.itemAtIndex(3)
        actedSpy.clear()
        mouseClick(t3, t3.width / 2, t3.height / 3, Qt.RightButton)
        tryVerify(() => panel.assetMenu && panel.assetMenu.opened, 2000, "a right click opens it")
        compare(actedSpy.count, 1, "as a tap does, the grid says the user acted")
        compare(panel.grid.selectedRefs(), [ref("a0003")])
        compare(panel.assetMenu.ref, ref("a0003"))
        keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.assetMenu.visible, 2000)
        tryVerify(() => panel.grid.activeFocus, 2000, "the keyboard is back on the grid")

        // On a selected tile it keeps the selection.
        select(panel, [0, 1])
        const t1 = panel.grid.itemAtIndex(1)
        mouseClick(t1, t1.width / 2, t1.height / 3, Qt.RightButton)
        tryVerify(() => panel.assetMenu.opened, 2000)
        compare(panel.grid.selectedRefs(), [ref("a0000"), ref("a0001")])
        compare(panel.assetMenu.ref, ref("a0001"))
        compare(panel.assetMenu.refs, [ref("a0000"), ref("a0001")])
        closeMenu(panel)

        // The Menu key and Shift+F10 at the current tile.
        focusGrid(panel)
        panel.grid.selectRow(2, "only")
        actedSpy.clear()
        keyClick(Qt.Key_Menu)
        tryVerify(() => panel.assetMenu.opened, 2000, "the Menu key opens it")
        compare(actedSpy.count, 1)
        compare(panel.assetMenu.ref, ref("a0002"))
        keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.assetMenu.visible, 2000)
        tryVerify(() => panel.grid.activeFocus, 2000)
        keyClick(Qt.Key_F10)
        wait(50)
        verify(!panel.assetMenu.visible, "F10 alone opens no menu")
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        tryVerify(() => panel.assetMenu.opened, 2000, "Shift+F10 opens it")
        compare(panel.assetMenu.ref, ref("a0002"))
        closeMenu(panel)
    }

    // Windows' Shift+F10 isn't a key press in the app: Qt hands the window a keyboard context menu
    // event (TestInput.keyboardContextMenu). It opens one menu, at the current tile.
    function test_shift_f10_as_windows_sends_it_opens_one_menu() { // spec: APP-156, APP-147
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(4), true)
        focusGrid(panel)
        panel.grid.selectRow(2, "only")
        menuSpy.target = panel.grid
        menuSpy.clear()
        TestInput.keyboardContextMenu(panel.Window.window)
        tryVerify(() => panel.assetMenu && panel.assetMenu.opened, 2000, "the keyboard context menu event opens it")
        compare(panel.assetMenu.ref, ref("a0002"), "at the current tile")
        wait(200)
        compare(menuSpy.count, 1, "one menu")
        closeMenu(panel)
    }

    // The real Shift+F10 on Windows, message by message: Shift's press; F10's press, which Qt leaves
    // to DefWindowProc (no shortcut asks for Shift+F10) and DefWindowProc answers with a keyboard
    // WM_CONTEXTMENU, which opens the menu; then F10's release, which Qt also leaves to DefWindowProc
    // (it kept no record of the press): DefWindowProc would take it as F10 pressed and released and
    // send SC_KEYMENU, putting the window in menu mode, which eats the next Escape (browser-check
    // run 6). So that release goes no further; then Shift's release, and Escape closes the menu.
    function test_shift_f10_then_escape_closes_the_menu() { // spec: APP-156, APP-147
        const WM_KEYDOWN = 0x100, WM_KEYUP = 0x101, WM_SYSKEYDOWN = 0x104, WM_SYSKEYUP = 0x105
        const WM_CONTEXTMENU = 0x7b, VK_SHIFT = 0x10, VK_F10 = 0x79
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(4), true)
        focusGrid(panel)
        panel.grid.selectRow(2, "only")
        menuSpy.target = panel.grid
        menuSpy.clear()
        const w = panel.Window.window
        verify(!TestInput.nativeMessage(w, WM_KEYDOWN, VK_SHIFT, 0), "Shift's press goes on")
        verify(!TestInput.nativeMessage(w, WM_SYSKEYDOWN, VK_F10, 0), "F10's press goes on")
        verify(!TestInput.nativeMessage(w, WM_CONTEXTMENU, 0, -1), "the keyboard WM_CONTEXTMENU goes on")
        TestInput.keyboardContextMenu(w)
        tryVerify(() => panel.assetMenu && panel.assetMenu.opened, 2000, "the keyboard context menu event opens it")
        verify(TestInput.nativeMessage(w, WM_SYSKEYUP, VK_F10, 0),
               "F10's release after the menu it opened goes no further (no SC_KEYMENU, no menu mode)")
        verify(!TestInput.nativeMessage(w, WM_KEYUP, VK_SHIFT, 0), "Shift's release goes on")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.assetMenu.visible, 2000, "Escape closes the menu")
        compare(menuSpy.count, 1, "one menu")
        // F10 alone, and the Menu key, are left as they were: their releases go on.
        verify(!TestInput.nativeMessage(w, WM_SYSKEYDOWN, VK_F10, 0), "F10's press goes on")
        verify(!TestInput.nativeMessage(w, WM_SYSKEYUP, VK_F10, 0), "F10's release with no menu goes on")
        verify(!TestInput.nativeMessage(w, WM_KEYDOWN, 0x5d, 0), "the Menu key's press goes on")
        verify(!TestInput.nativeMessage(w, WM_KEYUP, 0x5d, 0), "the Menu key's release goes on")
    }

    // ---- Copy, Copy reference and drag-out (APP-068 to APP-070) -------------------------------

    // A left-button mouse drag from (`x`, `y`) in `item` by (`dx`, `dy`), in steps.
    function dragBy(item, x, y, dx, dy, modifiers) {
        mousePress(item, x, y, Qt.LeftButton, modifiers || Qt.NoModifier)
        const steps = 8
        for (let i = 1; i <= steps; ++i) {
            mouseMove(item, x + dx * i / steps, y + dy * i / steps, -1, Qt.LeftButton)
            wait(10)
        }
        mouseRelease(item, x + dx, y + dy, Qt.LeftButton, modifiers || Qt.NoModifier)
    }

    function test_menu_copy_and_copy_reference() { // spec: APP-068
        const core = makeCore()
        Exports.dir = TestFiles.newDir("exports")
        const all = [Shapes.assetSummary("p", "s0000", {approved_version: "1.2.0"})].concat(plain(2))
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        let menu = menuAtCurrent(panel)
        compare(entries(menu)[2], "Copy", "one asset with an approved version")
        menu.copyItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(callsOf(core, "asset.get_version").map(c => c.args), [{project: "p", asset_id: "s0000", version: "1.2.0"}],
                "the approved version is read")

        select(panel, [0, 2])
        menu = menuAtCurrent(panel)
        menu.copyReferenceItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(line(panel), "Copied 2 references.")
        compare(Clipboard.formats(), ["text/plain"])
        Exports.dir = ""
    }

    // "Copying…" is taken back only while the line still shows it: a message said meanwhile stays.
    function test_copying_is_taken_back_only_while_it_shows() { // spec: APP-068
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(2), true)
        let copyOut = null
        for (let i = 0; i < panel.data.length; ++i)
            if (panel.data[i] && typeof panel.data[i].unsaid === "function")
                copyOut = panel.data[i]
        verify(copyOut, "the panel's CopyOut")
        copyOut.said("Copying…", false)
        compare(line(panel), "Copying…")
        copyOut.unsaid("Copying…")
        compare(line(panel), "", "taken back while it shows")
        copyOut.said("Copying…", false)
        panel.sources.message = "Another message."
        copyOut.unsaid("Copying…")
        compare(line(panel), "Another message.", "a message said meanwhile stays")
    }

    // A mouse drag on a tile drags that tile's asset (selected alone first) and doesn't scroll the
    // grid; a click, Ctrl+click, Shift+click and a right click still do what they did.
    function test_a_mouse_drag_on_a_tile_drags_its_asset() { // spec: APP-070, APP-147
        const core = makeCore()
        Exports.dir = TestFiles.newDir("exports")
        Clipboard.runDrags = false
        const s = (id, over) => Shapes.assetSummary("p", id, over)
        const all = plain(60).map((a, i) => i === 13 ? s("s0013", {approved_version: "1.0.0"}) : a)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        const g = panel.grid
        focusGrid(panel)
        verify(g.contentHeight > g.height * 2, "the grid scrolls")
        g.contentY = g.cellHeight
        g.selectRow(0, "only")
        const y0 = g.contentY
        const tile = g.itemAtIndex(13)
        verify(tile, "the tile is made")
        const d = Qt.styleHints.startDragDistance
        dragBy(tile, tile.width / 2, tile.height / 3, 0, -(d * 4 + 20))
        compare(g.contentY, y0, "the grid didn't flick")
        compare(g.selectedRefs(), [ref("s0013")], "the dragged tile is selected alone")
        tryVerify(() => callsOf(core, "asset.get_version").length === 1, 2000, "its approved version is read")
        compare(lastArgs(core, "asset.get_version"), {project: "p", asset_id: "s0013", version: "1.0.0"})

        // A tile with nothing signed off: its words on the line, nothing asked.
        const other = g.itemAtIndex(14)
        dragBy(other, other.width / 2, other.height / 3, d * 3 + 10, 0)
        compare(g.selectedRefs(), [ref("a0014")])
        tryCompare(panel.sources, "message", "Nothing is signed off yet.")
        compare(callsOf(core, "asset.get_version").length, 1)
        compare(g.contentY, y0)

        // Clicks are as they were.
        const t12 = g.itemAtIndex(12)
        mouseClick(t12, t12.width / 2, t12.height / 3)
        compare(g.selectedRefs(), [ref("a0012")], "a click selects")
        mouseClick(tile, tile.width / 2, tile.height / 3, Qt.LeftButton, Qt.ControlModifier)
        compare(g.selectedRefs(), [ref("a0012"), ref("s0013")], "Ctrl+click adds")
        mouseClick(other, other.width / 2, other.height / 3, Qt.LeftButton, Qt.ShiftModifier)
        compare(g.selectedRefs().length, 2, "Shift+click selects the range from the anchor")
        verify(g.isSelected(ref("a0014")))
        mouseClick(t12, t12.width / 2, t12.height / 3, Qt.RightButton)
        tryVerify(() => panel.assetMenu && panel.assetMenu.opened, 2000, "a right click opens the menu")
        closeMenu(panel)
        compare(g.contentY, y0)
        Exports.dir = ""
    }

    // A mouse drag is a drag-out, never a flick (the grid's `acceptedButtons: Qt.NoButton`): one
    // where no tile is, on a grid scrolled to its end, leaves the grid where it is.
    function test_a_mouse_drag_off_the_tiles_leaves_the_grid_where_it_is() { // spec: APP-070, APP-147
        const core = makeCore()
        const panel = makePanel(core)
        const g = panel.grid
        tryVerify(() => g.width > g.cellWidth, 2000)
        const cols = Math.floor(g.width / g.cellWidth)
        loadPanel(core, panel, plain(cols * 12 + 1), true)
        focusGrid(panel)
        verify(g.contentHeight > g.height * 2, "the grid scrolls")
        // The last tile current: the grid is scrolled to its end.
        g.setCurrent(g.count - 1)
        wait(50)
        const y0 = g.contentY
        verify(y0 > g.originY, "scrolled to the end")
        // The last row holds one tile: its right end is empty.
        const last = g.itemAtIndex(g.count - 1)
        const x = g.width - g.cellWidth / 2
        const y = last.mapToItem(g, 0, last.height / 2).y
        verify(g.indexAt(x + g.contentX, y + g.contentY) < 0, "no tile there")
        let dragged = false
        const seen = () => { dragged = dragged || g.dragging || g.moving }
        g.draggingChanged.connect(seen)
        g.movingChanged.connect(seen)
        dragBy(g, x, y, 0, g.cellHeight * 2)
        g.draggingChanged.disconnect(seen)
        g.movingChanged.disconnect(seen)
        verify(!dragged, "the mouse doesn't move the grid")
        compare(g.contentY, y0)
        compare(callsOf(core, "asset.get_version").length, 0)
    }

    // Only a left-button mouse drag drags a tile out: a right-button drag and a touch drag don't.
    function test_only_a_left_mouse_drag_drags_a_tile() { // spec: APP-070, APP-147
        const core = makeCore()
        Exports.dir = TestFiles.newDir("exports")
        Clipboard.runDrags = false
        const s = (id, over) => Shapes.assetSummary("p", id, over)
        const all = plain(6).map((a, i) => i === 1 ? s("s0001", {approved_version: "1.0.0"}) : a)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        const g = panel.grid
        focusGrid(panel)
        const tile = g.itemAtIndex(1)
        verify(tile)
        let dragged = 0
        const count = () => ++dragged
        g.tileDragged.connect(count)
        const d = Qt.styleHints.startDragDistance
        const x = tile.width / 2
        const y = tile.height / 3
        mousePress(tile, x, y, Qt.RightButton)
        for (let i = 1; i <= 8; ++i) {
            mouseMove(tile, x + (d * 4 + 20) * i / 8, y, -1, Qt.RightButton)
            wait(10)
        }
        mouseRelease(tile, x + d * 4 + 20, y, Qt.RightButton)
        compare(dragged, 0, "a right-button drag drags nothing")
        if (panel.assetMenu && panel.assetMenu.opened)
            closeMenu(panel)
        const w = tile.Window.window
        const at = tile.mapToItem(null, x, y)
        touchEvent(w).press(0, w.contentItem, at.x, at.y).commit()
        for (let i = 1; i <= 8; ++i) {
            touchEvent(w).move(0, w.contentItem, at.x + (d * 4 + 20) * i / 8, at.y).commit()
            wait(10)
        }
        touchEvent(w).release(0, w.contentItem, at.x + d * 4 + 20, at.y).commit()
        compare(dragged, 0, "a touch drag drags nothing")
        compare(callsOf(core, "asset.get_version").length, 0)
        // The left button does.
        dragBy(tile, x, y, d * 4 + 20, 0)
        compare(dragged, 1)
        g.tileDragged.disconnect(count)
        tryVerify(() => callsOf(core, "asset.get_version").length === 1, 2000)
        Exports.dir = ""
    }

    // A drag on a take starts nothing: it says a take can't be copied.
    function test_a_drag_on_a_take_says_why() { // spec: APP-068, APP-070
        const core = makeCore()
        Exports.dir = TestFiles.newDir("exports")
        Clipboard.runDrags = false
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1, approved_version: "1.0.0"})].concat(plain(5))
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        openStack(core, panel, 0, "hero", 2, false)
        const take2 = panel.takeStack.itemForTake(2)
        verify(take2, "take 2")
        const d = Qt.styleHints.startDragDistance
        dragBy(take2, take2.width / 2, take2.height / 3, 0, d * 3 + 10)
        tryCompare(panel.sources, "message", "A take can't be copied. Sign it off first.")
        compare(callsOf(core, "asset.get_version").length, 0, "nothing dragged")
        compare(panel.grid.selectedRefs(), [ref("hero")], "the selection stays")
        verify(panel.takeStack.open, "the stack stays open")
        compare(panel.takeStack.currentTake, 1, "the drag isn't a tap")
        Exports.dir = ""
    }

    // A right click on a take is the stack's asset's: the menu is for it, the selection stays, the
    // stack stays open, and the tile under the take gets nothing.
    function test_a_right_click_on_a_take_is_the_stacks_asset() { // spec: APP-147, APP-156
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1})].concat(plain(5))
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        select(panel, [3, 0])
        openStack(core, panel, 0, "hero", 3, true)
        const take2 = panel.takeStack.itemForTake(2)
        verify(take2, "take 2")
        const p = take2.mapToItem(panel.grid, take2.width / 2, take2.height / 3)
        const under = panel.grid.indexAt(p.x + panel.grid.contentX, p.y + panel.grid.contentY)
        verify(under > 0 && under !== 3, "take 2 lies over another tile, not selected: " + under)
        mouseClick(take2, take2.width / 2, take2.height / 3, Qt.RightButton)
        tryVerify(() => panel.assetMenu && panel.assetMenu.opened, 2000, "the menu opens")
        compare(panel.assetMenu.ref, ref("hero"), "the stack's asset's menu")
        compare(panel.grid.selectedRefs(), [ref("hero"), ref("a0002")], "the selection stays")
        compare(panel.assetMenu.refs, [ref("hero"), ref("a0002")])
        verify(panel.takeStack.open, "the stack stays open")
        compare(panel.grid.expandedRef, ref("hero"))
        compare(panel.grid.currentIndex, 0, "the tile beneath isn't current")
        verify(!panel.grid.isSelected(panel.grid.refAt(under)), "nor selected")
        closeMenu(panel)
    }

    // The Menu key with the current tile scrolled out of view brings it back, then opens the menu.
    function test_the_menu_key_on_a_tile_out_of_view() { // spec: APP-147, APP-156
        const core = makeCore()
        const all = plain(150)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        panel.grid.positionViewAtEnd()
        tryVerify(() => panel.grid.itemAtIndex(1) === null, 2000, "the current tile is out of view")
        keyClick(Qt.Key_Menu)
        tryVerify(() => panel.assetMenu && panel.assetMenu.opened, 2000, "the menu opens")
        compare(panel.assetMenu.ref, ref("a0001"))
        verify(panel.grid.itemAtIndex(1) !== null, "the current tile is in view")
        closeMenu(panel)
    }

    // The menu closes when what it was opened on goes away, and an entry chosen after sends nothing.
    function test_the_menu_closes_when_its_assets_go_away() { // spec: APP-147, CORE-170
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")

        // The source changes.
        let menu = menuAtCurrent(panel)
        panel.chooseSource("inbox")
        tryVerify(() => !menu.visible, 2000, "closed on a change of source")
        menu.deprecateItem.triggered()
        compare(callsOf(core, "asset.deprecate").length, 0, "no call after the source changed")

        // The connection leaves ready.
        panel.chooseSource("all")
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        menu = menuAtCurrent(panel)
        core.connection = "connecting"
        tryVerify(() => !menu.visible, 2000, "closed when the connection leaves ready")
        core.connection = "ready"
        menu.deprecateItem.triggered()
        compare(callsOf(core, "asset.deprecate").length, 0, "no call after the connection came back")

        // The workspace changes.
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        menu = menuAtCurrent(panel)
        core.workspace = {id: "ws2", path: "D:/art/quay"}
        tryVerify(() => !menu.visible, 2000, "closed on a change of workspace")
        menu.deprecateItem.triggered()
        menu.trashItem.triggered()
        compare(callsOf(core, "asset.deprecate").length + callsOf(core, "asset.trash").length, 0,
                "no call after the workspace changed")
    }

    function test_menu_items_by_state() { // spec: APP-147, CORE-155, CORE-157, CORE-170, APP-068
        const core = makeCore()
        const s = (id, over) => Shapes.assetSummary("p", id, over)
        const all = [s("a0000"), s("a0001"), s("d0002", {status: "deprecated"}), s("d0003", {status: "deprecated"})]
        const panel = makePanel(core)
        panel.filters = {deprecated: "show"}
        loadPanel(core, panel, all)
        focusGrid(panel)

        // Collections not read yet: the submenu says so and offers nothing.
        panel.grid.selectRow(0, "only")
        let menu = menuAtCurrent(panel)
        compare(entries(menu), ["Open in Review", "Add to collection", "Copy (off)", "Copy reference",
                                "Deprecate", "Move to trash"], "one asset, nothing signed off")
        compare(entries(menu.collectionsMenu), ["The collections aren't read yet. (off)"])
        closeMenu(panel)

        // Read: the quick collection first, then each collection; no saved search, no "New collection".
        answerLists(core)
        tryVerify(() => panel.sources.collectionsRead, 2000)
        menu = menuAtCurrent(panel)
        compare(entries(menu.collectionsMenu), ["Quick collection", "Moodboard"])
        closeMenu(panel)

        // Several, none deprecated.
        select(panel, [0, 1])
        menu = menuAtCurrent(panel)
        compare(entries(menu), ["Open in Review", "Add to collection", "Copy (off)", "Copy reference",
                                "Deprecate", "Move to trash"], "several")
        closeMenu(panel)

        // All deprecated: its undo.
        select(panel, [2, 3])
        menu = menuAtCurrent(panel)
        compare(menu.itemAt(4).text, "Undo deprecate")
        menu.deprecateItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(callsOf(core, "asset.deprecate").map(c => c.args),
                [{project: "p", asset_id: "d0002", deprecated: false}, {project: "p", asset_id: "d0003", deprecated: false}])
        // Answered (the rows still show them deprecated: no event yet), so nothing holds a call back.
        for (const c of open(core, "asset.deprecate"))
            core.respond(c.id, Shapes.tool({status: "active"}))

        // A mix: Deprecate, for those not deprecated yet.
        select(panel, [1, 2])
        menu = menuAtCurrent(panel)
        compare(menu.itemAt(4).text, "Deprecate")
        menu.deprecateItem.triggered()
        tryVerify(() => !menu.visible, 2000)
        compare(open(core, "asset.deprecate").map(c => c.args), [{project: "p", asset_id: "a0001", deprecated: true}],
                "only the one not deprecated")
        compare(callsOf(core, "asset.deprecate").length, 3)
        core.respond(open(core, "asset.deprecate")[0].id, Shapes.tool({status: "deprecated"}))

        // Not connected: every entry that writes is off.
        core.connection = "connecting"
        menu = menuAtCurrent(panel)
        compare(entries(menu), ["Open in Review", "Add to collection", "Copy (off)", "Copy reference",
                                "Deprecate (off)", "Move to trash (off)"], "Copy reference needs no core")
        compare(entries(menu.collectionsMenu), ["Quick collection (off)", "Moodboard (off)"])
        closeMenu(panel)
        core.connection = "ready"
    }

    function test_menu_entries_act() { // spec: APP-147, CORE-155, CORE-157, ARCH-052
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        select(panel, [0, 2])

        // Open in Review: the tile it was opened on, in the grid view.
        let menu = menuAtCurrent(panel)
        menu.openInReviewItem.triggered()
        compare(panel.shell.opened, [{id: "review", method: "showView", arg: {ref: ref("a0002"), view: "grid"}, focus: true}])

        // Add to collection: one call for the selection.
        menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        compare(lastArgs(core, "collection.save"), {id: c1, add: ["p/a0000", "p/a0002"]})
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.collection(c1, "Moodboard")))
        compare(line(panel), "Added 2 to “Moodboard”.")

        // Move to trash: one call each; each waits for its confirmation, which the shared dialog
        // shows (the Confirmations panel), one after another.
        menu = menuAtCurrent(panel)
        menu.trashItem.triggered()
        let trash = open(core, "asset.trash")
        compare(trash.map(c => c.args), [{project: "p", asset_id: "a0000"}], "one at a time")
        core.respond(trash[0].id, Shapes.pendingConfirmation("cf_1", "ik_1"))
        compare(panel.shell.opened.slice(1), [{id: "confirmations", method: "showConfirmation", arg: "cf_1", focus: true}])
        // Approved: sent again once with its token, then trashed; then the next asks.
        core.emit("confirmations", "event", Shapes.confirmationEvent("answered", Shapes.confirmation("cf_1", "asset.trash", "2026-12-07T00:00:00Z", {state: "approved"})))
        compare(core.resends.length, 1)
        core.respond(trash[0].id, Shapes.trashed("tr_1"))
        trash = open(core, "asset.trash")
        compare(trash.map(c => c.args), [{project: "p", asset_id: "a0002"}])
        core.respond(trash[0].id, Shapes.pendingConfirmation("cf_2", "ik_2"))
        compare(panel.shell.opened.slice(2), [{id: "confirmations", method: "showConfirmation", arg: "cf_2", focus: true}])
        // Denied: one line.
        core.emit("confirmations", "event", Shapes.confirmationEvent("answered", Shapes.confirmation("cf_2", "asset.trash", "2026-12-07T00:00:00Z", {state: "denied"})))
        compare(line(panel), "1 edit wasn't applied: The confirmation was denied.")
        compare(open(core, "asset.trash").length, 0)
    }

    // Which workspace a ref is of (Refs.js): a ref that names none may be written anywhere; one
    // that names a workspace, only while that workspace is shown. The legacy `ww://` spelling too.
    function test_a_refs_workspace_data() {
        const here = "0123456789abcdef"
        return [
            {tag: "this workspace", ref: "lil://" + here + "/p/a0000", id: here, want: true},
            {tag: "with a version and a hash", ref: "lil://" + here + "/p/a0000@1.0.0#sha256=" + "e".repeat(64), id: here, want: true},
            {tag: "another workspace", ref: "lil://fedcba9876543210/p/a0000", id: here, want: false},
            {tag: "legacy spelling, this workspace", ref: "ww://" + here + "/p/a0000", id: here, want: true},
            {tag: "legacy spelling, another workspace", ref: "ww://fedcba9876543210/p/a0000", id: here, want: false},
            {tag: "a workspace while none is shown", ref: "lil://" + here + "/p/a0000", id: "", want: false},
            {tag: "an Inbox import id", ref: "in_0123456789abcdef", id: here, want: true},
            {tag: "an Inbox import id while none is shown", ref: "in_0123456789abcdef", id: "", want: true},
            {tag: "empty", ref: "", id: here, want: true},
            {tag: "another scheme", ref: "https://" + here + "/p/a0000", id: "", want: true}
        ]
    }

    function test_a_refs_workspace(data) { // spec: ARCH-030
        compare(Refs.ofWorkspace(data.ref, data.id), data.want)
    }

    // A switch to another workspace leaves nothing of the old one to write: the selection is
    // cleared at once (the grid's and the shell's); while the old rows are still listed, no key,
    // menu entry or take-stack key sends anything for them; once the new workspace's same-named
    // rows are listed nothing is selected. A reconnect to the same workspace keeps the selection.
    // The source is one every workspace has (All assets): a project's source goes with its
    // workspace's project list, and the selection with it.
    function test_a_switch_leaves_nothing_of_the_old_workspace_to_write() { // spec: APP-143, APP-145, ARCH-030
        const core = makeCore()
        const all = plain(3).concat([Shapes.assetSummary("p", "hero", {runs_waiting: 1})])
        const panel = makePanel(core)
        panel.chooseSource("all")
        loadPanel(core, panel, all, true)
        focusGrid(panel)
        select(panel, [0, 2])
        compare(panel.selection.refs, [ref("a0000"), ref("a0002")])

        // A reconnect to the same workspace: the selection stays.
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
        compare(panel.grid.selectedRefs(), [ref("a0000"), ref("a0002")], "kept through a reconnect")
        compare(panel.selection.refs, [ref("a0000"), ref("a0002")])

        // Another workspace: cleared at once, the old rows still listed.
        const there = "lil://fedcba9876543210/p/"
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        compare(panel.grid.selectedRefs(), [], "the grid's selection is cleared")
        compare(panel.selection.refs, [], "and the shell's")
        compare(panel.selection.active, "")
        compare(panel.grid.count, 4, "the old rows are still listed")
        // The source list reads the new workspace's collections (the old rows stay listed).
        tryVerify(() => {
            answerLists(core)
            return panel.sources.collectionsRead
        }, 5000, "the new workspace's collections are read")

        // The old rows selected again: the rating and label keys and B send nothing.
        focusGrid(panel)
        select(panel, [0, 2])
        keyClick(Qt.Key_3)
        keyClick(Qt.Key_6)
        keyClick(Qt.Key_B)
        // The menu on them: its writing entries are off, and chosen anyway they send nothing.
        let menu = menuAtCurrent(panel)
        verify(!menu.deprecateItem.enabled, "Deprecate is off")
        verify(!menu.trashItem.enabled, "Move to trash is off")
        verify(!menu.collectionsMenu.itemAt(0).enabled && !menu.collectionsMenu.itemAt(1).enabled, "no collection is offered")
        menu.deprecateItem.triggered()
        menu = menuAtCurrent(panel)
        menu.trashItem.triggered()
        menu = menuAtCurrent(panel)
        menu.collectionsMenu.itemAt(1).triggered()
        closeMenu(panel)
        // The take stack opened on an old tile: its flag keys send nothing.
        openStack(core, panel, 3, "hero", 2)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(writes(core), [], "nothing of the old workspace is written")

        // The new workspace's list, with the same names: nothing is selected, and a key sends nothing.
        const fresh = all.map(a => Object.assign({}, a, {ref: there + a.asset_id}))
        panel.assets.reload()
        tryVerify(() => {
            answerQueries(core, fresh)
            return panel.grid.refAt(0) === there + "a0000"
        }, 5000, "the new workspace's rows are listed")
        tryVerify(() => panel.grid.selectedRefs().length === 0, 1000,
                  "no same-named asset inherits the selection: " + panel.grid.selectedRefs())
        compare(panel.selection.refs, [])
        keyClick(Qt.Key_4)
        compare(writes(core), [], "still nothing")
    }

    function test_the_inbox_takes_no_key_and_no_menu() { // spec: APP-143, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, [], true)
        panel.chooseSource("inbox")
        // Not the count (500) nor the watch line's read (1).
        const pages = () => open(core, "inbox.list").filter(c => c.args.limit !== 500 && c.args.limit !== 1)
        tryVerify(() => pages().length > 0, 2000, "the Inbox is listed")
        for (const c of pages())
            core.respond(c.id, Shapes.inboxPage([Shapes.inboxEntry("i1", "a.png"), Shapes.inboxEntry("i2", "b.png")]))
        tryVerify(() => panel.grid.count === 2, 2000)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        // P and X are the Inbox's Keep and Dismiss (tst_inbox); every other key is inert.
        for (const k of [Qt.Key_U, Qt.Key_3, Qt.Key_0, Qt.Key_6, Qt.Key_B, Qt.Key_E, Qt.Key_C, Qt.Key_N])
            keyClick(k)
        compare(writes(core).length, 0, "no key sends anything")
        compare(panel.shell.opened.length, 0)
        compare(line(panel), "", "and says nothing")
        keyClick(Qt.Key_Menu)
        const t = panel.grid.itemAtIndex(1)
        mouseClick(t, t.width / 2, t.height / 3, Qt.RightButton)
        wait(100)
        verify(!panel.assetMenu || !panel.assetMenu.visible, "no menu opens")
    }

    function test_hostile_names_are_plain_text() { // spec: APP-156, ARCH-060
        const core = makeCore()
        const all = plain(2)
        const panel = makePanel(core)
        const hostile = "<b>Bold</b> \u202Egnp.exe " + "x".repeat(400)
        loadPanel(core, panel, all, [Shapes.quickCollection(), Shapes.collection(c1, hostile)])
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        const menu = menuAtCurrent(panel)
        const item = menu.collectionsMenu.itemAt(1)
        verify(item.text.indexOf("<b>Bold</b>") === 0, "shown as written: " + item.text.slice(0, 20))
        verify(item.text.indexOf("\u202E") < 0, "a direction override shown as a marker")
        verify(item.text.length < 200, "cut")
        compare(item.contentItem.textFormat, Text.PlainText)
        compare(item.contentItem.elide, Text.ElideRight)
        verify(menu.collectionsMenu.width < 600, "the submenu stays narrow: " + menu.collectionsMenu.width)
        item.triggered()
        core.respond(open(core, "collection.save")[0].id, Shapes.refusal("store.io", "<i>disk</i>\nfull \u202E"))
        verify(line(panel).indexOf("<i>disk</i>") > 0, line(panel))
        verify(line(panel).indexOf("\n") < 0 && line(panel).indexOf("\u202E") < 0, "one line, no override")
    }

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all, true)
        compare(walk.report(panel), [])
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        const menu = menuAtCurrent(panel)
        compare(LilShim.accessibleOf(menu.contentItem.parent).role, Accessible.PopupMenu)
        compare(LilShim.accessibleOf(menu.contentItem.parent).name, "Asset")
        compare(walk.report(menu.contentItem), [])
        verify(walk.interactiveCount(menu.contentItem) >= 4, "the walk saw the entries: " + walk.interactiveCount(menu.contentItem))
        // The submenu from the keyboard: Down to it, Right opens it.
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Right)
        tryVerify(() => menu.collectionsMenu.opened, 2000, "the submenu opens from the keyboard")
        compare(walk.report(menu.collectionsMenu.contentItem), [])
        keyClick(Qt.Key_Escape)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible, 2000)
        compare(walk.report(panel), [])
    }
}
