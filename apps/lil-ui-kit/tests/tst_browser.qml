// The Asset browser's first half (APP-147, APP-157, APP-143, APP-156; Appendix J "Asset browser"):
// the tile in each state of the mockup (OD-16's Tile A), from the core's own shapes (CoreShapes.js)
// through the real AssetListModel; the grid's keys and selection, written to the shell's Selection;
// quick look while Space is held; a tile's stack of the latest round's takes through the panel's
// one AssetDetail; names shown as plain text whatever they hold; the states in words; the open
// requests (`showAsset`, `setFilter`); reads that wait for the panel to be shown; the view kept in
// place across a reload; and the accessibility walk. The panel runs in a window of its own at the
// shell's 1280 x 800, on FakeCore.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "Browser"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"

    Component {
        id: fakeComponent
        FakeCore {
            project: "p"
            workspace: ({id: "ws1", path: "D:/art/harbor"})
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
            property bool shownAtStart: true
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
                shown: host.shownAtStart
            }
        }
    }

    // A grid alone on another source (the Inbox), for the untrusted tile.
    Component {
        id: inboxHostComponent
        Window {
            id: inboxHost
            required property var core
            readonly property alias grid: inboxGrid
            readonly property alias model: inboxModel
            width: 640
            height: 400
            visible: true
            color: Theme.bg

            AssetListModel {
                id: inboxModel
                core: inboxHost.core
                source: "inbox"
            }

            AssetGrid {
                id: inboxGrid
                anchors.fill: parent
                model: inboxModel
                tilePx: 160
            }
        }
    }

    // The glyphs the tile draws, measured with and without fallback fonts (as tst_controls2 does).
    FontMetrics {
        id: inter
        font.family: Theme.fontFamily
        font.pixelSize: 40
    }
    FontMetrics {
        id: interOrFallback
        font.family: Theme.fontFamily
        font.pixelSize: 40
        font.contextFontMerging: true
    }

    A11yWalk { id: walk }

    // The calls the test has answered, by id.
    property var answered: ({})

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function makeCore(over) {
        return fakeComponent.createObject(tc, over || {})
    }

    // The panel in its window, active, with a Selection; Thumbs on the same core.
    function makePanel(core, shownAtStart) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core, shownAtStart: shownAtStart !== false})
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window is active")
        return host.panel
    }

    function ref(id) {
        return ws + "p/" + id
    }

    // `n` plain assets of project p: a0, a1, ...
    function plain(n, prefix) {
        const list = []
        for (let i = 0; i < n; ++i)
            list.push(Shapes.assetSummary("p", (prefix || "a") + String(i).padStart(4, "0")))
        return list
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && !answered[c.id] && core.cancelled.indexOf(c.id) < 0)
    }

    function answer(core, c, outcome) {
        answered[c.id] = true
        return core.respond(c.id, outcome)
    }

    // Answers every open `assets.query` as the core would over `all`.
    function answerQueries(core, all) {
        let n = 0
        for (const c of open(core, "assets.query")) {
            if (answer(core, c, core.assetsQueryAnswer(c.args, all)))
                ++n
        }
        return n
    }

    // The panel listing `all` (the first page and any page asked since).
    function loadPanel(core, panel, all, expect) {
        tryVerify(() => {
            answerQueries(core, all)
            return panel.assets.loaded && (expect === undefined ? panel.grid.count >= Math.min(200, all.length)
                                                                : panel.grid.count === expect)
        }, 5000, "the first page is listed")
        wait(50)
        answerQueries(core, all)
    }

    // Every `asset.get` still open answered with `result` (an outcome).
    function answerGets(core, outcome) {
        let n = 0
        for (const c of open(core, "asset.get")) {
            if (answer(core, c, outcome))
                ++n
        }
        return n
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

    function shownItem(tile, name) {
        const f = find(tile, name)
        return f && f.visible ? f : null
    }

    function tileOf(panel, id) {
        const row = panel.assets.rowOf(ref(id))
        verify(row >= 0, id + " is listed")
        panel.grid.positionViewAtIndex(row, GridView.Contain)
        let t = null
        tryVerify(() => (t = panel.grid.itemAtIndex(row)) !== null, 2000, id + "'s tile is made")
        return t
    }

    function rows(panel, refs) {
        return refs.map(r => panel.assets.rowOf(r))
    }

    function focusGrid(panel) {
        panel.grid.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.grid.activeFocus, 2000, "the grid has the keyboard")
    }

    // ---- tests --------------------------------------------------------------------------------

    function test_tile_states() { // spec: APP-147, APP-165, CORE-156, CORE-170, CORE-179
        const core = makeCore()
        const s = (id, over) => Shapes.assetSummary("p", id, over)
        const all = [
            s("approved", {status: "approved", approved_version: "1.4.0", last_change: {to: "approved", by: "agent", utc: "2026-12-01T00:00:00Z"}}),
            s("blocked", {status: "blocked"}),
            s("deprecated", {status: "deprecated", approved_version: "2.0.0"}),
            s("in_review", {status: "in_review", runs_waiting: 2}),
            s("linked", {external: true}),
            s("notes", {open_notes: 3}),
            s("rated", {rating: 4, label: "green"}),
            s("repair", {needs_repair: true, repair: {kind: "moved"}}),
            s("stale", {status: "stale"}),
            s("working", {working_doc: true})
        ]
        const panel = makePanel(core)
        // Deprecated assets show only when asked for (CORE-170).
        panel.filters = {deprecated: "show"}
        loadPanel(core, panel, all, all.length)

        const approved = tileOf(panel, "approved")
        compare(shownItem(approved, "statusBadge").text, "approved")
        compare(shownItem(approved, "versionBadge").text, "v1.4.0")
        verify(!shownItem(approved, "runsBadge") && !shownItem(approved, "notesBadge"), "no counters")
        verify(!shownItem(approved, "untrustedBadge"), "an asset isn't untrusted")
        verify(approved.Accessible.name.indexOf("approved, version 1.4.0") >= 0, approved.Accessible.name)
        compare(approved.opacity, 1)

        const review = tileOf(panel, "in_review")
        compare(shownItem(review, "statusBadge").text, "in review")
        compare(shownItem(review, "runsBadge").text, "2")
        compare(shownItem(review, "runsBadge").Accessible.name, "2 rounds waiting")
        verify(shownItem(review, "stackButton"), "a tile with rounds waiting has its stack button")

        verify(shownItem(tileOf(panel, "stale"), "markStale"), "stale is marked")
        compare(shownItem(tileOf(panel, "stale"), "statusBadge").text, "stale")
        verify(shownItem(tileOf(panel, "blocked"), "markBlocked"), "blocked is marked")
        verify(shownItem(tileOf(panel, "working"), "markWorkingDoc"), "a working document is marked")
        verify(shownItem(tileOf(panel, "linked"), "markExternal"), "a linked outside file is marked")
        verify(shownItem(tileOf(panel, "repair"), "markRepair"), "needs repair is marked")
        for (const id of ["approved", "notes", "rated"])
            verify(!shownItem(tileOf(panel, id), "markStale") && !shownItem(tileOf(panel, id), "stackButton"), id + " has no marks")

        const notes = tileOf(panel, "notes")
        compare(shownItem(notes, "notesBadge").text, "3")
        compare(shownItem(notes, "notesBadge").Accessible.name, "3 open notes")

        const rated = tileOf(panel, "rated")
        compare(shownItem(rated, "ratingStars").text, "★★★★☆")
        compare(String(shownItem(rated, "labelDot").color), String(Theme.labelGreen))

        const deprecated = tileOf(panel, "deprecated")
        verify(deprecated.opacity < 1, "dimmed when deprecated")
        verify(deprecated.Accessible.name.indexOf("deprecated") >= 0, deprecated.Accessible.name)

        // The status log's `by`, in the tooltip and the description.
        panel.grid.hoveredIndex = panel.assets.rowOf(ref("approved"))
        verify(panel.grid.tooltip.text.indexOf("Status set by agent") >= 0, panel.grid.tooltip.text)
        compare(approved.Accessible.description, "Status set by agent")

        // Selected, with the keyboard's focus ring.
        focusGrid(panel)
        panel.grid.selectRow(panel.assets.rowOf(ref("rated")), "only")
        const ring = shownItem(tileOf(panel, "rated"), "selectionRing")
        verify(ring, "the selected tile is ringed")
        compare(String(ring.border.color), String(Theme.focus))

        // An Inbox item: "untrusted", no status and no version.
        const inbox = createTemporaryObject(inboxHostComponent, tc, {core: core})
        tryVerify(() => open(core, "inbox.list").length > 0, 3000, "the Inbox is read")
        answer(core, open(core, "inbox.list")[0], Shapes.inboxPage([Shapes.inboxEntry("imp_1", "render.png")]))
        let item = null
        tryVerify(() => (item = inbox.grid.itemAtIndex(0)) !== null, 3000, "the Inbox tile")
        verify(shownItem(item, "untrustedBadge"), "untrusted")
        verify(!shownItem(item, "statusBadge") && !find(item, "versionBadge"), "no status, no version")
        compare(shownItem(item, "nameText").text, "render.png")
        verify(item.Accessible.name.indexOf("untrusted") >= 0, item.Accessible.name)
    }

    function test_tile_marks_are_in_the_bundled_font() { // spec: APP-147, APP-012
        const inInter = glyph => {
            const text = "Hamburgefonstiv " + glyph
            return inter.advanceWidth(text) === interOrFallback.advanceWidth(text)
        }
        const missing = []
        for (const ch of "¶↗↻⊘!▶▼★☆·…")
            if (!inInter(ch))
                missing.push("U+" + ch.codePointAt(0).toString(16).toUpperCase() + " " + ch)
        compare(missing, [], "every mark is in Inter")
    }

    function test_arrow_home_end_page_keys() { // spec: APP-156, APP-147
        const core = makeCore()
        const all = plain(60)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const cols = g.columns
        verify(cols >= 3, "columns: " + cols)
        const page = Math.max(1, Math.floor(g.height / g.cellHeight)) * cols
        focusGrid(panel)
        const at = row => {
            compare(g.currentIndex, row)
            compare(panel.selection.refs, [ref(all[row].asset_id)])
            compare(panel.selection.active, ref(all[row].asset_id))
        }
        keyClick(Qt.Key_Right)
        at(0)
        keyClick(Qt.Key_Right)
        at(1)
        keyClick(Qt.Key_Down)
        at(1 + cols)
        keyClick(Qt.Key_Left)
        at(cols)
        keyClick(Qt.Key_Up)
        at(0)
        keyClick(Qt.Key_Up)
        at(0)
        keyClick(Qt.Key_End)
        at(59)
        keyClick(Qt.Key_Home)
        at(0)
        keyClick(Qt.Key_PageDown)
        at(page)
        keyClick(Qt.Key_PageUp)
        at(0)
        compare(panel.selection.source, "project:p")
        compare(panel.selection.rows.length, 1)
        compare(panel.selection.rows[0].asset_id, all[0].asset_id)
        // The grid is one tab stop: Tab leaves it.
        keyClick(Qt.Key_Tab)
        verify(!g.activeFocus, "Tab moves on")
    }

    function test_ctrl_and_shift_selection() { // spec: APP-145, APP-156
        const core = makeCore()
        const all = plain(30)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const refsOf = list => list.map(i => ref(all[i].asset_id))
        const click = (i, modifiers) => {
            const t = tileOf(panel, all[i].asset_id)
            mouseClick(t, t.width / 2, 30, Qt.LeftButton, modifiers || Qt.NoModifier)
        }
        click(2)
        compare(panel.selection.refs, refsOf([2]))
        compare(panel.selection.active, refsOf([2])[0])
        click(5, Qt.ControlModifier)
        compare(panel.selection.refs, refsOf([2, 5]))
        compare(panel.selection.active, refsOf([5])[0])
        click(2, Qt.ControlModifier)
        compare(panel.selection.refs, refsOf([5]))
        click(5)
        click(8, Qt.ShiftModifier)
        compare(panel.selection.refs, refsOf([5, 6, 7, 8]), "Shift selects from the anchor")
        compare(panel.selection.active, refsOf([8])[0])
        verify(g.activeFocus, "a click gives the grid the keyboard")
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        compare(panel.selection.refs, refsOf([5, 6, 7, 8, 9]))
        keyClick(Qt.Key_Left, Qt.ShiftModifier)
        keyClick(Qt.Key_Left, Qt.ShiftModifier)
        compare(panel.selection.refs, refsOf([5, 6, 7]))
        // Ctrl moves the current tile and leaves the selection; Ctrl+Space adds it or takes it out.
        keyClick(Qt.Key_Right, Qt.ControlModifier)
        keyClick(Qt.Key_Right, Qt.ControlModifier)
        compare(g.currentIndex, 9)
        compare(panel.selection.refs, refsOf([5, 6, 7]))
        keyClick(Qt.Key_Space, Qt.ControlModifier)
        compare(panel.selection.refs, refsOf([5, 6, 7, 9]))
        compare(panel.selection.active, refsOf([9])[0])
        keyClick(Qt.Key_Space, Qt.ControlModifier)
        compare(panel.selection.refs, refsOf([5, 6, 7]))
        verify(!panel.quickLook.open, "Ctrl+Space isn't quick look")
        verify(tileOf(panel, all[6].asset_id).selected && !tileOf(panel, all[9].asset_id).selected, "the tiles show it")
    }

    function test_space_quick_look_while_held() { // spec: APP-143, APP-038, APP-147
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        const shown = ref(all[1].asset_id)
        compare(panel.selection.active, shown)
        verify(!panel.detail.active, "no asset is followed before")
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open, "quick look shows while Space is held")
        compare(panel.quickLook.row.asset_id, all[1].asset_id)
        compare(find(panel.quickLook, "quickLookName").text.indexOf(all[1].asset_id), 0)
        compare(panel.detail.assetRef, shown)
        verify(panel.detail.active, "the one AssetDetail follows it")
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "it is read")
        compare(open(core, "asset.get")[0].args.asset_id, all[1].asset_id)
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", all[1].asset_id, {status: "approved", approved_version: "1.1.0"})))
        tryVerify(() => find(panel.quickLook, "quickLookName").text.indexOf("version 1.1.0") > 0, 2000,
                  "the read shows: " + find(panel.quickLook, "quickLookName").text)
        // The picture is one of the fixed large sizes (P4c-R14).
        const pic = find(panel.quickLook, "quickLookPicture")
        verify([1024, 2048, 4096].indexOf(pic.largePx) >= 0, "large size " + pic.largePx)
        tryVerify(() => core.calls.some(c => c.name === "app/thumbs.request" && c.args.large_px === pic.largePx), 2000,
                  "the large picture is asked of the thumbnail service")
        keyRelease(Qt.Key_Space)
        verify(!panel.quickLook.open, "released, it closes")
        verify(!panel.detail.active, "and the asset isn't followed any more")
        // Not while the search field has the keyboard: the space is text.
        panel.toolbar.searchField.forceActiveFocus()
        keyPress(Qt.Key_Space)
        verify(!panel.quickLook.open, "a space typed into the search field")
        keyRelease(Qt.Key_Space)
        compare(panel.toolbar.searchField.text, " ")
    }

    function test_stack_expands_into_the_latest_rounds_takes() { // spec: APP-147, APP-163, APP-161
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "hero", {runs_waiting: 1}),
                     Shapes.assetSummary("p", "a0002")]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const stack = panel.takeStack
        focusGrid(panel)
        // Return on a tile with no round waiting opens nothing.
        keyClick(Qt.Key_Right)
        compare(g.currentIndex, 0)
        keyClick(Qt.Key_Return)
        compare(g.expandedRef, "")
        verify(!stack.open, "no empty strip")
        // On the hero, Return opens its stack.
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        compare(g.expandedRef, ref("hero"))
        verify(stack.open && stack.visible, "the stack is open")
        verify(find(stack, "stackState").text.indexOf("Reading the takes") === 0, "reading, in words")
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the expanded asset is read")
        compare(core.subscribed.filter(t => t.startsWith("asset:")), ["asset:" + ref("hero")])
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        // assetGetResult's runs: rounds 1 and 2 signed off, round 3 open with takes 1 and 2.
        tryVerify(() => stack.round === 3, 2000, "the latest open round")
        compare(stack.takes.map(t => t.take), [1, 2])
        compare(stack.currentTake, 1)
        verify(stack.currentItem && stack.currentItem.objectName === "take1", "the current take's item")
        verify(stack.itemForTake(1).visible && stack.itemForTake(2).visible, "both takes show")
        verify(shownItem(stack.itemForTake(1), "takeFlag"), "take 1 is flagged (pick)")
        compare(shownItem(stack.itemForTake(1), "takeFlag").text, "pick")
        verify(!shownItem(stack.itemForTake(2), "takeFlag"), "take 2 isn't flagged")
        verify(!stack.itemForTake(3), "no take of another round")
        verify(stack.Accessible.name.indexOf("round 3") > 0, stack.Accessible.name)
        // The takes' thumbnails are asked for at the tile's tier.
        tryVerify(() => core.calls.some(c => c.name === "app/thumbs.request"
                                         && (c.args.items || []).some(i => i.path.indexOf("y.png") >= 0)), 2000,
                  "take 2's thumbnail is asked")
        keyClick(Qt.Key_Right)
        compare(stack.currentTake, 2)
        compare(stack.currentFile, "y.png")
        compare(g.currentIndex, 1, "Right moves in the stack, not the grid")
        keyClick(Qt.Key_Right)
        compare(stack.currentTake, 2)
        keyClick(Qt.Key_Left)
        compare(stack.currentTake, 1)
        keyClick(Qt.Key_Escape)
        compare(g.expandedRef, "")
        verify(!panel.detail.active, "closed, the asset isn't followed")
        compare(core.subscribed.filter(t => t.startsWith("asset:")), [])
        // Down closes it and moves as usual.
        keyClick(Qt.Key_Enter)
        verify(stack.open, "Enter opens it too")
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Down)
        compare(g.expandedRef, "")
        // With the mouse: the stack button opens and closes it; a click on a take makes it current.
        const hero = tileOf(panel, "hero")
        const button = find(hero, "stackButton")
        const p = button.mapToItem(hero, button.width / 2, button.height / 2)
        mouseClick(hero, p.x, p.y)
        compare(g.expandedRef, ref("hero"))
        compare(panel.selection.refs, [ref("hero")])
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "read again")
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        tryVerify(() => stack.round === 3, 2000, "the takes again")
        waitForRendering(panel.grid)
        const take2 = stack.itemForTake(2)
        mouseClick(take2, take2.width / 2, 20)
        compare(stack.currentTake, 2)
        verify(g.activeFocus, "a click in the stack gives the grid the keyboard")
        // The stack lies over the tile and its button: a click on its round label closes it.
        const label = find(stack, "roundLabel")
        mouseClick(label, label.width / 2, label.height / 2)
        compare(g.expandedRef, "")
        // So does a click on another tile (one the strip doesn't cover), which it selects.
        mouseClick(hero, p.x, p.y)
        compare(g.expandedRef, ref("hero"))
        const other = tileOf(panel, "a0000")
        mouseClick(other, other.width / 2, 30)
        compare(g.expandedRef, "")
        compare(panel.selection.refs, [ref("a0000")])
        // Escape with no stack open isn't the grid's.
        keyClick(Qt.Key_Escape)
        verify(g.activeFocus, "nothing moved")
    }

    function test_stack_read_failure_says_so_and_tries_again() { // spec: APP-147, APP-156
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "read")
        answerGets(core, Shapes.refusal("store.io", "The disk said no."))
        const state = find(panel.takeStack, "stackState")
        tryVerify(() => state.text.indexOf("The takes couldn't be read: The disk said no.") === 0, 2000, state.text)
        const retry = find(panel.takeStack, "stackTryAgain")
        verify(retry.visible, "Try again")
        waitForRendering(panel.grid)
        mouseClick(retry)
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "read again")
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        tryVerify(() => panel.takeStack.round === 3, 2000, "the takes show")
        compare(walk.report(panel), [])
    }

    function test_hostile_names_are_plain_text() { // spec: APP-156, ARCH-060
        const before = TestFiles.networkRequests()
        const core = makeCore()
        const markup = "<b>bold</b><img src=\"http://127.0.0.1:9/x.png\">"
        // A row by its asset_id (these ids hold a "/", so no ref of them parses).
        const rowById = id => {
            for (let i = 0; i < panel.grid.count; ++i)
                if (panel.grid.roleAt(i, 2) === id)
                    return i
            return -1
        }
        const long = "x".repeat(2000)
        const rtl = "abc\u202Egnp.exe"
        const all = [Shapes.assetSummary("p", markup, {last_change: {to: "draft", by: "<i>agent</i>", utc: "2026-12-01T00:00:00Z"}}),
                     Shapes.assetSummary("p", long), Shapes.assetSummary("p", rtl)]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const tile = i => { panel.grid.positionViewAtIndex(i, GridView.Contain); return panel.grid.itemAtIndex(i) }
        for (let i = 0; i < 3; ++i) {
            const name = find(tile(i), "nameText")
            compare(name.textFormat, Text.PlainText)
            compare(name.lineCount, 1, "one line")
        }
        const m = find(tile(rowById(markup)), "nameText")
        compare(m.text, markup, "markup shows as written")
        const l = find(tile(rowById(long)), "nameText")
        verify(l.text.length <= 200 && l.text.endsWith("…"), "cut: " + l.text.length)
        verify(l.truncated, "and elided")
        const r = find(tile(rowById(rtl)), "nameText")
        verify(r.text.indexOf("⟨U+202E⟩") > 0, "the direction override is shown, not obeyed: " + r.text)
        verify(r.text.indexOf("\u202E") < 0)
        // The tooltip is plain text too.
        panel.grid.hoveredIndex = rowById(markup)
        const tip = panel.grid.tooltip
        verify(tip.text.indexOf(markup) === 0 && tip.text.indexOf("<i>agent</i>") > 0, tip.text)
        compare(tip.contentItem.textFormat, Text.PlainText)
        // A filter value as a chip.
        panel.setFilter({field: "tags", value: "<u>tag</u>"}, false)
        const chip = find(panel.toolbar, "filterChip_tags")
        verify(chip && chip.text === "Tag: <u>tag</u>", chip ? chip.text : "no chip")
        wait(300)
        compare(TestFiles.networkRequests(), before, "nothing loaded the <img>")
    }

    function test_states_in_words() { // spec: APP-157, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const state = panel.stateLine
        tryVerify(() => open(core, "assets.query").length > 0, 2000, "asked")
        compare(state.text, "Reading the assets…")
        // Empty.
        answerQueries(core, [])
        tryVerify(() => state.text === "Nothing here yet.", 2000, state.text)
        // A failed read with nothing to show, and Try again.
        panel.setFilter({field: "status", value: "approved"}, false)
        tryVerify(() => open(core, "assets.query").some(c => c.args.status === "approved"), 2000, "asked again")
        for (const c of open(core, "assets.query"))
            answer(core, c, Shapes.refusal("store.io", "The index is busy."))
        tryVerify(() => state.text === "The assets couldn't be read: The index is busy.", 2000, state.text)
        const retry = find(panel, "browserTryAgain")
        verify(retry.visible, "Try again")
        mouseClick(retry)
        tryVerify(() => open(core, "assets.query").length > 0, 2000, "asked again")
        answerQueries(core, [])
        tryVerify(() => state.text === "Nothing here matches the filters.", 2000, state.text)
        // Stale rows: the connection is lost.
        panel.removeFilter("status")
        loadPanel(core, panel, plain(5))
        verify(!panel.staleLine.visible, "fresh")
        core.connection = "reconnecting"
        tryVerify(() => panel.staleLine.visible, 2000, "stale")
        compare(state.text, "", "the rows stay")
        core.connection = "ready"
        // No project.
        core.project = ""
        tryVerify(() => state.text === "Choose a project in the top bar to see its assets.", 2000, state.text)
        // No workspace.
        core.workspace = null
        tryVerify(() => state.text === "Open a workspace to browse its assets.", 2000, state.text)
    }

    function test_show_asset_and_set_filter() { // spec: APP-145, APP-111, APP-157
        const core = makeCore()
        const all = plain(150)
        const panel = makePanel(core)
        // Asked before the list has loaded: done once it has.
        panel.showAsset(ref(all[120].asset_id), true)
        loadPanel(core, panel, all)
        tryVerify(() => panel.grid.currentIndex === 120, 2000, "shown once loaded")
        compare(panel.selection.refs, [ref(all[120].asset_id)])
        verify(panel.grid.activeFocus, "with focus")
        const t = panel.grid.itemAtIndex(120)
        verify(t && t.y + t.height > panel.grid.contentY && t.y < panel.grid.contentY + panel.grid.height, "in view")
        // A ref from before a seal finds the same row.
        panel.showAsset(ref(all[3].asset_id) + "@1.0.0", false)
        compare(panel.grid.currentIndex, 3)
        // An asset the source doesn't list: the Inspector shows it, the grid stays.
        const other = ws + "q/elsewhere"
        panel.showAsset(other, false)
        compare(panel.selection.active, other)
        compare(panel.selection.refs, [ref(all[3].asset_id)])
        compare(panel.grid.currentIndex, 3)

        // Filters (openPanelOn calls content[method](arg, focus)).
        const queries = () => core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1)
        const asked = queries().length
        panel["setFilter"]({field: "status", value: "in_review"}, true)
        tryVerify(() => queries().length === asked + 1, 2000, "the source is read with the filter")
        compare(queries()[asked].args.status, "in_review")
        compare(queries()[asked].args.project, "p")
        answerQueries(core, all.slice(0, 4))
        panel.setFilter({field: "tags", value: "sea"}, false)
        panel.setFilter({field: "rating_min", value: 3}, false)
        panel.setFilter({field: "label", value: "red"}, false)
        panel.setFilter({field: "flag", value: "pick"}, false)
        panel.setFilter({field: "type", value: "image"}, false)
        const last = () => queries()[queries().length - 1].args
        tryVerify(() => last().type === "image", 2000, "read with the last filter")
        const a = last()
        compare([a.status, a.tags, a.rating_min, a.label, a.flag, a.type], ["in_review", ["sea"], 3, ["red"], ["pick"], "image"],
                "each replaces its filter on the source")
        panel.setFilter({field: "status", value: "approved"}, false)
        tryVerify(() => queries()[queries().length - 1].args.status === "approved", 2000, "replaced")
        answerQueries(core, [])
        // The current project does nothing; another is ignored.
        const n = queries().length
        panel.setFilter({field: "project", value: "p"}, false)
        panel.setFilter({field: "project", value: "q"}, false)
        wait(100)
        compare(queries().length, n, "no read")
        compare(panel.source, "project:p")
        // A chip removes its filter.
        find(panel.toolbar, "filterChip_status").removeRequested()
        tryVerify(() => queries().length > n && queries()[queries().length - 1].args.status === undefined, 2000, "removed")
    }

    function test_reads_wait_for_shown() { // spec: APP-138, APP-147
        const core = makeCore()
        const panel = makePanel(core, false)
        wait(300)
        compare(core.calls.filter(c => c.name === "assets.query" || c.name === "asset.get").length, 0, "nothing read")
        compare(core.subscribed.filter(t => t !== "thumbs"), [], "no topic followed (but the thumbnail service's)")
        panel.shown = true
        tryVerify(() => open(core, "assets.query").length > 0, 2000, "read once shown")
        verify(core.subscribed.indexOf("workspace") >= 0, "the list follows the workspace topic")
        verify(!core.subscribed.some(t => t.startsWith("asset:")), "no asset followed")
    }

    function test_a_reload_keeps_the_view_in_place_and_the_selection() { // spec: APP-157, APP-147
        const core = makeCore()
        const all = plain(600)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        tryVerify(() => {
            answerQueries(core, all)
            if (panel.assets.canFetchMore(panel.assets.index(-1, -1)))
                panel.assets.fetchMore(panel.assets.index(-1, -1))
            return g.count >= 400
        }, 5000, "two pages more")
        answerQueries(core, all)
        const firstRow = () => Math.floor(g.contentY / g.cellHeight) * g.columns
        // No selection, no anchor (as an import's reload has): the view keeps its place.
        g.positionViewAtIndex(40 * g.columns, GridView.Beginning)
        wait(100)
        const before = firstRow()
        verify(before >= 280, "scrolled: " + before)
        const asked = () => core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1).length
        let n = asked()
        wait(1100)
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "new_one", change: "created"})
        tryVerify(() => {
            answerQueries(core, all)
            return asked() >= n + 2 && open(core, "assets.query").length === 0
        }, 5000, "the reload's two pages")
        wait(200)
        answerQueries(core, all)
        wait(200)
        compare(firstRow(), before, "the same first row in view")
        // With a selection: the same, and the selection stays.
        const pick = before + 2
        g.selectRow(pick, "only")
        const selected = panel.selection.refs.slice()
        n = asked()
        wait(1100)
        core.emit("workspace", "event", {kind: "rescan"})
        tryVerify(() => {
            answerQueries(core, all)
            return asked() >= n + 2 && open(core, "assets.query").length === 0
        }, 5000, "reloaded")
        wait(200)
        answerQueries(core, all)
        wait(200)
        compare(firstRow(), before, "still in place")
        compare(g.currentIndex, pick)
        compare(panel.selection.refs, selected)
        verify(g.isSelected(selected[0]))
    }

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0", {status: "approved", approved_version: "1.0.0"}),
                     Shapes.assetSummary("p", "hero", {runs_waiting: 2, open_notes: 1, working_doc: true}),
                     Shapes.assetSummary("p", "a2", {rating: 3, label: "red"})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        compare(walk.report(panel), [])
        verify(walk.interactiveCount(panel) >= 5, "the field, the sort, the slider, the grid and the tiles: "
               + walk.interactiveCount(panel))
        const tile = panel.grid.itemAtIndex(1)
        compare(tile.Accessible.role, Accessible.Row)
        verify(tile.Accessible.name.indexOf("hero, draft") === 0, tile.Accessible.name)
        compare(panel.grid.Accessible.role, Accessible.List)
        // With the stack open and a filter chip.
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        keyClick(Qt.Key_Return)
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        tryVerify(() => panel.takeStack.round === 3, 2000)
        panel.setFilter({field: "status", value: "draft"}, false)
        wait(50)
        answerQueries(core, all)
        compare(walk.report(panel), [])
        // Quick look.
        loadPanel(core, panel, all)
        panel.grid.selectRow(0, "only")
        focusGrid(panel)
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open)
        compare(walk.report(panel), [])
        keyRelease(Qt.Key_Space)
    }
}
