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
import Lilith.Shim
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
            property bool shownAtStart: true
            readonly property alias panel: panel
            // An item outside the panel, to take the keyboard from it.
            readonly property alias outside: outside
            // The keys the panel didn't take, as its parent sees them.
            property var keysSeen: []
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            Item {
                anchors.fill: parent
                Keys.onPressed: event => host.keysSeen = host.keysSeen.concat([event.key])

                BrowserPanel {
                    id: panel
                    anchors.fill: parent
                    core: host.core
                    title: "Asset browser"
                    shown: host.shownAtStart
                }
            }

            Item {
                id: outside
                width: 1
                height: 1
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

    // The walk's exemption: a tile's stack button is a button for a screen reader (named, with a
    // press action) but not a tab stop, as the grid is one (APP-156); the grid's Return does what
    // it does from the keyboard.
    function stackButtons(item) {
        return item.objectName === "stackButton"
    }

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

    // The panel listing every one of `all` (the pages after the first fetched as a view would).
    function loadAll(core, panel, all) {
        loadPanel(core, panel, all)
        const m = panel.assets
        tryVerify(() => {
            answerQueries(core, all)
            if (m.canFetchMore(m.index(-1, -1)))
                m.fetchMore(m.index(-1, -1))
            return panel.grid.count === all.length
        }, 10000, "every row is listed")
        answerQueries(core, all)
    }

    // `asset.get`'s answer for `id` with `runs` in place of its open round (rounds 1 and 2, signed
    // off, stay first): each [status, created, takes], its takes take1.png, take2.png, ...
    function detailWithRuns(id, runs) {
        const base = Shapes.assetGetResult("p", id)
        const list = base.candidate_runs.slice(0, 2)
        runs.forEach(([status, created, takes], i) => {
            const run = "r_2026120" + (i + 1) + "_0900"
            const files = []
            for (let t = 1; t <= takes; ++t)
                files.push({path: "candidates/" + run + "/take" + t + ".png", role: "candidate", sha256: "a".repeat(64),
                            take: t, primary: true})
            list.push({run_id: run, path: "candidates/" + run + "/", status: status, created: created,
                       target_version: "1.2.0", files: files,
                       selected: status === "open" ? null : ["take1.png"],
                       signed_off: status === "open" ? null : {by: "user", date: created.slice(0, 10), version: "1.2.0"}})
        })
        return Shapes.tool(Object.assign(base, {candidate_runs: list}))
    }

    // The tooltip's lines, as drawn.
    function tipLines(tip) {
        const out = []
        for (let i = 0; i < tip.contentItem.children.length; ++i)
            if (tip.contentItem.children[i].objectName === "tipLine")
                out.push(tip.contentItem.children[i])
        return out
    }

    // Whether `item` lies inside the grid's own rectangle.
    function inGrid(panel, item) {
        const g = panel.grid
        const p = item.mapToItem(g, 0, 0)
        return p.x >= -0.5 && p.y >= -0.5 && p.x + item.width <= g.width + 0.5 && p.y + item.height <= g.height + 0.5
    }

    // The `app/thumbs.request` calls since call number `from`.
    function thumbAsks(core, from) {
        return core.calls.slice(from).filter(c => c.name === "app/thumbs.request")
    }

    // The rows in the grid's view, [first, last].
    function rowsInView(g) {
        const first = Math.floor(g.contentY / g.cellHeight) * g.columns
        const last = Math.min(g.count - 1, (Math.floor((g.contentY + g.height - 1) / g.cellHeight) + 1) * g.columns - 1)
        return [first, last]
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
            s("stale", {status: "stale", stale: true}),
            s("outdated", {status: "approved", approved_version: "1.0.0", stale: true}),
            s("working", {working_doc: true})
        ]
        const panel = makePanel(core)
        // Deprecated assets show only when asked for (CORE-170).
        panel.filters = {deprecated: "show"}
        loadPanel(core, panel, all, all.length)

        const approved = tileOf(panel, "approved")
        compare(shownItem(approved, "statusBadge").text, "Approved")
        compare(shownItem(approved, "versionBadge").text, "v1.4.0")
        verify(!shownItem(approved, "runsBadge") && !shownItem(approved, "notesBadge"), "no counters")
        verify(!shownItem(approved, "untrustedBadge"), "an asset isn't untrusted")
        verify(approved.Accessible.name.indexOf("Approved, version 1.4.0") >= 0, approved.Accessible.name)
        compare(approved.opacity, 1)

        const review = tileOf(panel, "in_review")
        compare(shownItem(review, "statusBadge").text, "In review")
        compare(shownItem(review, "runsBadge").text, "2")
        compare(shownItem(review, "runsBadge").Accessible.name, "2 rounds waiting")
        verify(shownItem(review, "stackButton"), "a tile with rounds waiting has its stack button")

        verify(shownItem(tileOf(panel, "stale"), "markStale"), "stale is marked")
        compare(shownItem(tileOf(panel, "stale"), "statusBadge").text, "Stale")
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

        // The index's derived flag (CORE-048): "Out of date" under the status, with why.
        const outdated = tileOf(panel, "outdated")
        const label = shownItem(outdated, "outOfDateBadge")
        verify(label, "an asset made from an older input is labelled")
        compare(label.text, "Out of date")
        compare(label.Accessible.name, "Out of date")
        compare(label.Accessible.description, "Made from an older version of something that has changed since")
        verify(outdated.Accessible.name.indexOf("Approved, version 1.0.0, out of date") >= 0, outdated.Accessible.name)
        verify(!shownItem(outdated, "markStale"), "the flag isn't the stale status")
        for (const id of ["approved", "stale", "repair"])
            verify(!shownItem(tileOf(panel, id), "outOfDateBadge"), id + " shows no out-of-date label")
        // One warning only (owner decision 2026-12-18): a Stale status hides the label.
        verify(tileOf(panel, "stale").Accessible.name.indexOf("out of date") < 0, tileOf(panel, "stale").Accessible.name)
        panel.grid.hoveredIndex = panel.assets.rowOf(ref("stale"))
        verify(panel.grid.tooltip.text.indexOf("changed since") < 0, panel.grid.tooltip.text)
        panel.grid.hoveredIndex = panel.assets.rowOf(ref("outdated"))
        verify(panel.grid.tooltip.text.indexOf("Made from an older version of something that has changed since") >= 0,
               panel.grid.tooltip.text)
        panel.grid.hoveredIndex = panel.assets.rowOf(ref("approved"))
        verify(panel.grid.tooltip.text.indexOf("changed since") < 0, panel.grid.tooltip.text)

        // Selected, with the keyboard's focus ring.
        focusGrid(panel)
        panel.grid.selectRow(panel.assets.rowOf(ref("rated")), "only")
        const ring = shownItem(tileOf(panel, "rated"), "selectionRing")
        verify(ring, "the selected tile is ringed")
        compare(String(ring.border.color), String(Theme.focus))

        // An Inbox item: "untrusted", no status and no version.
        const inbox = createTemporaryObject(inboxHostComponent, tc, {core: core})
        // The grid's own page (the panel's source list counts the Inbox with a read of 500).
        const inboxPages = () => open(core, "inbox.list").filter(c => c.args.limit !== 500)
        tryVerify(() => inboxPages().length > 0, 3000, "the Inbox is read")
        answer(core, inboxPages()[0], Shapes.inboxPage([Shapes.inboxEntry("imp_1", "render.png")]))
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
        compare(find(panel.quickLook, "quickLookName").textFormat, Text.PlainText)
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
        // It follows the selection while Space is held (APP-143: the selected item).
        keyClick(Qt.Key_Right)
        compare(panel.selection.active, ref(all[2].asset_id))
        compare(panel.quickLook.row.asset_id, all[2].asset_id)
        compare(panel.detail.assetRef, ref(all[2].asset_id))
        keyRelease(Qt.Key_Space)
        verify(!panel.quickLook.open, "released, it closes")
        verify(!panel.detail.active, "and the asset isn't followed any more")
        // The panel hidden while Space is held: released, and nothing followed while hidden.
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open)
        panel.visible = false
        compare(panel.quickLookRef, "", "hidden, quick look is let go")
        verify(!panel.detail.active, "a hidden panel follows no asset")
        keyRelease(Qt.Key_Space)
        panel.visible = true
        // The keyboard leaving the panel lets it go too.
        focusGrid(panel)
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open)
        panel.Window.window.outside.forceActiveFocus()
        verify(!panel.quickLook.open, "the keyboard left the panel")
        keyRelease(Qt.Key_Space)
        focusGrid(panel)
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
        compare(walk.report(panel, stackButtons), [])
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
                     Shapes.assetSummary("p", long), Shapes.assetSummary("p", rtl),
                     // Strings the core passes on, with a direction override in each.
                     Shapes.assetSummary("p", "dir", {status: "in‮review", approved_version: "1.0‮",
                                                      last_change: {to: "draft", by: "agent‮x", utc: "2026-12-01T00:00:00Z"}})]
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
        for (const line of tipLines(tip))
            compare(line.textFormat, Text.PlainText)
        // The status, the version and `by` are shown as the name is, in the tile, its description
        // and quick look.
        const dirRow = rowById("dir")
        const dir = tile(dirRow)
        verify(dir.Accessible.description.indexOf("⟨U+202E⟩") > 0 && dir.Accessible.description.indexOf("‮") < 0,
               "the description: " + dir.Accessible.description)
        const badge = find(dir, "statusBadge")
        verify(badge.text.indexOf("⟨U+202E⟩") > 0 && badge.text.indexOf("‮") < 0, "the status: " + badge.text)
        verify(dir.Accessible.name.indexOf("‮") < 0, "the tile's name: " + dir.Accessible.name)
        focusGrid(panel)
        panel.grid.selectRow(dirRow, "only")
        keyPress(Qt.Key_Space)
        const qlName = find(panel.quickLook, "quickLookName").text
        keyRelease(Qt.Key_Space)
        verify(qlName.indexOf("‮") < 0 && qlName.indexOf("⟨U+202E⟩") > 0, "quick look: " + qlName)
        // A filter value as a chip.
        panel.setFilter({field: "tags", value: "<u>tag</u>"}, false)
        const chip = find(panel.chips, "filterChip_tags_0")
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
        // Empty while the core is away: it may be out of date, and says so.
        core.connection = "reconnecting"
        tryVerify(() => state.text === "Nothing here yet. Not connected to the core, so this may be out of date.", 2000, state.text)
        core.connection = "ready"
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
        // A chip removes its filter.
        const n = queries().length
        find(panel.chips, "filterChip_status_0").removeRequested()
        tryVerify(() => queries().length > n && queries()[queries().length - 1].args.status === undefined, 2000, "removed")
        answerQueries(core, [])
        // The project shown does nothing; another is that project's source (P4c-R15).
        const m = queries().length
        panel.setFilter({field: "project", value: "p"}, false)
        wait(100)
        compare(queries().length, m, "no read")
        panel.setFilter({field: "project", value: "q"}, false)
        compare(panel.source, "project:q")
        tryVerify(() => queries().length === m + 1 && queries()[m].args.project === "q", 2000, "q is read")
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
        g.positionViewAtIndex(Math.ceil(280 / g.columns) * g.columns, GridView.Beginning)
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
        compare(walk.report(panel, stackButtons), [])
        verify(walk.interactiveCount(panel) >= 5, "the field, the sort, the slider, the grid and the tiles: "
               + walk.interactiveCount(panel))
        const tile = panel.grid.itemAtIndex(1)
        compare(tile.Accessible.role, Accessible.Row)
        verify(tile.Accessible.name.indexOf("hero, draft") === 0, tile.Accessible.name)
        compare(panel.grid.Accessible.role, Accessible.List)
        // The stack button: a button to a screen reader, named for what it does, pressable.
        const button = find(tile, "stackButton")
        const a = LilShim.accessibleOf(button)
        compare(a.role, Accessible.Button)
        compare(a.name, "Show the takes")
        verify(a.actions.some(n => n.replace(/\s/g, "") === "Press"), "pressable: " + JSON.stringify(a.actions))
        verify(TestInput.accessiblePress(button), "pressed")
        compare(panel.grid.expandedRef, ref("hero"), "the press opens the takes")
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the takes are read")
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        verify(TestInput.accessiblePress(find(panel.grid.itemAtIndex(1), "stackButton")), "pressed again")
        compare(panel.grid.expandedRef, "", "and closes them")
        // With a filter chip, then the stack open (a filter starts the list afresh, closing it).
        panel.setFilter({field: "status", value: "draft"}, false)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        keyClick(Qt.Key_Return)
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        tryVerify(() => panel.takeStack.round === 3, 2000)
        verify(panel.takeStack.open && panel.takeStack.visible && find(panel.chips, "filterChip_status_0"), "the stack is open, with the chip")
        compare(LilShim.accessibleOf(find(panel.grid.itemAtIndex(1), "stackButton")).name, "Hide the takes")
        compare(walk.report(panel, stackButtons), [])
        // Quick look.
        keyClick(Qt.Key_Escape)
        panel.grid.selectRow(0, "only")
        focusGrid(panel)
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open)
        // Its picture (a ZoomView) shows only while Space is held with the keyboard on the grid, so
        // it is no tab stop and exposes no actions; its wheel, drag and double click have no keys by
        // design (Task 22: Loupe has them). So its pointer handlers, which ZoomView holds in one
        // item (zoomPointer), have no tab stop to own them: that item, of a view that is no tab
        // stop, is all the walk skips of it.
        compare(walk.report(panel, item => stackButtons(item)
                                           || (item.objectName === "zoomPointer" && !item.parent.activeFocusOnTab)), [])
        verify(LilShim.accessibleOf(find(panel.quickLook, "quickLookPicture")).name.indexOf("a0") === 0, "named")
        keyRelease(Qt.Key_Space)
    }

    // ---- fix round 1 --------------------------------------------------------------------------

    function test_the_tooltip_has_a_size_and_three_lines() { // spec: APP-147, APP-156
        const core = makeCore()
        const s = (id, over) => Shapes.assetSummary("p", id, over)
        const all = [s("approved", {status: "approved", approved_version: "1.4.0",
                                    last_change: {to: "approved", by: "agent", utc: "2026-12-01T00:00:00Z"}}),
                     s("long", {last_change: {to: "draft", by: "y".repeat(2000), utc: "2026-12-01T00:00:00Z"}})]
        for (const a of plain(40))
            all.push(a)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const tip = g.tooltip
        const inPanel = () => {
            const p = tip.background.mapToItem(panel, 0, 0)
            return p.x >= -0.5 && p.y >= -0.5 && p.x + tip.background.width <= panel.width + 0.5
                   && p.y + tip.background.height <= panel.height + 0.5
        }
        g.hoveredIndex = panel.assets.rowOf(ref("approved"))
        tryVerify(() => tip.opened, 3000, "the tooltip opens")
        verify(tip.width > 0 && tip.height > 0, "a size: " + tip.width + " x " + tip.height)
        verify(tip.background.width > 0 && tip.background.height > 0, "its frame")
        verify(inPanel(), "inside the panel")
        compare(tipLines(tip).map(t => t.text), ["approved", "Approved · version 1.4.0", "Status set by agent"])
        verify(tipLines(tip).every(t => t.visible && t.height > 0 && !t.truncated), "three lines drawn, nothing cut")
        // A long `by` is cut inside a bounded width.
        g.hoveredIndex = panel.assets.rowOf(ref("long"))
        tryVerify(() => tip.opened && tip.text.indexOf("yyy") > 0, 3000, "the long one's tooltip")
        verify(tip.width > 0 && tip.width <= 360, "bounded: " + tip.width)
        const by = tipLines(tip)[2]
        verify(by.truncated && by.width <= tip.width, "elided: " + by.width + " of " + by.implicitWidth)
        verify(inPanel(), "inside the panel")
        // A tile on the last row in view: still inside the panel.
        const last = rowsInView(g)[1]
        g.hoveredIndex = last
        tryVerify(() => tip.opened && tip.text.indexOf(all[last].asset_id) === 0, 3000, "the last row's tooltip")
        verify(inPanel(), "inside the panel at the bottom")
    }

    // A note added: the core sends `notes_changed` on the asset's topic and `asset_changed` on
    // `workspace`; the tile's re-read brings the new count to its badge. (The "Has open notes"
    // facet's count isn't checked: FakeCore's facets answer has no `notes`.)
    function test_a_note_added_updates_the_tile_badge() { // spec: APP-165, APP-147
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {open_notes: 1})].concat(plain(3))
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        compare(shownItem(tileOf(panel, "hero"), "notesBadge").text, "1")
        core.emit("asset:" + ref("hero"), "event", {kind: "notes_changed", id: "n_00000002", change: "added"})
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "hero", change: "notes_changed"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the tile is read again")
        answerGets(core, Shapes.tool(Shapes.assetDetail(Shapes.assetSummary("p", "hero", {open_notes: 2}))))
        tryVerify(() => {
            const b = shownItem(tileOf(panel, "hero"), "notesBadge")
            return !!b && b.text === "2"
        }, 2000, "the badge says 2")
        compare(shownItem(tileOf(panel, "hero"), "notesBadge").Accessible.name, "2 open notes")
    }

    function test_the_tooltip_follows_its_row() { // spec: APP-147
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const tip = g.tooltip
        g.hoveredIndex = 3
        tryVerify(() => tip.opened, 3000)
        verify(tip.text.indexOf("\ndraft") > 0, tip.text)
        // The row read again: the tooltip says so.
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: all[3].asset_id, change: "status"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "re-read")
        answerGets(core, Shapes.tool(Shapes.assetDetail(Shapes.assetSummary("p", all[3].asset_id, {status: "approved"}))))
        tryVerify(() => tip.text.indexOf("\nApproved") > 0, 2000, tip.text)
        // A row removed: no tooltip is kept on a row number.
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: all[1].asset_id, change: "trashed"})
        tryVerify(() => g.count === 11, 2000, "removed")
        tryVerify(() => g.hoveredIndex === -1 || tip.text.indexOf(g.refAt(g.hoveredIndex).split("/").pop()) === 0, 2000,
                  "the tooltip is its row's or none: " + tip.text)
        verify(tip.text.indexOf(all[4].asset_id) < 0, "not the row that moved up: " + tip.text)
    }

    // Appendix J "Following events": changes to assets not listed are counted, and "n changes:
    // refresh" reloads the source.
    function test_ignored_changes_offer_a_refresh() { // spec: APP-157
        const core = makeCore()
        const all = plain(3)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        verify(!panel.changesLine.visible, "nothing ignored yet")
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "not_listed", change: "status"})
        const refresh = find(panel.changesLine, "changesRefresh")
        tryVerify(() => panel.changesLine.visible && refresh.text === "1 change: refresh", 2000, refresh.text)
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "not_listed", change: "mark"})
        tryVerify(() => refresh.text === "2 changes: refresh", 2000, refresh.text)
        compare(open(core, "asset.get").length, 0, "nothing listed to re-read")
        const asked = () => core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1).length
        const n = asked()
        mouseClick(refresh)
        tryVerify(() => asked() > n, 2000, "the source is read again")
        tryVerify(() => !panel.changesLine.visible, 2000, "the count is cleared")
        answerQueries(core, all)
    }

    function test_a_wide_stack_scrolls_its_takes_inside_the_grid_data() {
        return [{tag: "9 takes at 160 px", takes: 9, px: 160}, {tag: "3 takes at 512 px", takes: 3, px: 512}]
    }

    function test_a_wide_stack_scrolls_its_takes_inside_the_grid(data) { // spec: APP-147, APP-163, APP-142
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1})].concat(plain(3))
        const panel = makePanel(core)
        panel.tilePx = data.px
        loadPanel(core, panel, all)
        const g = panel.grid
        const stack = panel.takeStack
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        compare(g.expandedRef, ref("hero"))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "read")
        answerGets(core, detailWithRuns("hero", [["open", "2026-12-01T09:00:00Z", data.takes]]))
        tryVerify(() => stack.round === 3 && stack.takeCount === data.takes, 2000, "the round's " + data.takes + " takes")
        waitForRendering(g)
        verify(stack.width <= g.width + 0.5, "the stack (" + stack.width + ") is no wider than the grid (" + g.width + ")")
        verify(inGrid(panel, stack), "the stack is inside the grid")
        verify(inGrid(panel, stack.currentItem), "take 1 is in view")
        for (let i = 2; i <= data.takes; ++i) {
            keyClick(Qt.Key_Right)
            compare(stack.currentTake, i)
            tryVerify(() => inGrid(panel, stack.currentItem), 1000, "take " + i + " is in view")
        }
        verify(inGrid(panel, find(stack, "roundLabel")), "the round label stays")
        for (let i = 1; i < data.takes; ++i)
            keyClick(Qt.Key_Left)
        compare(stack.currentTake, 1)
        tryVerify(() => inGrid(panel, stack.currentItem), 1000, "take 1 is in view again")
        // The wheel scrolls the takes; the last one, in view, takes a click.
        const flick = find(stack, "takeFlick")
        verify(flick, "the takes scroll")
        verify(!inGrid(panel, stack.itemForTake(data.takes)), "the last take starts out of view")
        // A drag scrolls them too, and leaves the stack open.
        const x0 = flick.contentX
        mouseDrag(flick, flick.width * 0.6, flick.height / 2, -flick.width * 0.4, 0)
        tryVerify(() => flick.contentX > x0 + 20, 2000, "dragged: " + flick.contentX)
        compare(g.expandedRef, ref("hero"))
        flick.contentX = 0
        for (let n = 0; n < 60 && !inGrid(panel, stack.itemForTake(data.takes)); ++n) {
            mouseWheel(flick, flick.width / 2, flick.height / 2, 0, -120)
            wait(30)
        }
        const last = stack.itemForTake(data.takes)
        verify(inGrid(panel, last), "the wheel brings the last take into view")
        mouseClick(last, last.width / 2, 20)
        compare(stack.currentTake, data.takes)
        compare(g.expandedRef, ref("hero"), "a click on a take keeps the stack open")
    }

    function test_a_size_change_keeps_the_current_tile_and_the_stack_in_place() { // spec: APP-147, APP-038
        const core = makeCore()
        const all = plain(120)
        all[60] = Shapes.assetSummary("p", "a0060", {runs_waiting: 1})
        const panel = makePanel(core)
        panel.tilePx = 96
        loadPanel(core, panel, all)
        const g = panel.grid
        const stack = panel.takeStack
        focusGrid(panel)
        g.selectRow(60, "only")
        keyClick(Qt.Key_Return)
        compare(g.expandedRef, ref("a0060"))
        verify(find(stack, "stackState").text.indexOf("Reading the takes") === 0, "its read is out")
        for (const px of [160, 256, 512]) {
            panel.tilePx = px
            tryVerify(() => {
                const t = g.itemAtIndex(60)
                return !!t && t.y >= g.contentY - 0.5 && t.y + t.height <= g.contentY + g.height + 0.5
                       && Math.abs(stack.y - t.y) < 0.5 && stack.x <= t.x + 0.5
                       && stack.x + stack.width >= Math.min(t.x + t.width, g.width) - 0.5
            }, 2000, "at " + px + " px the current tile is in view and the stack on it")
        }
    }

    function test_show_asset_closes_the_stack_and_quick_look_shows_that_asset() { // spec: APP-147, APP-143, APP-145
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1}),
                     Shapes.assetSummary("p", "other", {status: "candidate"}), Shapes.assetSummary("p", "a0002")]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        tryVerify(() => panel.takeStack.round === 3, 2000)
        // The Inspector's links or Home: another asset becomes current, and the stack closes.
        panel.showAsset(ref("other"), false)
        compare(g.currentRef, ref("other"))
        compare(g.expandedRef, "", "the stack is the current tile's or none")
        keyPress(Qt.Key_Space)
        compare(panel.quickLook.row.asset_id, "other")
        compare(panel.quickLook.path, all[1].display.path, "its own picture")
        compare(panel.quickLook.status, "candidate")
        compare(panel.quickLook.version, "")
        keyRelease(Qt.Key_Space)
        // Anything that makes another tile current (here what Ctrl+arrow does) closes it too.
        g.selectRow(0, "only")
        keyClick(Qt.Key_Return)
        compare(g.expandedRef, ref("hero"))
        g.setCurrent(1)
        compare(g.expandedRef, "")
    }

    function test_quick_look_and_the_stack_use_only_their_own_assets_detail() { // spec: APP-147, APP-143
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1}),
                     Shapes.assetSummary("p", "other", {status: "candidate"})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const stack = panel.takeStack
        focusGrid(panel)
        // The stack: the detail driven to another asset with a round of its own.
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero")))
        tryVerify(() => stack.round === 3, 2000)
        panel.detail.assetRef = ref("other")
        tryVerify(() => open(core, "asset.get").some(c => c.args.asset_id === "other"), 3000, "the other asset is read")
        answerGets(core, detailWithRuns("other", [["open", "2026-12-01T09:00:00Z", 5]]))
        wait(100)
        compare(stack.takeCount, 0, "no take of another asset")
        compare(find(stack, "stackState").text, "Reading the takes…")
        keyClick(Qt.Key_Escape)
    }

    function test_quick_look_uses_only_its_own_assets_detail() { // spec: APP-143, APP-147
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1}),
                     Shapes.assetSummary("p", "other", {status: "candidate"})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.selectRow(1, "only")
        keyPress(Qt.Key_Space)
        compare(panel.quickLook.row.asset_id, "other")
        panel.detail.assetRef = ref("hero")
        tryVerify(() => open(core, "asset.get").some(c => c.args.asset_id === "hero"), 3000, "hero is read")
        answerGets(core, Shapes.tool(Shapes.assetGetResult("p", "hero", {approved_version: "9.9.9", status: "approved"})))
        wait(100)
        compare(panel.quickLook.path, all[1].display.path, "other's picture")
        compare(panel.quickLook.status, "candidate")
        compare(panel.quickLook.version, "")
        verify(find(panel.quickLook, "quickLookName").text.indexOf("9.9.9") < 0, find(panel.quickLook, "quickLookName").text)
        keyRelease(Qt.Key_Space)
    }

    function test_a_range_keeps_the_rows_it_had() { // spec: APP-145, APP-156
        const core = makeCore()
        const all = plain(600)
        const panel = makePanel(core)
        loadAll(core, panel, all)
        const g = panel.grid
        const sel = panel.selection
        focusGrid(panel)
        g.selectRow(0, "only")
        g.selectRow(499, "range")
        compare(sel.refs.length, 500)
        compare(sel.rows.length, 500)
        const before = sel.rows.slice()
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        compare(sel.refs.length, 501)
        compare(sel.rows.length, 501)
        let same = 0
        for (let i = 0; i < 500; ++i)
            if (sel.rows[i] === before[i])
                ++same
        compare(same, 500, "the rows still selected are the same maps")
        compare(sel.rows[500].asset_id, all[500].asset_id)
        // A selected row read again: at the next write, that entry alone is new, with the new value.
        const kept = sel.rows.slice()
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: all[3].asset_id, change: "status"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "re-read")
        answerGets(core, Shapes.tool(Shapes.assetDetail(Shapes.assetSummary("p", all[3].asset_id, {status: "approved"}))))
        tryVerify(() => panel.assets.get(3).status === "approved", 2000)
        keyClick(Qt.Key_Right, Qt.ShiftModifier)
        compare(sel.rows.length, 502)
        verify(sel.rows[3] !== kept[3], "the changed row is a new map")
        compare(sel.rows[3].status, "approved")
        let others = 0
        for (let i = 0; i < 501; ++i)
            if (i !== 3 && sel.rows[i] === kept[i])
                ++others
        compare(others, 500, "the others are kept")
    }

    function test_a_range_keeps_the_browsers_order() { // spec: APP-145, APP-156
        const core = makeCore()
        const all = plain(40)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const sel = panel.selection
        const check = (rowsWanted, why) => {
            compare(sel.refs, rowsWanted.map(i => ref(all[i].asset_id)), why)
            compare(sel.rows.map(r => r.ref), sel.refs, why + ": rows in refs order")
        }
        g.selectRow(10, "only")
        g.selectRow(15, "range")
        check([10, 11, 12, 13, 14, 15], "grown")
        g.selectRow(12, "range")
        check([10, 11, 12], "shrunk")
        g.selectRow(7, "range")
        check([7, 8, 9, 10], "across its start")
        g.selectRow(4, "range")
        check([4, 5, 6, 7, 8, 9, 10], "grown at the start")
        g.selectRow(13, "range")
        check([10, 11, 12, 13], "across its start again")
        g.selectRow(20, "toggle")
        g.selectRow(2, "toggle")
        check([2, 10, 11, 12, 13, 20], "Ctrl adds in place")
        g.selectRow(11, "toggle")
        check([2, 10, 12, 13, 20], "and takes out")
        g.selectRow(5, "range")
        check([5, 6, 7, 8, 9, 10, 11], "a range from the last anchor replaces it")
    }

    function test_search_reaches_the_query() { // spec: APP-157
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(5))
        const queries = () => core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1)
        const n = queries().length
        panel.toolbar.searchField.forceActiveFocus()
        for (const ch of "crane")
            keyClick(ch)
        tryVerify(() => queries().length > n && queries()[queries().length - 1].args.text === "crane", 3000,
                  "the search is asked as `text`")
    }

    function test_each_sort_reaches_the_query() { // spec: APP-157
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(5))
        const queries = () => core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1)
        const sorts = panel.toolbar.sorts
        for (let i = sorts.length - 1; i >= 0; --i) {
            panel.toolbar.sortBox.activated(i)
            tryVerify(() => {
                const asked = queries()[queries().length - 1].args.sort
                return !!asked && asked.field === sorts[i].sort.field && asked.dir === sorts[i].sort.dir
            }, 2000, sorts[i].text + " is asked as `sort`: " + JSON.stringify(queries()[queries().length - 1].args.sort))
            answerQueries(core, plain(5))
        }
    }

    function test_the_slider_sets_the_tile_size() { // spec: APP-038, APP-157
        const core = makeCore()
        const all = plain(30)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        compare(panel.tilePx, 160)
        const from = core.calls.length
        panel.toolbar.sizeSlider.forceActiveFocus()
        keyClick(Qt.Key_Right)
        compare(panel.tilePx, 256)
        compare(panel.grid.tilePx, 256)
        tryVerify(() => thumbAsks(core, from).some(c => c.args.tier === 256
                                                    && c.args.items.some(i => i.path === all[0].display.path)), 2000,
                  "the thumbnails are asked at the new size")
    }

    function test_the_view_tells_the_rows_in_view_as_it_scrolls() { // spec: APP-138, APP-038
        const core = makeCore()
        const all = plain(600)
        const panel = makePanel(core)
        loadAll(core, panel, all)
        const g = panel.grid
        const from = core.calls.length
        g.positionViewAtIndex(300, GridView.Beginning)
        verify(rowsInView(g)[0] > 200, "scrolled: " + rowsInView(g)[0])
        const asked = row => thumbAsks(core, from).some(c => c.args.tier === 160
                                                         && c.args.items.some(i => i.path === all[row].display.path))
        // The rows in view once the view has settled (a 600-row source is still paging).
        tryVerify(() => { const [first, last] = rowsInView(g); return first > 200 && asked(first) && asked(last) }, 2000,
                  "the rows in view ask their thumbnails")
        verify(!asked(0), "not the rows out of view")
    }

    function test_the_view_tells_the_rows_in_view_after_a_size_change() { // spec: APP-138, APP-038
        const core = makeCore()
        const all = plain(60)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const from = core.calls.length
        panel.tilePx = 256
        const asked = row => thumbAsks(core, from).some(c => c.args.tier === 256
                                                         && c.args.items.some(i => i.path === all[row].display.path))
        tryVerify(() => { const [first, last] = rowsInView(g); return asked(first) && asked(last) }, 2000,
                  "the rows in view at 256 px ask their thumbnails at 256")
    }

    function test_the_stack_shows_the_latest_open_round() { // spec: APP-147, APP-163
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 2})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        // Rounds 3 and 4 open, round 5 signed off since.
        answerGets(core, detailWithRuns("hero", [["open", "2026-12-01T09:00:00Z", 2], ["open", "2026-12-02T09:00:00Z", 4],
                                                 ["selected", "2026-12-03T09:00:00Z", 1]]))
        tryVerify(() => panel.takeStack.round > 0, 2000)
        compare(panel.takeStack.round, 4, "the latest open round, not the latest")
        compare(panel.takeStack.takes.map(t => t.take), [1, 2, 3, 4])
        compare(panel.takeStack.currentRunId, "r_20261202_0900")
    }

    function test_escape_with_no_stack_open_is_not_taken() { // spec: APP-156, APP-147
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1}), Shapes.assetSummary("p", "a0001")]
        const panel = makePanel(core)
        const host = panel.Window.window
        loadPanel(core, panel, all)
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        host.keysSeen = []
        keyClick(Qt.Key_Escape)
        compare(host.keysSeen, [Qt.Key_Escape], "Escape reaches what is above the grid")
        keyClick(Qt.Key_Return)
        compare(panel.grid.expandedRef, ref("hero"))
        host.keysSeen = []
        keyClick(Qt.Key_Escape)
        compare(host.keysSeen, [], "with a stack open the grid takes it")
        compare(panel.grid.expandedRef, "")
    }

    function test_return_on_a_tile_with_no_round_is_not_taken() { // spec: APP-156, APP-147
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "a0000"), Shapes.assetSummary("p", "hero", {runs_waiting: 1})]
        const panel = makePanel(core)
        const host = panel.Window.window
        loadPanel(core, panel, all)
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        host.keysSeen = []
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Enter)
        compare(host.keysSeen, [Qt.Key_Return, Qt.Key_Enter], "Return and Enter reach what is above the grid")
        compare(panel.grid.expandedRef, "")
        keyClick(Qt.Key_Right)
        host.keysSeen = []
        keyClick(Qt.Key_Return)
        compare(host.keysSeen, [], "on a tile with a round the grid takes it")
        compare(panel.grid.expandedRef, ref("hero"))
    }

    function test_alt_with_a_move_key_is_not_taken() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        loadPanel(core, panel, plain(12))
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        compare(panel.grid.currentIndex, 0)
        host.keysSeen = []
        for (const k of [Qt.Key_Right, Qt.Key_Down, Qt.Key_End, Qt.Key_PageDown])
            keyClick(k, Qt.AltModifier)
        compare(host.keysSeen.filter(k => k !== Qt.Key_Alt), [Qt.Key_Right, Qt.Key_Down, Qt.Key_End, Qt.Key_PageDown],
                "Alt and a move key aren't the grid's")
        compare(panel.grid.currentIndex, 0)
    }

    function test_hiding_the_panel_closes_the_stack() { // spec: APP-147, APP-138
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "hero", {runs_waiting: 1})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        verify(panel.detail.active)
        panel.visible = false
        compare(panel.grid.expandedRef, "")
        verify(!panel.detail.active, "a hidden panel follows no asset")
        compare(core.subscribed.filter(t => t.startsWith("asset:")), [])
        panel.visible = true
    }

    function test_a_source_change_rewrites_the_selection() { // spec: APP-145, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(5))
        const sel = panel.selection
        const other = ws + "q/elsewhere"
        panel.showAsset(other, false)
        compare(sel.active, other)
        compare(sel.source, "project:p")
        let told = 0
        sel.selectionChanged.connect(() => ++told)
        core.project = "q"
        tryVerify(() => sel.source === "project:q", 2000, "the source written")
        compare(sel.active, "", "the asset shown the unlisted way isn't active any more")
        compare(sel.refs, [])
        verify(told > 0, "and told")
    }

    // ---- showAsset pages forward to an asset not fetched yet (M4) ----------------------------
    // The view itself asks one page after the first (so 400 rows are held after loadPanel); the
    // searches go further than that.

    // The cursors of the `assets.query` pages asked after a source's first page.
    function cursorsAsked(core, project) {
        return core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1 && !!c.args.cursor
                                      && (!project || c.args.project === project))
                         .map(c => c.args.cursor)
    }

    // The cursors of the pages from row `from` that reach row `to` (pages of 200).
    function cursorsTo(from, to) {
        const out = []
        for (let at = from; at <= to; at += 200)
            out.push("c" + at)
        return out
    }

    // Answers the pages asked until `done()` holds and none is open.
    function answerUntil(core, all, done, why) {
        tryVerify(() => {
            answerQueries(core, all)
            return done() && open(core, "assets.query").length === 0
        }, 5000, why)
    }

    // Whether row `row`'s tile is in the grid's view.
    function rowInView(panel, row) {
        const g = panel.grid
        const t = g.itemAtIndex(row)
        return !!t && t.y + t.height > g.contentY && t.y < g.contentY + g.height
    }

    function test_show_asset_pages_forward_to_an_asset_not_fetched_yet() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const held = panel.grid.count
        const before = cursorsAsked(core)
        verify(held < 800, "row 850 isn't held yet")
        const target = ref(all[850].asset_id)
        panel.showAsset(target, true)
        compare(panel.selection.active, target, "the Inspector shows it at once")
        answerUntil(core, all, () => panel.grid.currentIndex === 850, "found once its page is in")
        compare(panel.selection.refs, [target])
        compare(panel.selection.active, target)
        verify(panel.grid.isSelected(target), "selected")
        tryVerify(() => rowInView(panel, 850), 2000, "in view")
        verify(panel.grid.activeFocus, "with focus")
        compare(panel._seekRef, "", "found, the search has ended")
        wait(150)
        answerQueries(core, all)
        compare(cursorsAsked(core), before.concat(cursorsTo(held, 850)), "the pages up to its page, each once")
    }

    function test_show_asset_reads_every_page_once_for_an_asset_not_listed() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const held = panel.grid.count
        const before = cursorsAsked(core)
        panel.grid.setCurrent(5)
        const y = panel.grid.contentY
        const missing = ref("not_listed")
        panel.showAsset(missing, false)
        compare(panel.selection.active, missing)
        answerUntil(core, all, () => panel.grid.count === 1000, "every page read")
        wait(300)
        answerQueries(core, all)
        compare(cursorsAsked(core), before.concat(cursorsTo(held, 999)), "each page once")
        compare(panel.grid.currentIndex, 5, "the current tile as it was")
        compare(panel.grid.contentY, y, "the scroll as it was")
        compare(panel.selection.active, missing, "the Inspector still shows it")
        compare(panel._seekRef, "", "the search has ended")
    }

    function test_a_second_show_asset_wins() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const asked = cursorsAsked(core).length
        const first = ref(all[850].asset_id)
        const second = ref(all[650].asset_id)
        panel.showAsset(first, false)
        tryVerify(() => cursorsAsked(core).length === asked + 1, 2000, "the first search asks a page")
        panel.showAsset(second, false)
        compare(panel.selection.active, second)
        answerUntil(core, all, () => panel.grid.currentIndex === 650, "the second is found")
        compare(panel.selection.refs, [second])
        // The rest of the source listed: the first is never selected.
        loadAll(core, panel, all)
        wait(150)
        compare(panel.grid.currentIndex, 650)
        compare(panel.selection.refs, [second], "the first search never selects")
    }

    function test_moving_the_current_tile_ends_the_search() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.setCurrent(0)
        const asked = cursorsAsked(core).length
        const target = ref(all[850].asset_id)
        panel.showAsset(target, false)
        tryVerify(() => cursorsAsked(core).length === asked + 1, 2000, "a page asked")
        keyClick(Qt.Key_Right)
        compare(panel.grid.currentIndex, 1, "the user moved on")
        // The page already asked lands; no other is asked for the search.
        answerQueries(core, all)
        wait(300)
        answerQueries(core, all)
        compare(cursorsAsked(core).length, asked + 1, "nothing more asked")
        loadAll(core, panel, all)
        wait(150)
        compare(panel.grid.currentIndex, 1, "no late jump")
        verify(!panel.grid.isSelected(target), "nothing selected by the search")
    }

    function test_a_source_change_ends_the_search() { // spec: APP-145, APP-157
        const core = makeCore()
        const p = plain(1000)
        const q = []
        for (let i = 0; i < 1000; ++i)
            q.push(Shapes.assetSummary("q", "a" + String(i).padStart(4, "0")))
        const all = p.concat(q)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const asked = cursorsAsked(core).length
        panel.showAsset(ref(p[850].asset_id), false)
        tryVerify(() => cursorsAsked(core).length === asked + 1, 2000, "a page asked")
        core.project = "q"
        tryVerify(() => panel.source === "project:q", 2000, "the source changed")
        tryVerify(() => {
            answerQueries(core, all)
            return panel.assets.loaded && panel.grid.count >= 200
        }, 5000, "the new source's first page")
        // A second of pages answered as they are asked: a search still going would read on.
        for (let i = 0; i < 10; ++i) {
            wait(100)
            answerQueries(core, all)
        }
        verify(cursorsAsked(core, "q").length <= 1, "no more than the view's own page: "
               + JSON.stringify(cursorsAsked(core, "q")))
        verify(panel.grid.count < 1000, "the new source isn't read to its end")
        compare(panel.selection.refs, [], "nothing selected in the new source")
    }

    function test_the_search_stops_at_its_page_cap() { // spec: APP-145
        const core = makeCore()
        const all = plain(1200)
        const panel = makePanel(core)
        verify(panel.showAssetPagesMax === 50, "SHOW_ASSET_PAGES_MAX")
        panel.showAssetPagesMax = 2
        loadPanel(core, panel, all)
        const held = panel.grid.count
        const before = cursorsAsked(core)
        const far = ref(all[1100].asset_id)
        panel.showAsset(far, false)
        answerUntil(core, all, () => panel.grid.count === held + 400, "two pages read")
        wait(300)
        answerQueries(core, all)
        compare(cursorsAsked(core), before.concat(cursorsTo(held, held + 200)), "no more than the cap")
        compare(panel._seekRef, "", "the search has ended unfound")
        compare(panel.selection.active, far, "shown the unlisted way")
        verify(!panel.grid.isSelected(far))
    }

    // ---- what ends a showAsset search, and what doesn't (fix round 3) ------------------------

    // showAsset(`r`) on a panel whose source lists more than it holds: the search asks a page.
    function searchFor(core, panel, r) {
        const asked = cursorsAsked(core).length
        panel.showAsset(r, false)
        tryVerify(() => cursorsAsked(core).length === asked + 1, 2000, "the search asks a page")
    }

    // The panel's 50 ms search tick.
    function seekTimerOf(panel) {
        for (let i = 0; i < panel.resources.length; ++i)
            if (panel.resources[i].objectName === "seekTimer")
                return panel.resources[i]
        return null
    }

    // After the rest of the source is listed: the search selected nothing late.
    function noLateJump(core, panel, all, target, current, why) {
        loadAll(core, panel, all)
        wait(200)
        compare(panel.grid.currentIndex, current, why + ": the current tile is where it was")
        verify(!panel.grid.isSelected(target), why + ": the search selected nothing")
    }

    function test_a_second_show_asset_of_another_projects_asset_ends_the_first() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const current = panel.grid.currentIndex
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        const other = ws + "q/elsewhere"
        panel.showAsset(other, false)
        compare(panel.selection.active, other, "the Inspector shows the second")
        noLateJump(core, panel, all, target, current, "another project's asset")
        compare(panel.selection.active, other, "and still does")
    }

    function test_a_failed_page_ends_the_search() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const current = panel.grid.currentIndex
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        answer(core, open(core, "assets.query")[0], Shapes.refusal("store.io", "The index is busy."))
        tryVerify(() => !!panel.assets.error, 2000, "the page failed")
        tryVerify(() => panel._seekRef === "", 2000, "the search ended")
        // The model asks the page again by itself; the rest come in.
        noLateJump(core, panel, all, target, current, "after a failed page")
        compare(panel.selection.active, target, "the Inspector still shows it")
    }

    function test_pages_with_no_rows_end_the_search_at_the_idle_guard() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        panel.showAssetIdleTicksMax = 6
        const held = panel.grid.count
        const timer = seekTimerOf(panel)
        verify(timer, "the search tick")
        searchFor(core, panel, ref(all[850].asset_id))
        verify(timer.running, "it ticks while the search lasts")
        // Pages that add no row but carry a cursor: after two, the model stops paging.
        const empty = c => ({status: "ok", artifacts: [], summary_text: "",
                             structured: {assets: [], next_cursor: c.args.cursor, total: all.length}})
        tryVerify(() => {
            for (const c of open(core, "assets.query"))
                answer(core, c, empty(c))
            return panel._seekRef === ""
        }, 2000, "the idle guard ends the search")
        verify(!timer.running, "the tick has stopped")
        compare(panel.grid.count, held)
    }

    function test_hiding_the_panel_ends_the_search() { // spec: APP-145, APP-147
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const current = panel.grid.currentIndex
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        panel.visible = false
        loadAll(core, panel, all)
        wait(200)
        panel.visible = true
        noLateJump(core, panel, all, target, current, "hidden and shown again")
    }

    function test_ctrl_space_during_a_search_ends_it() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.setCurrent(4)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        keyClick(Qt.Key_Space, Qt.ControlModifier)
        verify(panel.grid.isSelected(ref(all[4].asset_id)), "the user's toggle")
        noLateJump(core, panel, all, target, 4, "Ctrl+Space")
        verify(panel.grid.isSelected(ref(all[4].asset_id)), "the user's toggle stays")
    }

    function test_ctrl_right_during_a_search_ends_it() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.setCurrent(4)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        keyClick(Qt.Key_Right, Qt.ControlModifier)
        compare(panel.grid.currentIndex, 5, "the user moved the current tile")
        noLateJump(core, panel, all, target, 5, "Ctrl+Right")
    }

    function test_opening_a_stack_during_a_search_ends_it() { // spec: APP-145, APP-147
        const core = makeCore()
        const all = plain(1000)
        all[3] = Shapes.assetSummary("p", "hero", {runs_waiting: 1})
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.setCurrent(3)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        keyClick(Qt.Key_Return)
        compare(panel.grid.expandedRef, ref("hero"), "the stack opens")
        noLateJump(core, panel, all, target, 3, "Return")
        compare(panel.grid.expandedRef, ref("hero"), "the stack stays open on its tile")
    }

    function test_quick_look_during_a_search_ends_it() { // spec: APP-145, APP-143
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.setCurrent(2)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        keyPress(Qt.Key_Space)
        compare(panel.quickLookRef, ref(all[2].asset_id), "quick look shows the current tile")
        noLateJump(core, panel, all, target, 2, "quick look")
        compare(panel.quickLookRef, ref(all[2].asset_id), "and still does")
        keyRelease(Qt.Key_Space)
    }

    function test_a_filter_change_ends_the_search() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        panel.setFilter({field: "status", value: "draft"}, false)
        // The fake lists every asset under any status: the old search could find it there.
        loadPanel(core, panel, all)
        noLateJump(core, panel, all, target, panel.grid.currentIndex, "a filter change")
    }

    function test_a_sort_change_ends_the_search() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        panel.toolbar.sortChosen(panel.toolbar.sorts[1].sort)
        tryVerify(() => panel.sortIndex === 1, 2000, "sorted anew")
        loadPanel(core, panel, all)
        noLateJump(core, panel, all, target, panel.grid.currentIndex, "a sort change")
    }

    function test_a_reload_during_a_search_does_not_end_it() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        wait(1100) // a reload comes at most once a second after the last one started
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "new_one", change: "created"})
        answerUntil(core, all, () => panel.grid.currentIndex === panel.assets.rowOf(target) && panel.grid.currentIndex >= 0,
                    "found after the reload")
        compare(panel.selection.refs, [target])
        verify(panel.grid.isSelected(target), "selected")
        tryVerify(() => rowInView(panel, panel.grid.currentIndex), 2000, "in view")
    }

    function test_a_trash_above_the_current_tile_does_not_end_the_search() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        panel.grid.setCurrent(5)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: all[1].asset_id, change: "trashed"})
        tryVerify(() => panel.assets.rowOf(ref(all[1].asset_id)) < 0, 2000, "trashed")
        const rest = all.filter((a, i) => i !== 1)
        answerUntil(core, rest, () => panel.assets.rowOf(target) >= 0 && panel.grid.currentIndex === panel.assets.rowOf(target),
                    "found after the trash")
        compare(panel.selection.refs, [target])
    }

    function test_a_slow_page_is_waited_for() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        verify(panel.showAssetIdleTicksMax === 600, "about 30 s by default")
        // The guard scaled down 20 times (1.5 s); the page held 0.5 s, past the old 5 s guard
        // scaled the same way (0.25 s).
        panel.showAssetIdleTicksMax = 30
        loadPanel(core, panel, all)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        wait(500)
        verify(panel._seekRef === target, "still searching while the page is out")
        answerUntil(core, all, () => panel.grid.currentIndex === 850, "found when the pages land")
        compare(panel.selection.refs, [target])
    }

    function test_the_tooltip_stays_inside_the_grids_right_edge() { // spec: APP-147
        const core = makeCore()
        const all = []
        for (let i = 0; i < 40; ++i)
            all.push(Shapes.assetSummary("p", "a" + String(i).padStart(4, "0"),
                                         {last_change: {to: "draft", by: "y".repeat(2000), utc: "2026-12-01T00:00:00Z"}}))
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        const tip = g.tooltip
        g.hoveredIndex = g.columns - 1
        tryVerify(() => tip.opened && tip.text.indexOf(all[g.columns - 1].asset_id) === 0, 3000, "the last column's tooltip")
        verify(tip.width > 300, "a wide tooltip: " + tip.width)
        verify(tip.x >= 0 && tip.x + tip.width <= g.width + 0.5, "inside the grid: " + tip.x + " + " + tip.width + " of " + g.width)
    }

    // ---- fix round 4 ---------------------------------------------------------------------------

    function test_a_waiting_show_asset_takes_the_keyboard_at_the_call_only() { // spec: APP-145, APP-138
        const core = makeCore()
        const all = plain(30)
        const panel = makePanel(core)
        const target = ref(all[7].asset_id)
        panel.showAsset(target, true)
        verify(panel.grid.activeFocus, "the keyboard at the call")
        // The user goes to the search field before the list is in.
        panel.toolbar.searchField.forceActiveFocus()
        verify(panel.toolbar.searchField.activeFocus)
        loadPanel(core, panel, all)
        tryVerify(() => panel.grid.currentIndex === 7, 2000, "shown once loaded")
        compare(panel.selection.refs, [target])
        verify(panel.toolbar.searchField.activeFocus, "the search field keeps the keyboard")
        verify(!panel.grid.activeFocus)
    }

    function test_a_waiting_show_asset_ends_on_the_users_change_data() {
        return [{tag: "filter", change: "filter"}, {tag: "sort", change: "sort"},
                {tag: "hidden and shown", change: "hide"}, {tag: "another project", change: "project"}]
    }

    function test_a_waiting_show_asset_ends_on_the_users_change(data) { // spec: APP-145
        const core = makeCore()
        const p = plain(30)
        const q = []
        for (let i = 0; i < 30; ++i)
            q.push(Shapes.assetSummary("q", "a" + String(i).padStart(4, "0")))
        const all = p.concat(q)
        const panel = makePanel(core)
        const target = ref(p[7].asset_id)
        panel.showAsset(target, false)
        // Every value Selection.active takes from here: never the asset, not even for a moment.
        const seen = []
        panel.selection.activeChanged.connect(() => seen.push(panel.selection.active))
        if (data.change === "filter") {
            panel.setFilter({field: "status", value: "draft"}, false)
        } else if (data.change === "sort") {
            panel.toolbar.sortChosen(panel.toolbar.sorts[1].sort)
        } else if (data.change === "hide") {
            panel.visible = false
        } else {
            core.project = "q"
            tryVerify(() => panel.source === "project:q", 2000)
            // The list asks project q only (p's first page given up), as a core would answer.
            tryVerify(() => {
                const asked = open(core, "assets.query")
                return asked.length > 0 && asked.every(c => c.args.project === "q")
            }, 2000, "project q is asked")
        }
        loadPanel(core, panel, all, 30)
        if (data.change === "hide")
            panel.visible = true
        wait(200)
        answerQueries(core, all)
        verify(!panel.grid.isSelected(target), "nothing selected")
        verify(panel.selection.refs.indexOf(target) < 0, "not in Selection")
        verify(panel.selection.active !== target, "Selection.active doesn't name it: " + panel.selection.active)
        verify(seen.indexOf(target) < 0, "Selection.active never named it: " + JSON.stringify(seen))
    }

    // Branch audit L-1: a showAsset of workspace 1's asset, searching or waiting for the list,
    // ends when the session switches to workspace 2, whose list holds an asset with the same
    // project and asset id: nothing is selected, and the old ref finds no row.
    function test_a_show_asset_ends_at_a_switch_to_another_workspace_data() {
        return [{tag: "searching", n: 1000, loaded: true}, {tag: "waiting for the list", n: 10, loaded: false}]
    }

    function test_a_show_asset_ends_at_a_switch_to_another_workspace(data) { // spec: APP-145
        const ws2 = "lil://fedcba9876543210/"
        const core = makeCore()
        const panel = makePanel(core)
        if (data.loaded)
            loadPanel(core, panel, plain(data.n))
        else
            tryVerify(() => open(core, "assets.query").length > 0, 5000, "a query is out")
        const target = ref("zz_target")
        panel.showAsset(target, false)
        compare(data.loaded ? panel._seekRef : panel._pendingShow, target, "the show is under way")
        const seen = []
        panel.selection.activeChanged.connect(() => seen.push(panel.selection.active))
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        // The new connection's snapshot of the topic followed: the list reloads.
        core.emit("workspace", "snapshot", {})
        const other = plain(data.n).map(a => Object.assign(a, {ref: ws2 + "p/" + a.asset_id}))
        other.splice(3, 0, Shapes.assetSummary("p", "zz_target", {ref: ws2 + "p/zz_target"}))
        answerUntil(core, other, () => panel.assets.loaded && panel.grid.refAt(0).startsWith(ws2)
                                       && panel.grid.count >= Math.min(200, other.length), "workspace 2's list")
        wait(300)
        answerQueries(core, other)
        compare(panel.assets.rowOf(ws2 + "p/zz_target"), 3, "workspace 2's ref finds its row")
        compare(panel.assets.rowOf(target), -1, "workspace 1's ref finds none")
        compare(panel._seekRef, "", "the search ended")
        compare(panel._pendingShow, "", "the waiting show ended")
        compare(panel.selection.refs, [], "nothing selected")
        verify(!panel.selection.active, "Selection.active names nothing: " + panel.selection.active)
        verify(seen.indexOf(ws2 + "p/zz_target") < 0, "never workspace 2's asset: " + JSON.stringify(seen))
    }

    function test_a_waiting_show_asset_is_shown_when_a_source_appears() { // spec: APP-145
        const core = makeCore({project: ""})
        const all = plain(30)
        const panel = makePanel(core)
        compare(panel.source, "")
        const target = ref(all[7].asset_id)
        panel.showAsset(target, false)
        compare(panel.selection.active, target, "the Inspector shows it meanwhile")
        core.project = "p"
        loadPanel(core, panel, all)
        tryVerify(() => panel.grid.currentIndex === 7, 2000, "shown once the source has loaded")
        compare(panel.selection.refs, [target])
    }

    function test_show_asset_before_the_panel_is_shown_shows_it_at_once() { // spec: APP-145, APP-019
        const core = makeCore()
        const all = plain(30)
        const panel = makePanel(core, false)
        const target = ref(all[7].asset_id) + "@1.0.0"
        panel.showAsset(target, false)
        compare(panel.selection.active, target, "the Inspector shows it at once, the unlisted way")
        wait(100)
        compare(core.calls.filter(c => c.name === "assets.query").length, 0, "nothing read before shown")
        panel.shown = true
        loadPanel(core, panel, all)
        tryVerify(() => panel.grid.currentIndex === 7, 2000, "the grid selects it once the list is in")
        compare(panel.selection.refs, [ref(all[7].asset_id)])
    }

    function test_the_source_a_waiting_show_asset_waits_for_keeps_it_shown() { // spec: APP-145
        const core = makeCore({project: ""})
        const all = plain(30)
        const panel = makePanel(core)
        compare(panel.source, "")
        const target = ref(all[7].asset_id)
        panel.showAsset(target, true)
        compare(panel.selection.active, target)
        // Every value Selection.active takes from here, until the grid selects the asset.
        const seen = []
        panel.selection.activeChanged.connect(() => seen.push(panel.selection.active))
        core.project = "p"
        tryVerify(() => panel.source === "project:p", 2000)
        compare(panel.selection.active, target, "still shown as the source appears")
        tryVerify(() => open(core, "assets.query").some(c => c.args.project === "p"), 2000, "the first page is out")
        compare(panel.selection.active, target, "still shown while the first page is out")
        // The first page fails: still shown, and the call still waits.
        for (const c of open(core, "assets.query"))
            answer(core, c, Shapes.refusal("caller.not_allowed", "Not now."))
        tryVerify(() => !!panel.assets.error, 2000, "the page failed")
        wait(100)
        compare(panel.selection.active, target, "still shown with the page failed")
        compare(panel._pendingShow, target, "the call still waits")
        verify(seen.every(v => v === target), "Selection.active never left it: " + JSON.stringify(seen))
        // The page in, the asset listed: the grid selects it.
        panel.assets.reload()
        loadPanel(core, panel, all)
        tryVerify(() => panel.grid.currentIndex === 7, 2000, "selected once listed")
        compare(panel.selection.refs, [target])
        compare(panel.selection.active, target)
    }

    function test_a_trashed_current_tile_hands_current_to_the_next() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        focusGrid(panel)
        g.setCurrent(5)
        compare(g.currentRef, ref(all[5].asset_id))
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: all[5].asset_id, change: "trashed"})
        tryVerify(() => panel.assets.rowOf(ref(all[5].asset_id)) < 0, 2000, "trashed")
        tryVerify(() => g.currentRef === g.refAt(g.currentIndex), 2000, "currentRef names the tile now current: "
                  + g.currentRef + " / " + g.refAt(g.currentIndex))
        compare(g.currentRef, ref(all[6].asset_id))
        compare(panel.assets.anchorRef, ref(all[6].asset_id), "the reload's anchor follows it")
        keyPress(Qt.Key_Space)
        compare(panel.quickLookRef, ref(all[6].asset_id), "Space shows that asset")
        keyRelease(Qt.Key_Space)
        // A reload keeps it.
        const rest = all.filter((a, i) => i !== 5)
        const n = core.calls.length
        wait(1100)
        core.emit("workspace", "event", {kind: "rescan"})
        answerUntil(core, rest, () => core.calls.slice(n).some(c => c.name === "assets.query"), "reloaded")
        wait(200)
        answerQueries(core, rest)
        compare(g.currentRef, ref(all[6].asset_id))
        compare(g.currentIndex, panel.assets.rowOf(ref(all[6].asset_id)))
    }

    function test_quick_look_closes_when_its_asset_leaves_the_list() { // spec: APP-143, APP-157
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.setCurrent(3)
        keyPress(Qt.Key_Space)
        compare(panel.quickLookRef, ref(all[3].asset_id))
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: all[3].asset_id, change: "trashed"})
        tryVerify(() => !panel.quickLook.open, 2000, "quick look closes with its asset gone")
        keyRelease(Qt.Key_Space)
    }

    function test_quick_look_closes_when_a_reload_drops_its_asset() { // spec: APP-143, APP-157
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        focusGrid(panel)
        panel.grid.setCurrent(3)
        keyPress(Qt.Key_Space)
        compare(panel.quickLookRef, ref(all[3].asset_id))
        // A rescan: the reload (a reset) answers without that row.
        const rest = all.filter((a, i) => i !== 3)
        const n = core.calls.length
        wait(1100)
        core.emit("workspace", "event", {kind: "rescan"})
        answerUntil(core, rest, () => core.calls.slice(n).some(c => c.name === "assets.query"), "reloaded")
        tryVerify(() => panel.assets.rowOf(ref(all[3].asset_id)) < 0, 2000, "the row is gone")
        tryVerify(() => !panel.quickLook.open, 2000, "quick look closes with its asset gone")
        compare(panel.quickLookRef, "")
        keyRelease(Qt.Key_Space)
    }

    function test_the_users_act_replaces_the_unlisted_asset_at_once() { // spec: APP-145
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const g = panel.grid
        focusGrid(panel)
        g.selectRow(2, "only")
        const other = ws + "q/elsewhere"
        panel.showAsset(other, false)
        compare(panel.selection.active, other)
        // Ctrl+Left moves the current tile only (no selection edit): the act alone replaces it.
        keyClick(Qt.Key_Left, Qt.ControlModifier)
        compare(g.currentIndex, 1)
        compare(panel.selection.active, ref(all[2].asset_id), "the grid's own state at once: the first selected ref")
        compare(panel.selection.refs, [ref(all[2].asset_id)])
        // With no unlisted asset shown, an ordinary key writes Selection once (the edit's own write).
        let writes = 0
        const count = () => ++writes
        panel.selection.selectionChanged.connect(count)
        keyClick(Qt.Key_Right)
        panel.selection.selectionChanged.disconnect(count)
        compare(g.currentIndex, 2)
        compare(writes, 1, "one Selection write for the key")
    }

    function test_a_source_change_clears_the_selection_at_once() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        panel.grid.selectRow(2, "only")
        compare(panel.selection.refs, [ref(all[2].asset_id)])
        core.project = "q"
        tryVerify(() => panel.source === "project:q", 2000)
        compare(panel.selection.source, "project:q")
        compare(panel.selection.refs, [], "no asset of the old source")
        compare(panel.selection.active, "")
        compare(panel.selection.rows, [])
        // The new source's first page fails: still nothing of the old one.
        tryVerify(() => open(core, "assets.query").some(c => c.args.project === "q"), 2000, "q is read")
        for (const c of open(core, "assets.query"))
            answer(core, c, Shapes.refusal("store.io", "The index is busy."))
        tryVerify(() => !!panel.assets.error, 2000, "q's page failed")
        wait(100)
        compare(panel.selection.refs, [])
        compare(panel.selection.active, "")
    }

    // A candidate is a take waiting (APP-163, the glossary's take): the tile's badge, its accessible
    // name and the filter's chip say so; the filter keeps the status id.
    function test_a_candidate_reads_as_a_take_waiting() { // spec: APP-147, APP-157, APP-163
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "take", {status: "candidate", runs_waiting: 1})]
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const tile = tileOf(panel, "take")
        compare(shownItem(tile, "statusBadge").text, "Take waiting")
        verify(tile.Accessible.name.indexOf(", Take waiting") > 0, tile.Accessible.name)
        verify(tile.Accessible.name.indexOf("candidate") < 0, tile.Accessible.name)
        focusGrid(panel)
        panel.grid.selectRow(0, "only")
        keyPress(Qt.Key_Space)
        const qlName = find(panel.quickLook, "quickLookName").text
        keyRelease(Qt.Key_Space)
        verify(qlName.indexOf(" · Take waiting") > 0, "quick look: " + qlName)
        panel.setFilter({field: "status", value: "candidate"}, false)
        const chip = () => find(panel.chips, "filterChip_status_0")
        tryVerify(() => chip() !== null, 2000, "the chip")
        compare(chip().text, "Status: Take waiting")
        compare(chip().Accessible.name, "Remove filter: Status Take waiting")
        verify(JSON.stringify(panel.filters.status).indexOf("\"candidate\"") >= 0, JSON.stringify(panel.filters))
    }

    function test_long_status_and_version_badges_stay_inside_their_tile_data() {
        return [{tag: "96 px", px: 96}, {tag: "160 px", px: 160}]
    }

    function test_long_status_and_version_badges_stay_inside_their_tile(data) { // spec: APP-147, APP-156
        const core = makeCore()
        const all = [Shapes.assetSummary("p", "long", {status: "s".repeat(60), approved_version: "v".repeat(40),
                                                       runs_waiting: 2, open_notes: 1, working_doc: true,
                                                       external: true, needs_repair: true})]
        const panel = makePanel(core)
        panel.tilePx = data.px
        loadPanel(core, panel, all)
        const tile = tileOf(panel, "long")
        tryVerify(() => tile.tilePx === data.px, 2000)
        wait(50)
        const xIn = item => item.mapToItem(tile, 0, 0).x
        const frame = find(tile, "picture")
        const frameRight = xIn(frame) + frame.width
        const leftmost = names => Math.min.apply(null, names.map(n => find(tile, n)).filter(i => i && i.visible).map(xIn))
        const status = find(tile, "statusBadge")
        const version = find(tile, "versionBadge")
        verify(status && version, "both badges")
        const counters = leftmost(["runsBadge", "notesBadge"])
        const marks = leftmost(["markWorkingDoc", "markExternal", "markRepair", "stackButton"])
        verify(xIn(status) + status.width <= counters + 0.5,
               "the status left of the counters: " + (xIn(status) + status.width) + " <= " + counters)
        verify(xIn(version) + version.width <= marks + 0.5,
               "the version left of the marks: " + (xIn(version) + version.width) + " <= " + marks)
        verify(xIn(version) + version.width <= frameRight && xIn(status) + status.width <= frameRight, "inside the tile")
        for (const b of [status, version]) {
            const label = b.children[0]
            verify(label.x >= -0.5 && label.x + label.width <= b.width + 0.5,
                   b.objectName + "'s text drawn inside it: " + label.x + " + " + label.width + " of " + b.width)
            verify(label.truncated, b.objectName + "'s text is cut")
        }
    }

    function test_an_unlisted_asset_stays_active_when_the_grid_prunes() { // spec: APP-145
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        panel.grid.selectRow(2, "only")
        const other = ws + "q/elsewhere"
        panel.showAsset(other, false)
        compare(panel.selection.active, other)
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: all[2].asset_id, change: "trashed"})
        tryVerify(() => panel.selection.refs.length === 0, 2000, "the trashed asset leaves Selection.refs")
        compare(panel.selection.active, other, "the unlisted asset stays shown")
        // What the user does replaces it.
        const t = tileOf(panel, all[4].asset_id)
        mouseClick(t, t.width / 2, 20)
        tryVerify(() => panel.selection.active === ref(all[4].asset_id), 2000, "a tap replaces it")
    }

    function test_a_failed_page_with_rows_shown_offers_try_again() { // spec: APP-157
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const m = panel.assets
        verify(m.canFetchMore(m.index(-1, -1)))
        m.fetchMore(m.index(-1, -1))
        tryVerify(() => open(core, "assets.query").length === 1, 2000, "a page asked")
        answer(core, open(core, "assets.query")[0], Shapes.refusal("caller.not_allowed", "Paging is off."))
        tryVerify(() => panel.staleLine.visible, 2000, "the stale line")
        const text = panel.staleLine.children.filter(c => c.text !== undefined && c.objectName !== "staleTryAgain")
                                             .map(c => c.text).join(" ")
        verify(text.indexOf("couldn't be read again") >= 0 && text.indexOf("Paging is off.") >= 0, "its error: " + text)
        const again = find(panel.staleLine, "staleTryAgain")
        verify(again && again.visible, "Try again beside it")
        const firstPages = () => core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1 && !c.args.cursor).length
        const before = firstPages()
        mouseClick(again)
        tryVerify(() => firstPages() === before + 1, 2000, "Try again reads the list again")
    }

    function test_the_stack_buttons_press_during_a_search_ends_it() { // spec: APP-145, APP-156
        const core = makeCore()
        const all = plain(1000)
        all[3] = Shapes.assetSummary("p", "hero", {runs_waiting: 1})
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const target = ref(all[850].asset_id)
        searchFor(core, panel, target)
        verify(TestInput.accessiblePress(find(tileOf(panel, "hero"), "stackButton")), "pressed")
        compare(panel.grid.expandedRef, ref("hero"))
        noLateJump(core, panel, all, target, 3, "the stack button's press")
        compare(panel.grid.expandedRef, ref("hero"), "the stack stays open")
    }

    function test_another_projects_asset_starts_no_search() { // spec: APP-145
        const core = makeCore()
        const all = plain(1000)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const asked = cursorsAsked(core).length
        panel.showAsset(ws + "q/" + all[850].asset_id, false)
        wait(300)
        compare(cursorsAsked(core).length, asked, "no page asked for it")
        compare(panel._seekRef, "")
    }

    function test_quick_look_asks_the_smallest_large_size_that_covers_the_panel() { // spec: APP-143, P4c-R14
        const core = makeCore()
        const all = plain(12)
        const panel = makePanel(core)
        loadPanel(core, panel, all)
        const win = panel.Window.window
        const sizes = []
        for (const [w, h] of [[1280, 800], [900, 600]]) {
            win.width = w
            win.height = h
            tryVerify(() => panel.width === w, 2000)
            focusGrid(panel)
            panel.grid.setCurrent(1)
            keyPress(Qt.Key_Space)
            verify(panel.quickLook.open)
            const need = Math.max(panel.quickLook.width, panel.quickLook.height) * Screen.devicePixelRatio
            const want = need <= 1024 ? 1024 : need <= 2048 ? 2048 : 4096
            const pic = find(panel.quickLook, "quickLookPicture")
            compare(pic.largePx, want, "at " + w + " x " + h)
            tryVerify(() => core.calls.some(c => c.name === "app/thumbs.request" && c.args.large_px === want), 2000,
                      "asked at " + want)
            sizes.push(want)
            keyRelease(Qt.Key_Space)
        }
        verify(sizes[0] !== sizes[1], "two panel sizes, two large sizes: " + sizes)
        win.width = 1280
        win.height = 800
    }

    // The PNG maker's canvas, made in a panel's window.
    Component {
        id: pngCanvasComponent
        Rectangle {
            width: 64
            height: 64
            gradient: Gradient {
                GradientStop { position: 0; color: "#7aa2f7" }
                GradientStop { position: 1; color: "#f7768e" }
            }
        }
    }

    function test_quick_look_reads_speed_at_each_open_and_fills_the_panel() { // spec: APP-038, APP-143, P4c-R27
        const core = makeCore()
        const all = plain(12)
        const dir = TestFiles.newDir("browser-loupe")
        TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, loupe: "speed"}))
        const panel = makePanel(core)
        panel.stateDir = dir
        loadPanel(core, panel, all)
        // A 512-tier render of a 3:2 picture: its long side is the box asked.
        const scale = Math.max(100, Math.min(400, Math.round(Screen.devicePixelRatio * 100))) / 100
        const box = Math.min(2048, Math.round(512 * scale))
        const canvas = createTemporaryObject(pngCanvasComponent, panel)
        const file = TestFiles.newDir("browser-png") + "/s.png"
        let saved = false
        canvas.grabToImage(r => { saved = r.saveToFile(file) }, Qt.size(box, Math.round(box * 2 / 3)))
        tryVerify(() => saved, 10000, "the render is made")
        focusGrid(panel)
        panel.grid.setCurrent(1)
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open)
        const pic = find(panel.quickLook, "quickLookPicture")
        verify(!pic.quality, "Speed, as kept")
        compare(pic.largePx, 0)
        const p = pic.path
        const asked = () => core.calls.filter(c => c.name === "app/thumbs.request" && c.args.items.some(i => i.path === p))
        tryVerify(() => asked().some(c => c.args.tier === 512), 2000, "the 512 tier asked")
        verify(!asked().some(c => c.args.large_px), "no large size under Speed")
        // Its render fills the panel's picture.
        for (const c of open(core, "app/thumbs.request").filter(c => c.args.tier === 512 && c.args.items.some(i => i.path === p)))
            answer(core, c, {status: "ok", thumbs: [{path: p, sha256: "c".repeat(64), media_kind: "image", renderer: "image@1",
                                                     state: "ready", px: box, file: file}]})
        tryCompare(pic, "pictureState", "ready", 5000)
        const r = pic.pictureRect
        verify(Math.abs(r.width - pic.width) < 1e-6 || Math.abs(r.height - pic.height) < 1e-6,
               "fills: " + r.width + " x " + r.height + " in " + pic.width + " x " + pic.height)
        verify(r.width > box / Screen.devicePixelRatio, "the 512 tier scaled up")
        keyRelease(Qt.Key_Space)
        // Changed to Quality between two opens: the next open asks a large size.
        compare(ShellState.setLoupeQuality(dir, "quality"), "")
        keyPress(Qt.Key_Space)
        verify(panel.quickLook.open)
        const pic2 = find(panel.quickLook, "quickLookPicture")
        verify(pic2.quality, "Quality, read again")
        verify([1024, 2048, 4096].indexOf(pic2.largePx) >= 0, "a large size: " + pic2.largePx)
        tryVerify(() => asked().some(c => c.args.large_px === pic2.largePx), 2000, "the large size asked")
        keyRelease(Qt.Key_Space)
    }

    // ---- Task 15: the source's own rule -------------------------------------------------------

    function test_all_projects_lists_and_pages_to_any_projects_asset() { // spec: APP-145, APP-157
        const core = makeCore()
        const all = plain(450).concat([Shapes.assetSummary("q", "far_away")])
        const panel = makePanel(core)
        loadPanel(core, panel, all.filter(a => a.project === "p"))
        panel.chooseSource("all")
        compare(panel.source, "all")
        loadPanel(core, panel, all)
        verify(open(core, "assets.query").every(c => c.args.project === undefined), "no project asked")
        // Listed: selected.
        panel.showAsset(ref(all[3].asset_id), false)
        compare(panel.grid.currentIndex, 3)
        // Another project's asset, not listed yet: a search pages forward to it.
        const target = ws + "q/far_away"
        panel.showAsset(target, false)
        compare(panel.selection.active, target, "shown the unlisted way at once")
        tryVerify(() => {
            answerQueries(core, all)
            return panel.assets.rowOf(target) >= 0 && panel.selection.refs[0] === target
        }, 5000, "found and selected")
        compare(panel.grid.currentIndex, panel.assets.rowOf(target))
    }

    function test_the_inbox_lists_no_asset() { // spec: APP-145, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        loadPanel(core, panel, plain(3))
        panel.chooseSource("inbox")
        compare(panel.source, "inbox")
        // The grid's own pages (the source list counts the Inbox with a read of 500, the watch line
        // reads the watch with one of 1).
        const pages = () => open(core, "inbox.list").filter(c => c.args.limit !== 500 && c.args.limit !== 1)
        tryVerify(() => pages().length > 0, 2000, "the Inbox is read")
        compare(pages()[0].args.state, "new")
        answer(core, pages()[0], Shapes.inboxPage([Shapes.inboxEntry("imp_1", "render.png")]))
        tryVerify(() => panel.grid.count === 1, 2000, "listed")
        const asked = core.calls.filter(c => c.name === "inbox.list").length
        const target = ref("a0001")
        compare(panel._sourceMayList(target), false, "the Inbox lists no ref")
        panel.showAsset(target, false)
        compare(panel.selection.active, target, "the Inspector shows it")
        compare(panel.selection.refs, [], "nothing selected in the grid")
        wait(300)
        compare(panel._seekRef, "", "no search")
        compare(core.calls.filter(c => c.name === "inbox.list").length, asked, "no page asked for it")
    }
}
