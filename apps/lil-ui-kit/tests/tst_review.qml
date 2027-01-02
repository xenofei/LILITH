// The Review panel's Grid view (APP-112, APP-161, APP-163, APP-143, CORE-026, CORE-027, CORE-052,
// CORE-152; P4c-R8, P4c-R14, P4c-R16, P4c-R24, P4c-R25; Appendix H "Takes", "Organising tools";
// Appendix J "Review", "Shortcut map"): the open rounds and their takes from AssetDetail's `takes`
// (fixtures with and without `take` fields), QA chips from the run's `qa` block by the take's primary
// file, the culling keys on the current take with `review_view: "grid"` (one call at a time), the
// label keys and B on the shown asset, the view keys, the sign-off bar (the takes chosen, one round,
// the bump, the rounds kept open, its answers), the automatic pick's banner and its Override, the
// states in words (no asset, reading, nothing to review, gone, a failed read, not connected), plain
// text for hostile strings, the first paint of 500 takes, and the accessibility walk. The panel runs
// in a window of its own at the shell's 1280 x 800, on FakeCore and the core's own shapes
// (CoreShapes.js).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "../qml/panels/review/TakeRoles.js" as TakeRoles

TestCase {
    id: tc
    name: "Review"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    // Round 1 (signed off as 1.0.0), round 2 (open, with `take` fields), round 3 (open, without).
    readonly property string r1: "r_20261101_0900"
    readonly property string r2: "r_20261120_0900"
    readonly property string r3: "r_20261201_0900"
    readonly property string r4: "r_20261205_0900"
    readonly property string r5: "r_20261207_0900"

    Component {
        id: fakeComponent
        FakeCore {
            project: "p"
            // The id the refs name (`ws`): a ref's first segment is its workspace's id.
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
            readonly property alias outside: outside
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            // Somewhere for the keyboard outside the panel.
            Item {
                id: outside
                width: 1
                height: 1
            }

            ReviewPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Review"
                shown: true
            }
        }
    }

    A11yWalk { id: walk }

    Component {
        id: tipComponent
        PlainToolTip {}
    }

    Component {
        id: chipsComponent
        QaChips {}
    }

    // The last panel's window.
    property var host: null

    function cleanup() {
        Thumbs.core = null
        host = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function ref(id) {
        return ws + "p/" + id
    }

    function makeCore(over) {
        return createTemporaryObject(fakeComponent, tc, over || {})
    }

    // The panel in its window, active, with a Selection and a shell.
    function makePanel(core) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        verify(host, "the panel's window")
        // The size these tests count columns, chips and thumbnails at.
        host.panel.tilePx = 160
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = shellComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window is active")
        tc.host = host
        return host.panel
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function callsOf(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    function lastArgs(core, name) {
        const list = callsOf(core, name)
        return list.length > 0 ? list[list.length - 1].args : null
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

    function findAll(item, name, out) {
        const list = out || []
        if (!item)
            return list
        if (item.objectName === name && item.visible)
            list.push(item)
        for (let i = 0; i < item.children.length; ++i)
            findAll(item.children[i], name, list)
        return list
    }

    // A run of `n` takes with `take` fields (t1.png ...), each with `flags[t]` and `ratings[t]`.
    function takesRun(runId, created, n, flags, ratings, extra) {
        const files = []
        for (let t = 1; t <= n; ++t) {
            const f = {take: t, primary: true}
            if (flags && flags[t])
                f.flag = flags[t]
            if (ratings && ratings[t])
                f.rating = ratings[t]
            files.push(Shapes.runFile(runId, "t" + t + ".png", f))
        }
        return Shapes.candidateRun(runId, "open", created, files, extra)
    }

    // A run without `take` fields: each candidate file is its own take, in file order.
    function legacyRun(runId, created, names, extra) {
        return Shapes.candidateRun(runId, "open", created, names.map(n => Shapes.runFile(runId, n)), extra)
    }

    function closedRun() {
        return Shapes.candidateRun(r1, "selected", "2026-11-01T09:00:00Z", [Shapes.runFile(r1, "a.png")],
                                   {selected: ["a.png"], signed_off: {by: "user", date: "2026-11-01", version: "1.0.0"}})
    }

    // `asset.get`'s answer for `id` with `runs`, approved as 1.0.0 (no automatic pick).
    function detailOf(id, runs, over) {
        return Shapes.tool(Object.assign(Shapes.assetGetResult("p", id),
                                         {candidate_runs: runs, version: "1.0.0", approved_version: "1.0.0"}, over || {}))
    }

    // Round 2 (4 takes, `take` fields) and round 3 (2 takes, none), after round 1, closed.
    function twoRounds(id, flags2, flags3, extra2) {
        const r3files = ["c1.png", "c2.png"].map((n, i) => Shapes.runFile(r3, n, flags3 && flags3[i + 1] ? {flag: flags3[i + 1]} : {}))
        return detailOf(id, [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, flags2, {2: 4}, extra2),
                             Shapes.candidateRun(r3, "open", "2026-12-01T09:00:00Z", r3files)])
    }

    // `answer` with `version` approved (as a sign-off of it leaves the asset).
    function approved(answer, version) {
        answer.structured.approved_version = version
        answer.structured.version = version
        return answer
    }

    // Shows `id` through showView and answers its read with `answer`.
    function showAsset(core, panel, id, answer) {
        panel.showView({ref: ref(id), view: "grid"}, true)
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "the asset is read")
        core.respond(open(core, "asset.get")[0].id, answer)
        tryVerify(() => panel.detail.loaded, 3000, "the asset is in")
        wait(0)
    }

    function headings(panel) {
        return findAll(panel.grid, "roundHeading").map(t => t.text)
    }

    function cells(panel) {
        return findAll(panel.grid, "takeCell")
    }

    function cellNamed(panel, round, take) {
        return cells(panel).find(c => c.round === round && c.take === take) || null
    }

    function chipTexts(cell) {
        return findAll(cell, "qaChipText").map(t => t.text)
    }

    function focusGrid(panel) {
        panel.grid.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.grid.activeFocus, 2000, "the grid has the keyboard")
    }

    function current(panel) {
        return [panel.grid.currentRunId, panel.grid.currentTake]
    }

    // Answers every open `asset.mark`, as they go out.
    function answerMarks(core) {
        for (let n = 0; n < 100 && open(core, "asset.mark").length > 0; ++n) {
            for (const c of open(core, "asset.mark"))
                core.respond(c.id, Shapes.markResult(0, null))
        }
    }

    function markArgs(core) {
        return callsOf(core, "asset.mark").map(c => c.args)
    }

    // `id`'s detail read again from `answer` (an `asset:` snapshot), and the panel told.
    function snap(core, id, answer) {
        const before = tc.updates
        core.emit("asset:" + ref(id), "snapshot", JSON.parse(JSON.stringify(answer.structured)))
        tryVerify(() => tc.updates > before, 2000, "the detail is read again")
        wait(0)
    }

    // The detail's updated() signals, counted (watchUpdates).
    property int updates: 0
    function watchUpdates(panel) {
        panel.detail.updated.connect(() => tc.updates++)
    }

    function signoffArgs(core) {
        return callsOf(core, "asset.signoff").map(c => c.args)
    }

    // ---- rounds and takes ---------------------------------------------------------------------

    function test_rounds_and_takes() { // spec: APP-161, APP-163, APP-112, P4c-R24
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        // The open rounds only, oldest first, each under its heading; round 1 is closed: no cells.
        compare(headings(panel), ["Round 2 · 4 takes", "Round 3 · 2 takes"])
        compare(cells(panel).map(c => c.round + "/" + c.take), ["2/1", "2/2", "2/3", "2/4", "3/1", "3/2"])
        // Round 3's files have no `take`: each candidate is its own take, numbered in file order.
        const c32 = cellNamed(panel, 3, 2)
        compare(find(c32, "takeLabel").text.indexOf("Take 2"), 0)
        compare(c32.Accessible.name, "Round 3, take 2, not flagged, not rated")
        compare(cellNamed(panel, 2, 2).Accessible.name, "Round 2, take 2, not flagged, rated 4 of 5")
        // The first take is current.
        compare(current(panel), [r2, 1])

        // One take: "1 take". A round with a preview companion is still one take.
        const one = [closedRun(), Shapes.candidateRun(r2, "open", "2026-11-20T09:00:00Z", [
                         Shapes.runFile(r2, "x.exr", {take: 1, primary: true, flag: "pick"}),
                         Shapes.runFile(r2, "x_prev.png", {role: "preview", take: 1, from: "x.exr"})])]
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(detailOf("img_dock", one).structured)))
        tryVerify(() => headings(panel).length === 1 && headings(panel)[0] === "Round 2 · 1 take", 3000,
                  "one take: " + headings(panel))
        compare(cellNamed(panel, 2, 1).Accessible.name, "Round 2, take 1, picked, not rated")
    }

    function test_qa_chips_from_the_qa_block_by_take_primary() { // spec: APP-112, P4c-R25
        const core = makeCore()
        const panel = makePanel(core)
        // Keyed by file name, then check id; a name in another case still names the take's primary;
        // an entry for a file that is no take's primary shows nowhere.
        const qa = {"t1.png": {size: "pass", vision_score: 0.8}, "T3.PNG": {sharpness: "fail"},
                    "other.png": {size: "fail"}}
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {}, {}, {qa: qa}))
        compare(chipTexts(cellNamed(panel, 2, 1)).sort(), ["size: pass", "vision_score: 0.8"])
        compare(chipTexts(cellNamed(panel, 2, 2)), [])
        compare(chipTexts(cellNamed(panel, 2, 3)), ["sharpness: fail"])
        compare(chipTexts(cellNamed(panel, 3, 1)), [])
        // A chip is plain text, named for a screen reader.
        const chip = findAll(cellNamed(panel, 2, 3), "qaChip")[0]
        compare(chip.Accessible.name, "QA sharpness: fail")
        compare(find(chip, "qaChipText").textFormat, Text.PlainText)
    }

    function test_qa_chips_that_dont_fit_show_how_many_more() { // spec: P4c-R25, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        // Take 1: nine checks, more than two lines of a 160 px cell hold; take 3: two, which fit.
        const many = {}
        for (let i = 1; i <= 9; ++i)
            many["check_" + i] = i % 2 ? "pass" : "fail"
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {}, {},
                                                     {qa: {"t1.png": many, "t3.png": {size: "pass", seams: "fail"}}}))
        const cell = cellNamed(panel, 2, 1)
        const chips = find(cell, "qaChips")
        const shown = chipTexts(cell)
        verify(shown.length > 0 && shown.length < 9, "some chips show: " + shown.length)
        const more = find(cell, "qaMore")
        verify(more && more.visible, "the last place says how many more")
        compare(find(more, "qaMoreText").text, "+" + (9 - shown.length))
        compare(more.Accessible.name, (9 - shown.length) + " more QA checks")
        // Every chip and the "+N" stay inside the two lines.
        for (const c of findAll(chips, "qaChip").concat([more]))
            verify(c.y + c.height <= chips.height + 0.5, "inside the two lines: " + c.y)
        // The cell's description and tooltip list every check with its verdict, in plain text.
        const all = Object.keys(many).sort().map(k => k + ": " + many[k]).join("; ")
        compare(cell.Accessible.description, "QA " + all)
        compare(cell.toolTipText, "QA " + all)
        // Take 3's chips fit: no "+N".
        const fits = cellNamed(panel, 2, 3)
        compare(chipTexts(fits).sort(), ["seams: fail", "size: pass"])
        verify(!find(fits, "qaMore").visible, "no +N when they fit")
        compare(fits.Accessible.description, "QA seams: fail; size: pass")
    }

    function test_no_qa_block_no_chips() { // spec: P4c-R25
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        compare(findAll(panel.grid, "qaChip").length, 0, "no chip")
        for (const c of cells(panel))
            compare(find(c, "qaChips").height, 0, "no placeholder in " + c.Accessible.name)
    }

    // ---- the keys -----------------------------------------------------------------------------

    function test_key_flag_pick() { // spec: APP-143, CORE-152, P4c-R16
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_P)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick",
                                                review_view: "grid"})
        compare(current(panel), [r2, 1], "P stays on the take")
    }

    function test_key_flag_reject() { // spec: APP-143, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_X)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "img_dock", run_id: r2, take: 2, flag: "reject",
                                                review_view: "grid"})
    }

    function test_key_flag_clear() { // spec: APP-143, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        focusGrid(panel)
        keyClick(Qt.Key_U)
        // `flag: null` clears (Appendix H; asset_tools.rs MarkArgs).
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: null,
                                                review_view: "grid"})
    }

    function test_key_flag_pick_next() { // spec: APP-143, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        compare(current(panel), [r2, 4])
        // Over the round's end, into the next open round, at once.
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        compare(current(panel), [r3, 1])
        compare(markArgs(core).length, 1, "one call")
        compare(markArgs(core)[0], {project: "p", asset_id: "img_dock", run_id: r2, take: 4, flag: "pick", review_view: "grid"})
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        compare(current(panel), [r3, 2])
        // On the last take the current take stays.
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        compare(current(panel), [r3, 2])
        answerMarks(core)
        compare(markArgs(core).map(a => a.run_id + "/" + a.take + "/" + a.flag), [r2 + "/4/pick", r3 + "/1/pick", r3 + "/2/pick"])
    }

    function test_key_flag_reject_next() { // spec: APP-143, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(current(panel), [r2, 2])
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "reject",
                                                review_view: "grid"})
    }

    function test_key_rate_data() {
        return [0, 1, 2, 3, 4, 5].map(n => ({tag: "rate." + n, n: n}))
    }

    function test_key_rate(data) { // spec: APP-143, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_Down)
        compare(current(panel), [r3, 1], "Down from round 2's only line goes to round 3")
        keyClick(Qt.Key_0 + data.n)
        // The current take's own rating; 0 clears (Appendix H: `rating: null` is refused).
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "img_dock", run_id: r3, take: 1, rating: data.n,
                                                review_view: "grid"})
    }

    function test_key_label_data() {
        return [["red", Qt.Key_6], ["yellow", Qt.Key_7], ["green", Qt.Key_8], ["blue", Qt.Key_9]]
            .map(p => ({tag: "label." + p[0], label: p[0], key: p[1]}))
    }

    function test_key_label(data) { // spec: APP-143, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(data.key)
        // A take has no label: the shown asset's, as the browser sends it for one asset.
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "img_dock", label: data.label})
    }

    function test_key_quick_toggle() { // spec: APP-143, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        // One press reads the quick collection, then adds the asset.
        keyClick(Qt.Key_B)
        compare(open(core, "collections.list").length, 1)
        compare(lastArgs(core, "collections.list"), {})
        // A second B while the first is out sends nothing.
        keyClick(Qt.Key_B)
        compare(callsOf(core, "collections.list").length, 1)
        core.respond(open(core, "collections.list")[0].id,
                     Shapes.collectionsList([Shapes.quickCollection([{ref: "p/img_other", state: "ok"}])]))
        compare(open(core, "collection.save").length, 1)
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, add: ["p/img_dock"]})
        keyClick(Qt.Key_B)
        compare(callsOf(core, "collections.list").length, 1, "still out: nothing sent")
        core.respond(open(core, "collection.save")[0].id,
                     Shapes.collectionSaved(Shapes.quickCollection([{ref: "p/img_other", state: "ok"}, {ref: "p/img_dock", state: "ok"}])))
        compare(panel.message.text, "Added to the quick collection.")
        // In it (stored under its old name, moved here): B removes it.
        keyClick(Qt.Key_B)
        core.respond(open(core, "collections.list")[0].id,
                     Shapes.collectionsList([Shapes.quickCollection([{ref: "p/img_old", state: "redirected", to: "p/img_dock"}])]))
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, remove: ["p/img_old"]})
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection([])))
        compare(panel.message.text, "Removed from the quick collection.")
        // A refusal shows the core's words.
        keyClick(Qt.Key_B)
        core.respond(open(core, "collections.list")[0].id, Shapes.refusal("store.io", "The registry couldn't be read."))
        compare(panel.message.text, "The quick collection wasn't changed: The registry couldn't be read.")
    }

    // ARCH-025: `collections.list` pages by bytes, and the core lists the quick collection first, so
    // its first page always holds it: B reads that page only, never the rest.
    function test_quick_toggle_reads_only_the_first_page() { // spec: ARCH-025, APP-143, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_B)
        const page = Shapes.collectionsList([Shapes.quickCollection([])])
        page.structured.next_cursor = "1"
        core.respond(open(core, "collections.list")[0].id, page)
        compare(callsOf(core, "collections.list").length, 1, "no next page asked")
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, add: ["p/img_dock"]})
    }

    // ARCH-025: the quick collection listed cut (more than 100 refs, `refs_truncated`) is read whole
    // with `collection.get` before B decides: the asset stored past the first 100 is in, so B takes it
    // out under its stored name.
    function test_quick_toggle_on_a_cut_quick_collection_reads_it_whole() { // spec: ARCH-025, APP-143, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        const many = []
        for (let i = 0; i < 150; ++i)
            many.push({ref: "q/x" + i, state: "ok"})
        many.push({ref: "p/img_old", state: "redirected", to: "p/img_dock"})
        const quick = Shapes.quickCollection(many)
        keyClick(Qt.Key_B)
        core.respond(open(core, "collections.list")[0].id, Shapes.collectionsList([Shapes.listedCut(quick)]))
        compare(callsOf(core, "collection.save").length, 0, "nothing saved on the cut list")
        compare(open(core, "collection.get").length, 1)
        compare(lastArgs(core, "collection.get"), {id: Shapes.quickId})
        core.respond(open(core, "collection.get")[0].id, Shapes.collectionGot(quick))
        compare(lastArgs(core, "collection.save"), {id: Shapes.quickId, remove: ["p/img_old"]})
        core.respond(open(core, "collection.save")[0].id, Shapes.collectionSaved(Shapes.quickCollection(many.slice(0, 150))))
        compare(panel.message.text, "Removed from the quick collection.")
        // The whole read refused: nothing saved, the core's words.
        keyClick(Qt.Key_B)
        core.respond(open(core, "collections.list")[0].id, Shapes.collectionsList([Shapes.listedCut(quick)]))
        core.respond(open(core, "collection.get")[0].id, Shapes.refusal("store.io", "The registry couldn't be read."))
        compare(panel.message.text, "The quick collection wasn't changed: The registry couldn't be read.")
        compare(callsOf(core, "collection.save").length, 1)
    }

    // B pressed, then the workspace changes before the quick collection is read: nothing is saved,
    // in the new workspace or any (the read's answer comes after the switch).
    function test_quick_toggle_answered_after_a_switch_saves_nothing() { // spec: APP-143, CORE-155, ARCH-030
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_B)
        compare(open(core, "collections.list").length, 1)
        core.workspace = {id: "fedcba9876543210", path: "D:/art/other"}
        core.respond(open(core, "collections.list")[0].id,
                     Shapes.collectionsList([Shapes.quickCollection([{ref: "p/img_other", state: "ok"}])]))
        compare(callsOf(core, "collection.save").length, 0, "nothing saved")
        compare(panel.message.text, "The quick collection wasn't changed: the workspace changed.")
    }

    function test_key_views() { // spec: APP-143, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        // Every view is built: E shows Loupe, C Compare, N Survey, G the grid; the asset stays.
        compare(panel.views, ["grid", "loupe", "compare", "survey"])
        for (const [key, view, shown] of [[Qt.Key_E, "loupe", "loupe"], [Qt.Key_C, "compare", "compare"],
                                          [Qt.Key_N, "survey", "survey"], [Qt.Key_G, "grid", "grid"]]) {
            keyClick(key)
            compare(panel.view, view)
            compare(panel.shownView, shown)
            compare(panel.detail.assetRef, ref("img_dock"))
        }
        compare(markArgs(core).length, 0)
        // A in the Grid adds no note and sends nothing: only the Loupe and Compare take one (Task 24,
        // tst_notes); Space is quick look (Task 22, tst_review_loupe).
        keyClick(Qt.Key_A)
        compare(core.calls.filter(c => c.name !== "asset.get" && c.name !== "app/thumbs.request").length, 0)
    }

    // ---- one call at a time -------------------------------------------------------------------

    function test_marks_go_one_at_a_time_in_order() { // spec: APP-143, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_3)
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(open(core, "asset.mark").length, 1, "one out")
        compare(markArgs(core).length, 1)
        // Each waits behind the one before; the asset of each is the one shown when it was pressed.
        panel.showView({ref: ref("img_other"), view: "grid"}, false)
        core.respond(open(core, "asset.mark")[0].id, Shapes.markResult(0, null))
        compare(markArgs(core).length, 2)
        compare(markArgs(core)[1], {project: "p", asset_id: "img_dock", run_id: r2, take: 1, rating: 3, review_view: "grid"})
        // A failure shows the core's words and the next goes out.
        core.respond(open(core, "asset.mark")[0].id, Shapes.runClosed())
        compare(panel.message.text, "1 edit wasn't applied: This run is closed: its marks don't change after sign-off.")
        compare(markArgs(core).length, 3)
        compare(markArgs(core)[2].flag, "reject")
        core.respond(open(core, "asset.mark")[0].id, Shapes.markResult(0, null))
        compare(markArgs(core).length, 3, "nothing sent twice")
    }

    function test_marks_waiting_are_dropped_when_the_core_goes() { // spec: APP-143, APP-034
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_1)
        keyClick(Qt.Key_2)
        compare(markArgs(core).length, 1)
        // The real order: `connecting`, then `ready`. The same workspace: the reason stays.
        core.applyState({connection: "connecting"})
        compare(panel.message.text, "2 edits weren't applied: the core isn't connected, so nothing was sent.")
        core.applyState({connection: "ready"})
        compare(panel.message.text, "2 edits weren't applied: the core isn't connected, so nothing was sent.")
        core.respond(open(core, "asset.mark")[0].id, Shapes.markResult(0, null))
        compare(markArgs(core).length, 1, "the dropped edits are never sent")
        // `ready` names another workspace: the same count, the reason is the switch.
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_4)
        core.applyState({connection: "connecting"})
        compare(panel.message.text, "1 edit wasn't applied: the core isn't connected, so nothing was sent.")
        core.applyState({connection: "ready", workspace: {id: "ws2", path: "D:/art/quay"}})
        compare(panel.message.text, "1 edit wasn't applied: the workspace changed, so nothing was sent.")
    }

    // A mark answered `core.unreachable` says, by the answer's `data.reason` and never its
    // message, that it wasn't applied (nothing was sent) or may not have been (the connection closed,
    // or no reason given: then the bridge's message is the reason).
    function test_an_unreachable_mark_says_why_by_its_reason() { // spec: APP-028, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        const cases = [
            [Shapes.unreachable("notConnected"), "1 edit wasn't applied: the core isn't connected, so nothing was sent."],
            [Shapes.unreachable("workspaceChanged"), "1 edit wasn't applied: the workspace changed, so nothing was sent."],
            [Shapes.unreachable("closed"),
             "1 edit may not have been applied: the connection closed while it was under way; it may have run."],
            [Shapes.errorBody("core.unreachable", "The core is not running."),
             "1 edit may not have been applied: The core is not running."]
        ]
        for (const [error, said] of cases) {
            keyClick(Qt.Key_P)
            const out = open(core, "asset.mark")
            compare(out.length, 1)
            core.respond(out[0].id, {status: "error", error: error})
            compare(panel.message.text, said)
        }
    }

    // One mark out and two waiting; the answer's outcome and the dropped marks are one line,
    // whether the answer or the connection's change comes first.
    function test_an_unreachable_mark_and_the_dropped_queue_are_one_line_data() {
        const NC = "the core isn't connected, so nothing was sent."
        const CL = "the connection closed while it was under way; it may have run."
        return [{tag: "workspace changed", kind: "workspaceChanged", first: false,
                 line: "3 edits weren't applied: the workspace changed, so nothing was sent."},
                {tag: "not connected", kind: "notConnected", first: false, line: "3 edits weren't applied: " + NC},
                {tag: "closed", kind: "closed", first: false,
                 line: "2 edits weren't applied: " + NC + " 1 edit may not have been applied: " + CL},
                {tag: "closed, after the connection went", kind: "closed", first: true,
                 line: "2 edits weren't applied: " + NC + " 1 edit may not have been applied: " + CL},
                // RR-L1: a fast reconnect's `ready` comes before the answer.
                {tag: "closed, after a reconnect to the same workspace", kind: "closed", first: true,
                 ready: {connection: "ready"},
                 line: "2 edits weren't applied: " + NC + " 1 edit may not have been applied: " + CL},
                {tag: "closed, after a reconnect to another workspace", kind: "closed", first: true,
                 ready: {connection: "ready", workspace: {id: "ws2", path: "D:/art/quay"}},
                 line: "2 edits weren't applied: the workspace changed, so nothing was sent. 1 edit may not have been applied: " + CL},
                // After a reconnect to the same workspace, a later switch while the answer is still
                // out doesn't reword the outage's line.
                {tag: "closed, after a reconnect to the same workspace and a later switch", kind: "closed", first: true,
                 ready: {connection: "ready"},
                 then: [{connection: "connecting"}, {connection: "ready", workspace: {id: "ws2", path: "D:/art/quay"}}],
                 line: "2 edits weren't applied: " + NC + " 1 edit may not have been applied: " + CL},
                // The same, with the answer during a second outage: the drop made again with it
                // keeps the first reconnect's `seen`.
                {tag: "closed during a second outage, then a switch", kind: "closed", first: true,
                 ready: {connection: "ready"}, then: [{connection: "connecting"}],
                 after: [{connection: "ready", workspace: {id: "ws2", path: "D:/art/quay"}}],
                 line: "2 edits weren't applied: " + NC + " 1 edit may not have been applied: " + CL},
                // The answer comes while the connection still reads `ready` (lil-client
                // closes the calls before it sets the state); then a reconnect to another workspace.
                {tag: "closed while still ready, then a reconnect to another workspace", kind: "closed", first: false,
                 after: [{connection: "connecting"}, {connection: "ready", workspace: {id: "ws2", path: "D:/art/quay"}}],
                 line: "2 edits weren't applied: the workspace changed, so nothing was sent. 1 edit may not have been applied: " + CL}]
    }

    function test_an_unreachable_mark_and_the_dropped_queue_are_one_line(data) { // spec: APP-143, APP-028
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_1)
        keyClick(Qt.Key_2)
        compare(markArgs(core).length, 1, "one out, two waiting")
        if (data.first)
            core.applyState({connection: "connecting"})
        if (data.ready)
            core.applyState(data.ready)
        for (const state of data.then || [])
            core.applyState(state)
        core.respond(open(core, "asset.mark")[0].id, {status: "error", error: Shapes.unreachable(data.kind)})
        for (const state of data.after || [])
            core.applyState(state)
        compare(panel.message.text, data.line)
        compare(markArgs(core).length, 1, "nothing more is sent")
    }

    // ---- the grid's keys and pointer ----------------------------------------------------------

    function test_grid_moves_across_rounds() { // spec: APP-156, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 13),
                                                                  takesRun(r3, "2026-12-01T09:00:00Z", 3)]))
        focusGrid(panel)
        const cols = panel.grid.columns
        verify(cols >= 2 && cols < 13, "several lines in round 2: " + cols)
        compare(current(panel), [r2, 1])
        keyClick(Qt.Key_Down)
        compare(current(panel), [r2, 1 + cols])
        keyClick(Qt.Key_End)
        compare(current(panel), [r3, 3])
        keyClick(Qt.Key_Up)
        // From round 3's only line up into round 2's last line, at the same column or its last take.
        const lastLine = Math.floor(12 / cols) * cols
        compare(current(panel), [r2, Math.min(lastLine + 3, 13)])
        keyClick(Qt.Key_Home)
        compare(current(panel), [r2, 1])
        keyClick(Qt.Key_Left)
        compare(current(panel), [r2, 1], "Left at the first take stays")
        // A click makes a cell current; the grid is one tab stop.
        const c = cellNamed(panel, 3, 2)
        mouseClick(c, c.width / 2, 20)
        compare(current(panel), [r3, 2])
        verify(panel.grid.activeFocus)
        compare(panel.grid.Accessible.role, Accessible.Table)
        // The current cell is kept through a re-read by its round and take.
        core.emit("asset:" + ref("img_dock"), "event", {kind: "mark", asset: "img_dock"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "re-read")
        core.respond(open(core, "asset.get")[0].id,
                     detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 13, {2: "pick"}),
                                           takesRun(r3, "2026-12-01T09:00:00Z", 3)]))
        tryVerify(() => cellNamed(panel, 2, 2) && cellNamed(panel, 2, 2).flag === "pick", 2000, "the re-read shows")
        compare(current(panel), [r3, 2])
    }

    // ---- the sign-off bar ---------------------------------------------------------------------

    function test_signoff_arguments_for_one_and_several_takes() { // spec: CORE-026, CORE-027, APP-112, P4c-R12
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {3: "pick"}))
        const bar = panel.bar
        verify(bar.visible)
        compare(find(bar, "chosenText").text, "Round 2: take 3")
        const button = find(bar, "signoffButton")
        verify(button.enabled)
        mouseClick(button)
        compare(lastArgs(core, "asset.signoff"), {project: "p", asset_id: "img_dock", run_id: r2, takes: [3], bump: "minor",
                                                   keep_runs: [], review_view: "grid"})
        core.respond(open(core, "asset.signoff")[0].id, Shapes.signedOff(ref("img_dock") + "@1.1.0#sha256=" + "b".repeat(64), "1.1.0"))
        compare(panel.message.text, "Signed off as version 1.1.0.")

        // Several takes, in ascending order; round 3 kept open (pinned); the patch bump chosen.
        core.emit("asset:" + ref("img_dock"), "snapshot",
                  JSON.parse(JSON.stringify(approved(twoRounds("img_dock", {4: "pick", 1: "pick"}), "1.1.0").structured)))
        tryVerify(() => find(bar, "chosenText").text === "Round 2: takes 1 and 4", 2000, find(bar, "chosenText").text)
        const keep = find(bar, "keepRound_" + r3)
        verify(keep && keep.visible, "round 3 can be kept open")
        compare(keep.text, "Round 3")
        compare(keep.checked, false)
        waitForItemPolished(keep.parent)
        mouseClick(keep)
        compare(keep.checked, true)
        compare(keep.text, "Round 3 (pinned)")
        const combo = find(bar, "bumpChoice")
        combo.currentIndex = 2
        combo.activated(2)
        compare(bar.bump, "patch")
        mouseClick(button)
        compare(lastArgs(core, "asset.signoff"), {project: "p", asset_id: "img_dock", run_id: r2, takes: [1, 4], bump: "patch",
                                                   keep_runs: [r3], review_view: "grid"})
    }

    function test_signoff_bar_words_and_bump() { // spec: CORE-027, APP-112, P4c-R12
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        const bar = panel.bar
        const button = find(bar, "signoffButton")
        // No pick.
        compare(find(bar, "chosenText").text, "No take is picked yet.")
        compare(find(bar, "signoffHint").text, "Flag a take as a pick (P) to sign it off.")
        verify(!button.enabled)
        // The bump: each with its version, the proposed one chosen.
        const combo = find(bar, "bumpChoice")
        compare(combo.count, 3)
        compare([0, 1, 2].map(i => combo.textAt(i)), ["Major: 2.0.0", "Minor: 1.2.0", "Patch: 1.1.1"])
        compare(combo.currentIndex, 1)
        compare(bar.bump, "minor")
        combo.currentIndex = 0
        combo.activated(0)
        compare(bar.bump, "major")
        // Picks in two rounds: named, and what to do.
        core.emit("asset:" + ref("img_dock"), "snapshot",
                  JSON.parse(JSON.stringify(twoRounds("img_dock", {2: "pick"}, {1: "pick"}).structured)))
        tryVerify(() => find(bar, "chosenText").text === "Round 2: take 2; round 3: take 1", 2000, find(bar, "chosenText").text)
        compare(find(bar, "signoffHint").text, "A sign-off takes one round, and rounds 2 and 3 hold picks: clear the picks in all but one.")
        verify(!button.enabled)
        compare(bar.bump, "major", "the choice stays while the asset stays")
        // Picks in one round, with another open round: it can be kept, and the words say what
        // happens to one that isn't.
        core.emit("asset:" + ref("img_dock"), "snapshot",
                  JSON.parse(JSON.stringify(twoRounds("img_dock", {2: "pick"}).structured)))
        tryVerify(() => button.enabled, 2000, "one round holds picks")
        compare(find(bar, "signoffHint").text, "")
        compare(find(bar, "keepNote").text, "Other open rounds for this version are rejected at sign-off unless you keep them.")
        verify(!find(bar, "keepRound_" + r2), "the round signed off isn't offered")
        // Another asset: the proposed bump again, and nothing kept.
        waitForItemPolished(find(bar, "keepRound_" + r3).parent)
        mouseClick(find(bar, "keepRound_" + r3))
        verify(find(bar, "keepRound_" + r3).checked)
        panel.showView({ref: ref("img_two"), view: "grid"}, false)
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "the other asset is read")
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_two", {2: "pick"}))
        tryVerify(() => panel.detail.loaded && button.enabled, 3000, "the other asset is in")
        compare(bar.bump, "minor")
        compare(combo.currentIndex, 1)
        compare(find(bar, "keepRound_" + r3).checked, false)
    }

    function test_version_exists_text() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        const bar = panel.bar
        const button = find(bar, "signoffButton")
        mouseClick(button)
        // While it is out the bar is off and the take keys send nothing.
        verify(!button.enabled)
        focusGrid(panel)
        keyClick(Qt.Key_P)
        compare(markArgs(core).length, 0)
        compare(panel.message.text, "A sign-off is out: the takes can't change until it is answered.")
        core.respond(open(core, "asset.signoff")[0].id, Shapes.versionExists("1.2.0", "img_dock"))
        const refusal = find(bar, "signoffRefusal")
        verify(refusal.visible)
        compare(refusal.text, "Version 1.2.0 of `img_dock` is signed off already; confirm another bump.")
        compare(refusal.textFormat, Text.PlainText)
        compare(refusal.maximumLineCount, 2)
        verify(button.enabled, "the bar is on again")
    }

    function test_signoff_waiting_for_a_confirmation() { // spec: ARCH-052, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {2: "pick"}))
        const button = find(panel.bar, "signoffButton")
        mouseClick(button)
        // Your own sign-off asks nothing; a call that waits for a confirmation shows the shared
        // dialog, and the bar stays off until the call is answered.
        core.respond(open(core, "asset.signoff")[0].id, Shapes.pendingConfirmation("c_1", "tok_1"))
        compare(panel.shell.opened, [{id: "confirmations", method: "showConfirmation", arg: "c_1", focus: true}])
        verify(!button.enabled)
        core.respond(open(core, "asset.signoff")[0].id, Shapes.signedOff(ref("img_dock") + "@1.2.0", "1.2.0"))
        compare(panel.message.text, "Signed off as version 1.2.0.")
        verify(!button.enabled, "off until the detail is read again")
        watchUpdates(panel)
        snap(core, "img_dock", approved(twoRounds("img_dock", {2: "pick"}), "1.2.0"))
        verify(button.enabled)
    }

    // ---- the automatic pick -------------------------------------------------------------------

    // Version 1.1.0, signed off automatically from round 2's take 2 (of three), round 3 open; a
    // later run (round 4), signed off by hand, holds files of the same names (t1.png to t3.png).
    function autoPicked(id, candidates, reason, opens) {
        const r2files = ["t1.png", "t2.png", "t3.png"].map((n, i) => Shapes.runFile(r2, n, {take: i + 1, primary: true}))
        const sealed = Shapes.candidateRun(r2, "selected", "2026-11-20T09:00:00Z", r2files, {
            selected: ["t2.png"], signed_off: {by: "auto", date: "2026-11-20", version: "1.1.0", takes: [2],
                                               auto_pick: Shapes.autoPick("t2.png", reason || "lowest_seed", candidates || [
                                                   {file: "t1.png", gates: {size: "pass", seams: "fail"}},
                                                   {file: "t2.png", gates: {size: "pass", seams: "pass"}},
                                                   {file: "t3.png", gates: {size: "pass", seams: "pass"}}])}})
        const later = "r_20261203_0900"
        const twin = Shapes.candidateRun(later, "selected", "2026-12-03T09:00:00Z",
                                         ["t1.png", "t2.png", "t3.png"].map((n, i) => Shapes.runFile(later, n, {take: i + 1, primary: true})),
                                         {selected: ["t1.png"], signed_off: {by: "user", date: "2026-12-03", version: "1.0.1", takes: [1]}})
        const open = opens !== undefined ? opens : [takesRun(r3, "2026-12-01T09:00:00Z", 2)]
        return detailOf(id, [closedRun(), sealed].concat(open).concat([twin]),
                        {version: "1.1.0", approved_version: "1.1.0"})
    }

    function test_override_sends_overrides() { // spec: CORE-052, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", autoPicked("img_dock"))
        const banner = panel.banner
        verify(banner.visible)
        compare(find(banner, "autoPickTitle").text, "Version 1.1.0 was picked automatically. Reason: lowest seed")
        // One row per take of the run that sealed it, with its gate results; the picked one marked.
        const rows = findAll(banner, "autoPickRow")
        compare(rows.map(r => r.take), [1, 2, 3])
        compare(rows.map(r => r.picked), [false, true, false])
        compare(chipTexts(rows[0]).sort(), ["seams: fail", "size: pass"])
        verify(!find(rows[1], "overrideButton").visible, "no Override on the take picked")
        const override = find(rows[2], "overrideButton")
        compare(override.Accessible.name, "Override: sign off take 3 instead")
        mouseClick(override)
        // The run the record names (`autoPick.run_id`), not the later one with the same file
        // names; the core's proposed version: no bump.
        compare(lastArgs(core, "asset.signoff").run_id, r2, "the record's own run")
        compare(lastArgs(core, "asset.signoff"), {project: "p", asset_id: "img_dock", run_id: r2, takes: [3], overrides: "1.1.0",
                                                   keep_runs: [r3], review_view: "grid"})
        verify(!override.enabled, "off while it is out")
        core.respond(open(core, "asset.signoff")[0].id, Shapes.refusal("params.invalid",
                     "overrides 1.1.0 names a version an automatic sign-off didn't make."))
        compare(find(banner, "overrideRefusal").text, "overrides 1.1.0 names a version an automatic sign-off didn't make.")
        verify(override.enabled)
        mouseClick(override)
        core.respond(open(core, "asset.signoff")[0].id, Shapes.signedOff(ref("img_dock") + "@1.2.0", "1.2.0"))
        compare(panel.message.text, "Signed off as version 1.2.0.")
    }

    // ---- waiting for your last edits, a lost connection, words cut short ----------------------

    // Rounds 2 to 5 of 12 takes each, `flags4` on round 4.
    function fourRounds(id, flags4) {
        return detailOf(id, [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 12), takesRun(r3, "2026-12-01T09:00:00Z", 12),
                             takesRun(r4, "2026-12-05T09:00:00Z", 12, flags4), takesRun(r5, "2026-12-07T09:00:00Z", 12)])
    }

    function test_a_pick_keeps_the_rounds_and_the_scroll() { // spec: APP-112, APP-163
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", fourRounds("img_dock", {}))
        watchUpdates(panel)
        const grid = panel.grid
        focusGrid(panel)
        grid.choose(r4, 3, true)
        waitForRendering(grid)
        verify(grid.contentY > 0, "round 4 is below the first screen: " + grid.contentY)
        const steps = [
            {key: Qt.Key_P, mods: Qt.NoModifier, flags: {3: "pick"}, then: [r4, 3]},
            {key: Qt.Key_U, mods: Qt.NoModifier, flags: {}, then: [r4, 3]},
            {key: Qt.Key_P, mods: Qt.ShiftModifier, flags: {3: "pick"}, then: [r4, 4]}
        ]
        for (const step of steps) {
            keyClick(step.key, step.mods)
            compare(current(panel), step.then)
            waitForRendering(grid)
            const y = grid.contentY
            const cell = grid.cellOf(r4, step.then[1])
            const roundItem = grid.itemAtIndex(2)
            verify(cell, "the current cell is made")
            answerMarks(core)
            snap(core, "img_dock", fourRounds("img_dock", step.flags))
            compare(grid.cellOf(r4, 3).flag, step.flags[3] || "")
            compare(grid.contentY, y, "the scroll stays")
            verify(grid.cellOf(r4, step.then[1]) === cell, "the same cell")
            verify(grid.itemAtIndex(2) === roundItem, "the same round")
            compare(current(panel), step.then)
        }
    }

    function test_a_vanished_take_falls_back_by_its_place() { // spec: APP-112
        const core = makeCore()
        const panel = makePanel(core)
        const runs = [takesRun(r2, "2026-11-20T09:00:00Z", 4), takesRun(r3, "2026-12-01T09:00:00Z", 3),
                      takesRun(r4, "2026-12-05T09:00:00Z", 2), takesRun(r5, "2026-12-07T09:00:00Z", 4)]
        showAsset(core, panel, "img_dock", detailOf("img_dock", [closedRun()].concat(runs)))
        watchUpdates(panel)
        panel.grid.choose(r3, 3, false)
        // Rounds 2 and 3 go (trashed), the current take with them: the take at its place (the 7th
        // of 13, clamped to the last of the 6 left) is current, in view.
        snap(core, "img_dock", detailOf("img_dock", [closedRun(), runs[2], runs[3]]))
        compare(current(panel), [r5, 4])
        waitForRendering(panel.grid)
        verify(panel.grid.cellOf(r5, 4), "the current cell is in view")
    }

    function test_signoff_waits_for_your_last_edits() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        watchUpdates(panel)
        const bar = panel.bar
        const button = find(bar, "signoffButton")
        focusGrid(panel)
        keyClick(Qt.Key_X)
        compare(markArgs(core).length, 1)
        verify(!button.enabled, "off while a mark is out")
        compare(find(bar, "signoffHint").text, "Waiting for your last edits.")
        mouseClick(button)
        answerMarks(core)
        verify(!button.enabled, "off until the detail is read again")
        mouseClick(button)
        snap(core, "img_dock", twoRounds("img_dock", {1: "reject"}))
        compare(find(bar, "chosenText").text, "No take is picked yet.")
        verify(!button.enabled)
        compare(signoffArgs(core).length, 0, "nothing sent")
    }

    function test_override_waits_for_your_last_edits() { // spec: CORE-052, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", autoPicked("img_dock"))
        watchUpdates(panel)
        const override = find(findAll(panel.banner, "autoPickRow")[2], "overrideButton")
        focusGrid(panel)
        keyClick(Qt.Key_P)
        compare(markArgs(core).length, 1)
        verify(!override.enabled, "off while a mark is out")
        mouseClick(override)
        answerMarks(core)
        verify(!override.enabled, "off until the detail is read again")
        mouseClick(override)
        compare(signoffArgs(core).length, 0, "nothing sent")
        snap(core, "img_dock", autoPicked("img_dock", undefined, undefined,
                                          [takesRun(r3, "2026-12-01T09:00:00Z", 2, {1: "pick"})]))
        verify(override.enabled)
        mouseClick(override)
        compare(signoffArgs(core).length, 1)
    }

    function test_override_keeps_open_rounds_open_data() {
        return [
            {tag: "one open round", opens: [r3]},
            {tag: "two open rounds", opens: [r3, r4]},
            {tag: "none", opens: []}
        ]
    }

    function test_override_keeps_open_rounds_open(data) { // spec: CORE-052, CORE-032
        const core = makeCore()
        const panel = makePanel(core)
        const created = {[r3]: "2026-12-01T09:00:00Z", [r4]: "2026-12-05T09:00:00Z"}
        showAsset(core, panel, "img_dock", autoPicked("img_dock", undefined, undefined,
                                                      data.opens.map(r => takesRun(r, created[r], 2))))
        const note = find(panel.banner, "autoPickKeepNote")
        compare(note.visible, data.opens.length > 0)
        compare(note.text, "Open rounds stay open.")
        mouseClick(find(findAll(panel.banner, "autoPickRow")[2], "overrideButton"))
        // Every other open round, never the sealing run or a closed one; none: an empty list (the
        // core's `keep_runs` defaults to empty).
        compare(lastArgs(core, "asset.signoff").keep_runs, data.opens)
    }

    function test_an_answer_for_another_asset_goes_to_the_line_data() {
        return [
            {tag: "sign-off, signed off", kind: "signoff", ok: true},
            {tag: "sign-off, refused", kind: "signoff", ok: false},
            {tag: "override, signed off", kind: "override", ok: true},
            {tag: "override, refused", kind: "override", ok: false}
        ]
    }

    function test_an_answer_for_another_asset_goes_to_the_line(data) { // spec: APP-112
        const core = makeCore()
        const panel = makePanel(core)
        if (data.kind === "signoff") {
            showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
            mouseClick(find(panel.bar, "signoffButton"))
        } else {
            showAsset(core, panel, "img_dock", autoPicked("img_dock"))
            mouseClick(find(findAll(panel.banner, "autoPickRow")[2], "overrideButton"))
        }
        compare(signoffArgs(core).length, 1)
        panel.showView({ref: ref("img_two"), view: "grid"}, false)
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "the other asset is read")
        core.respond(open(core, "asset.get")[0].id, autoPicked("img_two"))
        tryVerify(() => panel.detail.loaded, 3000)
        core.respond(open(core, "asset.signoff")[0].id, data.ok ? Shapes.signedOff(ref("img_dock") + "@1.2.0", "1.2.0")
                                                                : Shapes.versionExists("1.2.0", "img_dock"))
        compare(panel.message.text, data.ok ? "Signed off img_dock as version 1.2.0."
                                            : "img_dock wasn't signed off: Version 1.2.0 of `img_dock` is signed off already; confirm another bump.")
        compare(find(panel.bar, "signoffRefusal").text, "")
        compare(find(panel.banner, "overrideRefusal").text, "")
    }

    function test_signoff_stays_off_until_the_reread() { // spec: CORE-027
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {2: "pick"}))
        watchUpdates(panel)
        const button = find(panel.bar, "signoffButton")
        mouseClick(button)
        core.respond(open(core, "asset.signoff")[0].id, Shapes.signedOff(ref("img_dock") + "@1.2.0", "1.2.0"))
        verify(!button.enabled)
        mouseClick(button)
        compare(signoffArgs(core).length, 1, "a second click sends nothing")
        snap(core, "img_dock", approved(twoRounds("img_dock", {2: "pick"}), "1.2.0"))
        verify(button.enabled)
    }

    function test_queued_marks_are_dropped_when_the_asset_goes_data() {
        return [{tag: "two queued", keys: [Qt.Key_3, Qt.Key_4], line: "2 edits weren't applied: the asset is gone."},
                {tag: "one queued", keys: [Qt.Key_3], line: "1 edit wasn't applied: the asset is gone."}]
    }

    function test_queued_marks_are_dropped_when_the_asset_goes(data) { // spec: APP-145, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_P)
        for (const k of data.keys)
            keyClick(k)
        compare(markArgs(core).length, 1, "one out")
        core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "t_1"})
        tryVerify(() => panel.detail.gone, 2000)
        compare(panel.message.text, data.line)
        core.respond(open(core, "asset.mark")[0].id, Shapes.refusal("asset.trashed", "The asset is in the trash."))
        compare(markArgs(core).length, 1, "nothing more is sent")
    }

    function test_the_bump_choice_takes_no_letters() { // spec: APP-143, P4c-R16
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {2: "pick"}))
        const bar = panel.bar
        const combo = find(bar, "bumpChoice")
        combo.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => combo.activeFocus, 2000)
        for (const k of [Qt.Key_P, Qt.Key_X, Qt.Key_3, Qt.Key_B])
            keyClick(k)
        compare(core.calls.filter(c => ["asset.mark", "collections.list", "asset.signoff"].indexOf(c.name) >= 0).length, 0,
                "no call")
        compare(bar.bump, "minor", "the bump as it was")
        compare(combo.currentIndex, 1)
        keyClick(Qt.Key_Down)
        compare(bar.bump, "patch")
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Up)
        compare(bar.bump, "major")
    }

    function test_the_current_takes_qa_line() { // spec: APP-156, P4c-R25
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {}, {}, {qa: {"t1.png": {size: "pass", seams: "fail"}}}))
        const line = find(panel, "currentQaLine")
        focusGrid(panel)
        compare(line.text, "Round 2, take 1 · QA seams: fail; size: pass")
        verify(line.visible)
        compare(line.textFormat, Text.PlainText)
        compare(line.elide, Text.ElideRight)
        verify(line.width <= panel.width)
        compare(line.Accessible.description, line.text)
        // A take without QA: no line; the keyboard elsewhere: no line.
        keyClick(Qt.Key_Right)
        compare(line.text, "")
        keyClick(Qt.Key_Left)
        compare(line.text, "Round 2, take 1 · QA seams: fail; size: pass")
        tc.host.outside.forceActiveFocus()
        tryVerify(() => !panel.grid.activeFocus, 2000)
        compare(line.text, "")
    }

    function test_a_cut_refusal_shows_its_whole_text_on_focus() { // spec: APP-156, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        mouseClick(find(panel.bar, "signoffButton"))
        const long = "The version can't be sealed: " + "every word of this refusal matters ".repeat(30)
        core.respond(open(core, "asset.signoff")[0].id, Shapes.refusal("params.invalid", long))
        const refusal = find(panel.bar, "signoffRefusal")
        waitForItemPolished(refusal.parent)
        verify(refusal.truncated, "cut at two lines")
        verify(refusal.activeFocusOnTab, "a tab stop while cut")
        verify(!refusal.tip.visible)
        refusal.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => refusal.tip.visible, 2000, "the tooltip shows on keyboard focus")
        compare(refusal.tip.contentItem.text, Core.shownText(long, 2000))
    }

    function test_plain_tooltip() { // spec: APP-156, ARCH-060
        const tip = createTemporaryObject(tipComponent, tc, {text: "<b>x</b> " + "word ".repeat(600)})
        const t = tip.contentItem
        compare(t.textFormat, Text.PlainText)
        compare(t.font.family, Theme.fontFamily)
        compare(t.maximumLineCount, 12)
        compare(t.elide, Text.ElideRight)
        compare(t.Accessible.description, tip.text)
    }

    function test_take_roles_are_the_bridges() { // spec: APP-161
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}, {}, {qa: {"t1.png": {size: "pass"}}}))
        const m = panel.detail.takes
        const row = 1 // round 2's take 1 (round 1's file is row 0)
        const g = m.get(row)
        compare(Object.keys(g).sort(), TakeRoles.names.slice().sort())
        compare(TakeRoles.names.length, 14)
        for (const name of TakeRoles.names) {
            if (name === "thumb")
                continue
            compare(m.data(m.index(row, 0), TakeRoles.role(name)), g[name], name)
        }
        // Values that tell the roles apart.
        compare([g.run_id, g.round, g.open, g.take, g.file, g.flag, g.rating], [r2, 2, true, 1, "t1.png", "pick", 0])
    }

    function test_a_connection_lost_during_a_signoff() { // spec: APP-034, CORE-027
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        watchUpdates(panel)
        const button = find(panel.bar, "signoffButton")
        mouseClick(button)
        core.applyState({connection: "reconnecting"})
        core.respond(open(core, "asset.signoff")[0].id, {status: "error", error: Shapes.unreachable("closed")})
        compare(panel.message.text, "The connection was lost before the answer came: the sign-off may have gone through.")
        compare(find(panel.bar, "signoffRefusal").text, "")
        // Ready again, with no event and no snapshot: the panel reads the asset itself, once.
        core.applyState({connection: "ready"})
        verify(!button.enabled, "off until the next read")
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads the asset again")
        compare(callsOf(core, "asset.get").length, 2)
        // That read can't show a lost sign-off: the panel reads once more, and that read ends it.
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_dock", {3: "pick"}))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
        verify(!button.enabled)
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_dock", {3: "pick"}))
        tryVerify(() => button.enabled, 2000, "on after the read")
        compare(find(panel.bar, "chosenText").text, "Round 2: take 3")
    }

    function test_a_connection_lost_with_a_mark_out() { // spec: APP-034, CORE-027
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        watchUpdates(panel)
        const button = find(panel.bar, "signoffButton")
        focusGrid(panel)
        keyClick(Qt.Key_X)
        compare(markArgs(core).length, 1)
        core.applyState({connection: "reconnecting"})
        core.respond(open(core, "asset.mark")[0].id, {status: "error", error: Shapes.unreachable("closed")})
        core.applyState({connection: "ready"})
        verify(!button.enabled, "off: the mark may have gone through")
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads the asset again")
        compare(callsOf(core, "asset.get").length, 2)
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_dock", {1: "reject", 2: "pick"}))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
        verify(!button.enabled)
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_dock", {1: "reject", 2: "pick"}))
        tryVerify(() => button.enabled, 2000, "on after the read")
        compare(find(panel.bar, "chosenText").text, "Round 2: take 2")
    }

    function test_a_reconnect_with_nothing_held_reads_nothing() { // spec: APP-034
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready"})
        wait(100)
        compare(callsOf(core, "asset.get").length, 1, "no read but the first")
        verify(find(panel.bar, "signoffButton").enabled)
    }

    function test_a_failed_reread_keeps_the_hold() { // spec: APP-034, CORE-027
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        watchUpdates(panel)
        const button = find(panel.bar, "signoffButton")
        mouseClick(button)
        core.applyState({connection: "reconnecting"})
        core.respond(open(core, "asset.signoff")[0].id, {status: "error", error: Shapes.unreachable("closed")})
        core.applyState({connection: "ready"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        core.respond(open(core, "asset.get")[0].id, Shapes.refusal("store.io", "The manifest couldn't be read."))
        tryVerify(() => !!panel.detail.error, 2000)
        verify(!button.enabled, "still held after a failed read")
        tryVerify(() => find(panel, "reviewError").visible, 2000)
        waitForItemPolished(find(panel, "reviewTryAgain").parent.parent)
        mouseClick(find(panel, "reviewTryAgain"))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "Try again reads")
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_dock", {1: "pick"}))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_dock", {1: "pick"}))
        tryVerify(() => button.enabled, 2000, "on after a read that succeeded")
    }

    function test_the_grid_takes_the_keyboard_when_a_button_turns_off_data() {
        return [{tag: "sign off", kind: "signoff"}, {tag: "override", kind: "override"}]
    }

    function test_the_grid_takes_the_keyboard_when_a_button_turns_off(data) { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        let button
        if (data.kind === "signoff") {
            showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
            button = find(panel.bar, "signoffButton")
        } else {
            showAsset(core, panel, "img_dock", autoPicked("img_dock"))
            button = find(findAll(panel.banner, "autoPickRow")[2], "overrideButton")
        }
        button.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => button.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        compare(signoffArgs(core).length, 1)
        verify(!button.enabled)
        tryVerify(() => panel.grid.activeFocus, 2000, "the grid has the keyboard")
    }

    // ---- what ends a hold ---------------------------------------------------------------------

    // Round 2 (4 takes, take 1 picked, `ratings`), after round 1, closed; `over` on the summary.
    function oneRound(id, flags, ratings, over) {
        return detailOf(id, [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, flags || {1: "pick"}, ratings)], over)
    }

    // The automatic pick's asset with round 3 open, `flags3` on it.
    function autoPickedWith(id, flags3) {
        return autoPicked(id, undefined, undefined, [takesRun(r3, "2026-12-01T09:00:00Z", 2, flags3)])
    }

    // What a hold waits for: the mark (`key`), the state before it, and the state that shows it.
    function staleReadCases() {
        return [
            {tag: "flag, a stale read", kind: "signoff", key: Qt.Key_X, via: "read",
             before: () => oneRound("img_dock"), after: () => oneRound("img_dock", {1: "reject", 2: "pick"})},
            {tag: "flag, a stale snapshot", kind: "signoff", key: Qt.Key_X, via: "snapshot",
             before: () => oneRound("img_dock"), after: () => oneRound("img_dock", {1: "reject", 2: "pick"})},
            {tag: "flag, Override, a stale read", kind: "override", key: Qt.Key_P, via: "read",
             before: () => autoPickedWith("img_dock", {}), after: () => autoPickedWith("img_dock", {1: "pick"})},
            {tag: "flag, Override, a stale snapshot", kind: "override", key: Qt.Key_P, via: "snapshot",
             before: () => autoPickedWith("img_dock", {}), after: () => autoPickedWith("img_dock", {1: "pick"})},
            {tag: "rating", kind: "signoff", key: Qt.Key_3, via: "snapshot",
             before: () => oneRound("img_dock"), after: () => oneRound("img_dock", undefined, {1: 3})},
            {tag: "label", kind: "signoff", key: Qt.Key_6, via: "read",
             before: () => oneRound("img_dock"), after: () => oneRound("img_dock", undefined, undefined, {label: "red"})}
        ]
    }

    function test_the_hold_ends_on_a_read_that_shows_the_mark_data() {
        return staleReadCases()
    }

    function test_the_hold_ends_on_a_read_that_shows_the_mark(data) { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", data.before())
        watchUpdates(panel)
        const button = data.kind === "signoff" ? find(panel.bar, "signoffButton")
                                               : find(findAll(panel.banner, "autoPickRow")[2], "overrideButton")
        // Override: the take keys act on round 3's take 1.
        if (data.kind === "override")
            panel.grid.choose(r3, 1, false)
        focusGrid(panel)
        // A read goes out (an event) before the mark lands, and answers after the mark's answer.
        if (data.via === "read") {
            core.emit("asset:" + ref("img_dock"), "event", {kind: "manifest"})
            tryVerify(() => open(core, "asset.get").length === 1, 2000, "a read is out")
        }
        keyClick(data.key)
        compare(markArgs(core).length, 1)
        answerMarks(core)
        const before = tc.updates
        if (data.via === "read")
            core.respond(open(core, "asset.get")[0].id, data.before())
        else
            core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(data.before().structured)))
        tryVerify(() => tc.updates > before, 2000, "the stale state is read")
        wait(0)
        verify(!button.enabled, "a read that doesn't show the mark keeps the hold")
        mouseClick(button)
        compare(signoffArgs(core).length, 0, "nothing sent")
        snap(core, "img_dock", data.after())
        verify(button.enabled, "the read that shows the mark ends the hold")
        compare(signoffArgs(core).length, 0)
    }

    function test_the_hold_falls_back_on_its_own_read() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        panel.settleMs = 100
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        const button = find(panel.bar, "signoffButton")
        focusGrid(panel)
        keyClick(Qt.Key_X)
        answerMarks(core)
        // Another session put the pick back: no read will show the reject.
        snap(core, "img_dock", oneRound("img_dock"))
        verify(!button.enabled, "held")
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the fallback reads the asset")
        verify(!button.enabled, "held until the fallback's own read answers")
        // It doesn't show the reject, and might have started before the asking: one read more.
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock"))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
        verify(!button.enabled)
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock"))
        tryVerify(() => button.enabled, 2000, "the read after the asking ends the hold, whatever it shows")
        compare(find(panel.bar, "chosenText").text, "Round 2: take 1")
    }

    function test_another_asset_going_keeps_the_queued_marks() { // spec: APP-145, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_3)
        keyClick(Qt.Key_4)
        compare(markArgs(core).length, 1, "one out")
        panel.showView({ref: ref("img_gone"), view: "grid"}, false)
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "the other asset is read")
        core.respond(open(core, "asset.get")[0].id, Shapes.refusal("asset.unknown", "No asset img_gone in p."))
        tryVerify(() => panel.detail.gone, 2000)
        verify(panel.message.text.indexOf("weren't applied") < 0 && panel.message.text.indexOf("wasn't applied") < 0,
               "nothing dropped: " + panel.message.text)
        answerMarks(core)
        compare(markArgs(core).map(a => a.asset_id + ":" + (a.flag || a.rating)), ["img_dock:pick", "img_dock:3", "img_dock:4"])
    }

    function test_another_assets_mark_holds_nothing() { // spec: APP-112
        const core = makeCore()
        const panel = makePanel(core)
        panel.settleMs = 50
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        focusGrid(panel)
        keyClick(Qt.Key_P)
        panel.showView({ref: ref("img_two"), view: "grid"}, false)
        tryVerify(() => open(core, "asset.get").length === 1, 3000, "the other asset is read")
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_two", {1: "pick"}))
        tryVerify(() => panel.detail.loaded, 3000)
        answerMarks(core)
        verify(find(panel.bar, "signoffButton").enabled, "img_dock's mark doesn't hold img_two")
        wait(200)
        compare(callsOf(core, "asset.get").length, 2, "and asks no read of img_two")
    }

    // Rounds 2 to 4 of 12 takes and round 5 of `n5`, then `more` runs.
    function grownRounds(id, n5, more) {
        return detailOf(id, [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 12), takesRun(r3, "2026-12-01T09:00:00Z", 12),
                             takesRun(r4, "2026-12-05T09:00:00Z", 12), takesRun(r5, "2026-12-07T09:00:00Z", n5)].concat(more || []))
    }

    function test_a_take_added_keeps_the_scroll_and_the_cells() { // spec: APP-112, APP-163
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", grownRounds("img_dock", 12))
        watchUpdates(panel)
        const grid = panel.grid
        grid.choose(r4, 3, false)
        waitForRendering(grid)
        const y = grid.contentY
        verify(y > 0)
        // The rounds made (round 4, the current one, among them).
        const made = [0, 1, 2, 3].filter(i => !!grid.itemAtIndex(i))
        verify(made.indexOf(2) >= 0, "round 4 is made: " + made)
        const roundItems = made.map(i => grid.itemAtIndex(i))
        // A take added to round 5, then a round added: the rounds keep their delegates and the view
        // its place. (The cells are made again: the bridge resets the whole `takes` model when its
        // row count changes, DetailRows::replace's RowsChange::Reset.)
        snap(core, "img_dock", grownRounds("img_dock", 13))
        compare(grid.contentY, y, "the scroll stays")
        verify(made.every((i, k) => grid.itemAtIndex(i) === roundItems[k]), "the same rounds")
        compare(grid.rounds[3].count, 13)
        verify(grid.cellOf(r4, 3), "the current cell is made")
        snap(core, "img_dock", grownRounds("img_dock", 13, [takesRun("r_20261209_0900", "2026-12-09T09:00:00Z", 2)]))
        compare(grid.contentY, y, "the scroll stays")
        verify(made.every((i, k) => grid.itemAtIndex(i) === roundItems[k]), "the same rounds")
        compare(grid.rounds.length, 5)
        // Scrolled away from the current take by hand: a take landing doesn't pull the view back.
        grid.contentY = 0
        snap(core, "img_dock", grownRounds("img_dock", 14, [takesRun("r_20261209_0900", "2026-12-09T09:00:00Z", 2)]))
        compare(grid.contentY, 0, "the view stays where the user put it")
        compare(current(panel), [r4, 3])
    }

    function test_the_signoff_hold_ends_on_a_read_that_shows_it_data() {
        return [
            {tag: "sign off", kind: "signoff", fallback: false},
            {tag: "sign off, the fallback", kind: "signoff", fallback: true},
            {tag: "override", kind: "override", fallback: false},
            {tag: "override, the fallback", kind: "override", fallback: true}
        ]
    }

    function test_the_signoff_hold_ends_on_a_read_that_shows_it(data) { // spec: CORE-027, CORE-052
        const core = makeCore()
        const panel = makePanel(core)
        if (data.fallback)
            panel.settleMs = 100
        const before = () => data.kind === "signoff" ? twoRounds("img_dock", {2: "pick"}) : autoPicked("img_dock")
        showAsset(core, panel, "img_dock", before())
        watchUpdates(panel)
        const button = data.kind === "signoff" ? find(panel.bar, "signoffButton")
                                               : find(findAll(panel.banner, "autoPickRow")[2], "overrideButton")
        mouseClick(button)
        core.respond(open(core, "asset.signoff")[0].id, Shapes.signedOff(ref("img_dock") + "@1.2.0", "1.2.0"))
        // A stale read (the run still open, or the old approved version) after the answer.
        snap(core, "img_dock", before())
        verify(!button.enabled, "a stale read keeps the hold")
        verify(panel.bar.busy && panel.banner.busy)
        mouseClick(button)
        compare(signoffArgs(core).length, 1, "a second click sends nothing")
        if (data.fallback) {
            tryVerify(() => open(core, "asset.get").length === 1, 2000, "the fallback reads the asset")
            verify(panel.bar.busy && panel.banner.busy, "held until the fallback's own read answers")
            core.respond(open(core, "asset.get")[0].id, before())
            tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
            verify(panel.bar.busy && panel.banner.busy)
            core.respond(open(core, "asset.get")[0].id, before())
            tryVerify(() => !panel.bar.busy && !panel.banner.busy, 2000, "the read after the asking ends the hold")
        } else {
            snap(core, "img_dock", approved(before(), "1.2.0"))
            verify(!panel.bar.busy && !panel.banner.busy, "the read that shows the sign-off ends the hold")
        }
        compare(signoffArgs(core).length, 1)
    }

    // ---- several marks in one hold, capped QA words, another workspace ------------------------

    // A read out; Shift+X on take 1, P and U on take 2; the old read answers.
    function test_the_hold_needs_every_landed_mark() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        const bar = panel.bar
        const button = find(bar, "signoffButton")
        core.emit("asset:" + ref("img_dock"), "event", {kind: "manifest"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "a read is out")
        focusGrid(panel)
        compare(current(panel), [r2, 1])
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_U)
        answerMarks(core)
        compare(markArgs(core).map(a => a.take + ":" + a.flag), ["1:reject", "2:pick", "2:null"])
        // The old read: take 1 picked, take 2 unflagged (U's value, but not Shift+X's).
        const before = tc.updates
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock"))
        tryVerify(() => tc.updates > before, 2000, "the old read is in")
        wait(0)
        verify(bar.waiting, "the old read shows only the last mark: still held")
        verify(!button.enabled)
        mouseClick(button)
        compare(signoffArgs(core).length, 0, "nothing sent")
        snap(core, "img_dock", oneRound("img_dock", {1: "reject"}))
        verify(!bar.waiting, "the read that shows every mark ends the hold")
        compare(find(bar, "chosenText").text, "No take is picked yet.")
        compare(signoffArgs(core).length, 0)
    }

    function test_the_hold_needs_the_rating_and_the_label() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        const bar = panel.bar
        focusGrid(panel)
        keyClick(Qt.Key_3)
        keyClick(Qt.Key_6)
        answerMarks(core)
        // The label shows, the rating not yet: held.
        snap(core, "img_dock", oneRound("img_dock", undefined, undefined, {label: "red"}))
        verify(bar.waiting, "the rating isn't shown yet")
        verify(!find(bar, "signoffButton").enabled)
        snap(core, "img_dock", oneRound("img_dock", undefined, {1: 3}, {label: "red"}))
        verify(!bar.waiting, "both shown")
        verify(find(bar, "signoffButton").enabled)
    }

    // The fallback asks while a read is out; that read is older.
    function test_an_asked_read_must_start_after_the_asking() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        panel.settleMs = 100
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        const bar = panel.bar
        core.emit("asset:" + ref("img_dock"), "event", {kind: "manifest"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "a read is out")
        focusGrid(panel)
        keyClick(Qt.Key_U)
        answerMarks(core)
        // The fallback fires while that read is out: the detail starts no second one.
        wait(400)
        compare(callsOf(core, "asset.get").length, 2, "no read started by the fallback")
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock"))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
        verify(bar.waiting, "the older read doesn't end the hold")
        verify(!find(bar, "signoffButton").enabled)
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock"))
        tryVerify(() => !bar.waiting, 2000, "the read after it ends the hold")
    }

    // A mark that changes nothing; no event; the fallback's one read shows it.
    function test_the_fallback_ends_with_one_read_when_none_was_out() { // spec: CORE-027
        const core = makeCore()
        const panel = makePanel(core)
        panel.settleMs = 100
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        focusGrid(panel)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_U)
        answerMarks(core)
        verify(panel.bar.waiting)
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the fallback reads the asset")
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock"))
        tryVerify(() => !panel.bar.waiting, 2000, "that read shows the mark")
        wait(200)
        compare(callsOf(core, "asset.get").length, 2, "one read")
    }

    // Chips placed in one pass; at most 50 checks measured and joined.
    function test_qa_chips_are_linear_and_capped() { // spec: P4c-R25, APP-156
        const qaOf = n => {
            const q = {}
            for (let i = 1; i <= n; ++i)
                q["check_" + String(i).padStart(4, "0")] = i % 2 ? "pass" : "fail"
            return q
        }
        const a = createTemporaryObject(chipsComponent, tc, {width: 160, maxLines: 2, qa: qaOf(200)})
        const m200 = a.measured.count
        const b = createTemporaryObject(chipsComponent, tc, {width: 160, maxLines: 2, qa: qaOf(2000)})
        const m2000 = b.measured.count
        console.log("QA chips measured: 200 checks " + m200 + ", 2000 checks " + m2000)
        verify(m200 <= 2 * 200, "linear for 200: " + m200)
        verify(m2000 <= 10 * Math.max(m200, 1), "linear for 2000: " + m2000)
        verify(b.hiddenCount > 0 && b.shownCount + b.hiddenCount === 2000)
        // The words: the first 50 checks, then how many more.
        const c = createTemporaryObject(chipsComponent, tc, {width: 160, maxLines: 2, qa: qaOf(60)})
        verify(c.allText.indexOf("check_0050: fail") > 0 && c.allText.indexOf("check_0051") < 0, c.allText.slice(-60))
        verify(c.allText.endsWith("and 10 more"), c.allText.slice(-30))
        const d = createTemporaryObject(chipsComponent, tc, {width: 160, maxLines: 2, qa: qaOf(50)})
        verify(!d.allText.endsWith("more"), "50 checks: all of them")
    }

    function test_the_qa_line_is_capped() { // spec: APP-156, P4c-R25
        const core = makeCore()
        const panel = makePanel(core)
        const q = {}
        for (let i = 1; i <= 60; ++i)
            q["check_" + String(i).padStart(2, "0")] = "pass"
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {}, {}, {qa: {"t1.png": q}}))
        focusGrid(panel)
        const line = find(panel, "currentQaLine")
        verify(line.text.indexOf("check_50: pass") > 0 && line.text.indexOf("check_51") < 0)
        verify(line.text.endsWith("and 10 more"), line.text.slice(-30))
        compare(line.Accessible.description, line.text)
    }

    // The keep boxes stay through a take landing and a round opening.
    function test_the_keep_boxes_stay_in_place() { // spec: APP-156, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        const r4 = "r_20261205_0900"
        const state = (n3, more) => detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {1: "pick"}),
                                                          takesRun(r3, "2026-12-01T09:00:00Z", n3)].concat(more || []))
        showAsset(core, panel, "img_dock", state(2))
        watchUpdates(panel)
        const box = find(panel.bar, "keepRound_" + r3)
        verify(box && box.visible)
        box.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => box.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        verify(box.checked)
        snap(core, "img_dock", state(3))
        verify(find(panel.bar, "keepRound_" + r3) === box, "the same box after a take landed")
        verify(box.activeFocus, "it keeps the keyboard")
        verify(box.checked, "and stays checked")
        snap(core, "img_dock", state(3, [takesRun(r4, "2026-12-05T09:00:00Z", 1)]))
        verify(find(panel.bar, "keepRound_" + r3) === box, "the same box after another round opened")
        verify(box.activeFocus && box.checked)
        verify(find(panel.bar, "keepRound_" + r4))
        // Round 3 closes: its box goes.
        snap(core, "img_dock", detailOf("img_dock", [closedRun(), takesRun(r2, "2026-11-20T09:00:00Z", 4, {1: "pick"}),
                                                     takesRun(r4, "2026-12-05T09:00:00Z", 1)]))
        verify(!find(panel.bar, "keepRound_" + r3), "the closed round's box is gone")
        verify(find(panel.bar, "keepRound_" + r4))
    }

    // A cell makes its tooltip only when needed.
    function test_a_cell_makes_its_tooltip_when_needed() { // spec: APP-038, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        mouseMove(panel, panel.width - 2, panel.height - 2)
        const qa = {"t1.png": {size: "pass"}, "t2.png": {size: "pass"}, "t3.png": {size: "fail"}, "t4.png": {size: "pass"}}
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {}, {}, {qa: qa}))
        const made = () => cells(panel).filter(c => !!find(c, "takeTipLoader").item)
        // The grid has the keyboard: no cell made one (the QA line is the keyboard's place).
        verify(panel.grid.activeFocus, "the grid has the keyboard")
        compare(current(panel), [r2, 1])
        compare(made().length, 0, "no tooltip made, of " + cells(panel).length + " cells")
        keyClick(Qt.Key_Right)
        compare(current(panel), [r2, 2])
        wait(50)
        compare(made().length, 0, "none after a move either")
        compare(find(panel, "currentQaLine").text, "Round 2, take 2 · QA size: pass")
        // The pointer on a cell makes its own, and leaving lets it go.
        const other = cellNamed(panel, 2, 4)
        mouseMove(other, other.width / 2, other.height / 2)
        tryVerify(() => !!find(other, "takeTipLoader").item, 2000, "made on hover")
        compare(made().length, 1)
        mouseMove(panel, panel.width - 2, panel.height - 2)
        tryVerify(() => !find(other, "takeTipLoader").item, 2000, "and let go after")
    }

    // A ref of another workspace is no asset.
    function test_an_asset_of_another_workspace_is_no_asset() { // spec: APP-145, APP-034
        const core = makeCore({workspace: {id: "0123456789abcdef", path: "D:/art/quay"}})
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        compare(callsOf(core, "asset.get").length, 1)
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        tryVerify(() => find(panel, "reviewState").text === "Select an asset in the Asset browser to review its takes.",
                  2000, find(panel, "reviewState").text)
        verify(!panel.hasAsset)
        wait(100)
        compare(callsOf(core, "asset.get").length, 1, "the old ref isn't read in the new workspace")
    }

    // A hello with no workspace shows nothing, as in the Inspector and the browser
    // (Refs.ofWorkspace): the asset held isn't shown, read or writable; back on its workspace, it is.
    function test_a_hello_with_no_workspace_shows_nothing() { // spec: APP-145, ARCH-030
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        verify(panel.readable)
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: null})
        tryVerify(() => find(panel, "reviewState").text === "Select an asset in the Asset browser to review its takes.",
                  2000, find(panel, "reviewState").text)
        verify(!panel.hasAsset)
        verify(!panel.readable, "nothing can be written")
        wait(100)
        compare(callsOf(core, "asset.get").length, 1, "nothing is read")
        core.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
        tryVerify(() => panel.hasAsset, 2000, "shown again on its workspace")
        tryVerify(() => callsOf(core, "asset.get").length === 2, 2000, "and read anew")
    }

    // The last open round closes; the keyboard stays in the panel and its keys work.
    function test_the_keyboard_stays_in_the_panel_when_the_last_round_closes() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        focusGrid(panel)
        mouseClick(find(panel.bar, "signoffButton"))
        core.respond(open(core, "asset.signoff")[0].id, Shapes.signedOff(ref("img_dock") + "@1.2.0", "1.2.0"))
        // The run is sealed: no open round left.
        snap(core, "img_dock", approved(detailOf("img_dock", [closedRun()]), "1.2.0"))
        verify(!panel.grid.visible)
        tryVerify(() => panel.activeFocus, 2000, "the keyboard is in the panel")
        keyClick(Qt.Key_6)
        compare(lastArgs(core, "asset.mark"), {project: "p", asset_id: "img_dock", label: "red"})
    }

    // ---- the rules of the hold and of "+N", one test each -------------------------------------

    // A mark that lands after the panel asked a read resets the asking, so the read that was
    // out (started before that mark landed) doesn't end the hold.
    function test_a_new_mark_resets_the_asking() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        panel.settleMs = 100
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        const bar = panel.bar
        focusGrid(panel)
        keyClick(Qt.Key_X)
        answerMarks(core)
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the fallback reads the asset")
        // That read doesn't show the reject: the panel asks once more.
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock"))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
        panel.settleMs = 60000
        // A rating lands while that read is out.
        keyClick(Qt.Key_3)
        answerMarks(core)
        compare(markArgs(core).length, 2)
        // The read out answers: it shows the reject, not the rating, and it started before the
        // rating landed: held.
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock", {1: "reject"}))
        tryVerify(() => open(core, "asset.get").length === 0, 2000, "the read is in")
        wait(0)
        verify(bar.waiting, "a read older than the new mark doesn't end the hold")
        snap(core, "img_dock", oneRound("img_dock", {1: "reject"}, {1: 3}))
        verify(!bar.waiting, "a read that shows both ends it")
    }

    // A mark lost on the way keeps the hold from ending on a read that shows only the marks
    // that landed; the reads the panel asks end it.
    function test_a_lost_mark_holds_past_a_read_of_the_landed_ones() { // spec: CORE-027, APP-034
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        const bar = panel.bar
        focusGrid(panel)
        keyClick(Qt.Key_X)
        answerMarks(core)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_P)
        core.respond(open(core, "asset.mark")[0].id, {status: "error", error: Shapes.unreachable("closed")})
        // A read that shows the landed reject but not take 2's pick (which may have gone through).
        snap(core, "img_dock", oneRound("img_dock", {1: "reject"}))
        verify(bar.waiting, "held: the lost mark is unknown")
        // The reconnect's two asked reads end it.
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads the asset")
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock", {1: "reject"}))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "the panel reads once more")
        verify(bar.waiting)
        core.respond(open(core, "asset.get")[0].id, oneRound("img_dock", {1: "reject"}))
        tryVerify(() => !bar.waiting, 2000, "the read after the asking ends it")
    }

    // The held places are forgotten when a hold ends: a later hold waits only for its own marks.
    function test_a_later_hold_forgets_the_earlier_places() { // spec: CORE-027, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", oneRound("img_dock"))
        watchUpdates(panel)
        const bar = panel.bar
        focusGrid(panel)
        keyClick(Qt.Key_X)
        answerMarks(core)
        snap(core, "img_dock", oneRound("img_dock", {1: "reject"}))
        verify(!bar.waiting, "the first hold ends")
        // Another session puts the pick back; then a rating of the same take.
        snap(core, "img_dock", oneRound("img_dock"))
        keyClick(Qt.Key_3)
        answerMarks(core)
        verify(bar.waiting, "the rating holds")
        snap(core, "img_dock", oneRound("img_dock", undefined, {1: 3}))
        verify(!bar.waiting, "a read that shows the rating ends it; the old reject isn't waited for")
    }

    // "+N" takes the last line's chips back until it fits there: at every width, every chip and
    // the "+N" stay inside the two lines.
    function test_the_more_chip_takes_places_back_to_fit() { // spec: P4c-R25, APP-156
        // In a shown window: the Flow places only visible chips.
        const panel = makePanel(makeCore())
        const q = {}
        for (let i = 1; i <= 14; ++i)
            q["c" + String(i).padStart(2, "0")] = i % 3 ? "pass" : "fail"
        for (let w = 90; w <= 330; w += 3) {
            const c = createTemporaryObject(chipsComponent, panel, {width: w, maxLines: 2, qa: q})
            waitForItemPolished(c)
            const more = find(c, "qaMore")
            verify(more && more.visible, "width " + w + ": \"+N\" shows")
            compare(c.shownCount + c.hiddenCount, 14, "width " + w + ": every check counted")
            for (const chip of findAll(c, "qaChip").concat([more]))
                verify(chip.y + chip.height <= c.linesHeight + 0.5,
                       "width " + w + ": inside the two lines, y " + chip.y + " of " + c.linesHeight)
        }
    }

    // ---- states -------------------------------------------------------------------------------

    function test_nothing_to_review_text() { // spec: APP-163, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        // No asset yet: one sentence.
        compare(find(panel, "reviewState").text, "Select an asset in the Asset browser to review its takes.")
        verify(!panel.bar.visible)
        panel.showView({ref: ref("img_dock"), view: "grid"}, false)
        tryVerify(() => find(panel, "reviewState").text === "Reading the asset…", 2000, "reading")
        tryVerify(() => open(core, "asset.get").length === 1, 3000)
        core.respond(open(core, "asset.get")[0].id, detailOf("img_dock", [closedRun()]))
        tryVerify(() => panel.detail.loaded, 2000)
        compare(find(panel, "nothingToReview").text, "Nothing to review. This asset has no open takes.")
        verify(find(panel, "nothingToReview").visible)
        verify(!panel.bar.visible, "no bar without an open round")
        compare(cells(panel).length, 0)
        // No open round: the take keys send nothing.
        panel.forceActiveFocus()
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_3)
        compare(markArgs(core).length, 0)
    }

    function test_follows_the_browsers_active_asset() { // spec: APP-145, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        const selection = panel.selection
        selection.active = ref("img_dock")
        selection.selectionChanged()
        compare(panel.detail.assetRef, ref("img_dock"))
        // An Inbox item, or nothing, doesn't change the asset.
        selection.active = "inbox/i_1/cat.png"
        selection.selectionChanged()
        compare(panel.detail.assetRef, ref("img_dock"))
        selection.active = ""
        selection.selectionChanged()
        compare(panel.detail.assetRef, ref("img_dock"))
        // The last of the two wins: showView, then the browser's active asset.
        panel.showView({ref: ref("img_two"), view: "grid"}, false)
        compare(panel.detail.assetRef, ref("img_two"))
        selection.refs = [ref("img_three")]
        selection.active = ref("img_three")
        selection.selectionChanged()
        compare(panel.detail.assetRef, ref("img_three"))
        // A selection write that leaves the active asset as it was doesn't take the asset back.
        panel.showView({ref: ref("img_two"), view: "grid"}, false)
        selection.selectionChanged()
        compare(panel.detail.assetRef, ref("img_two"))
        // Review writes nothing but the scope, and only while it has the keyboard.
        compare(selection.refs, [ref("img_three")])
        compare(selection.active, ref("img_three"))
    }

    function test_selection_scope_is_grid_while_review_has_the_keyboard() { // spec: APP-145
        const core = makeCore()
        const panel = makePanel(core)
        const selection = panel.selection
        const outside = tc.host.outside
        // The browser had the keyboard and its scope; then Review takes the keyboard.
        outside.forceActiveFocus()
        selection.scope = "active"
        let changes = 0
        const count = () => ++changes
        selection.selectionChanged.connect(count)
        showAsset(core, panel, "img_dock", twoRounds("img_dock"))
        tryVerify(() => panel.grid.activeFocus, 2000, "the grid has the keyboard")
        compare(selection.scope, "grid", "the Grid view is shown")
        compare(changes, 1, "one selectionChanged()")
        // Another writes the scope, then the keyboard leaves Review: Review leaves it as it is.
        selection.scope = "active"
        outside.forceActiveFocus()
        tryVerify(() => !panel.activeFocus, 2000, "the keyboard is outside Review")
        panel.showView({ref: ref("img_dock"), view: "loupe"}, false)
        wait(50)
        compare(selection.scope, "active", "not written without the keyboard")
        compare(changes, 1)
        selection.selectionChanged.disconnect(count)
    }

    function test_show_view() { // spec: APP-112, APP-143
        const core = makeCore()
        const panel = makePanel(core)
        verify(typeof panel.compareVersions === "function", "compareVersions exists")
        const outside = tc.host.outside
        outside.forceActiveFocus()
        tryVerify(() => !panel.activeFocus, 2000, "the keyboard is outside Review")
        panel.showView({ref: ref("img_dock"), view: "compare"}, true)
        compare(panel.detail.assetRef, ref("img_dock"))
        compare(panel.view, "compare")
        compare(panel.shownView, "compare")
        tryVerify(() => panel.activeFocus, 2000, "the panel takes the keyboard")
        tryVerify(() => open(core, "asset.get").length === 1, 3000)
        core.respond(open(core, "asset.get")[0].id, twoRounds("img_dock"))
        tryVerify(() => !!panel.compare && panel.compare.zoomA.activeFocus, 2000, "Compare's first picture takes it once it shows")
        // Anything else changes nothing.
        panel.showView({ref: ref("img_two"), view: "filmstrip"}, false)
        compare(panel.detail.assetRef, ref("img_dock"))
        compare(panel.view, "compare")
        panel.showView(null, true)
        compare(panel.view, "compare")
        // Without focus the keyboard stays where it is.
        outside.forceActiveFocus()
        panel.showView({ref: ref("img_dock"), view: "survey"}, false)
        compare(panel.view, "survey")
        verify(outside.activeFocus, "the keyboard stays outside")
        panel.compareVersions({ref: ref("img_dock"), versions: ["1.0.0", "1.1.0"]}, false)
        compare(panel.view, "compare", "compareVersions shows Compare")
        verify(panel.versionsMode, "of two sealed versions")
        verify(outside.activeFocus, "without focus the keyboard stays outside")
    }

    function test_gone_asset() { // spec: APP-112, APP-145, CORE-157
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", autoPicked("img_dock"))
        verify(panel.bar.visible && panel.banner.visible)
        focusGrid(panel)
        // Trashed.
        core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "t_1"})
        tryVerify(() => panel.detail.gone, 2000)
        compare(find(panel, "reviewState").text, "This asset is in the trash.")
        verify(!panel.bar.visible, "no bar")
        verify(!panel.banner.visible, "no Override")
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_4)
        keyClick(Qt.Key_6)
        keyClick(Qt.Key_B)
        compare(core.calls.filter(c => ["asset.mark", "asset.signoff", "collections.list", "collection.save"].indexOf(c.name) >= 0).length,
                0, "the keys are inert")
        // Moved away.
        showAsset(core, panel, "img_two", twoRounds("img_two"))
        core.emit("asset:" + ref("img_two"), "event", {kind: "moved", from: "p/img_two", to: "q/img_two"})
        tryVerify(() => panel.detail.gone, 2000)
        compare(find(panel, "reviewState").text, "This asset was renamed or moved; select it again in the Asset browser.")
        // Unknown.
        panel.showView({ref: ref("img_gone"), view: "grid"}, false)
        tryVerify(() => open(core, "asset.get").length === 1, 3000)
        core.respond(open(core, "asset.get")[0].id, Shapes.refusal("asset.unknown", "No asset img_gone in p."))
        tryVerify(() => panel.detail.gone, 2000)
        compare(find(panel, "reviewState").text, "This asset can't be found; it may have been renamed or removed.")
        verify(!panel.bar.visible && !panel.banner.visible)
    }

    function test_a_failed_read_and_not_connected() { // spec: APP-034, APP-112
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", twoRounds("img_dock", {1: "pick"}))
        // A failed re-read keeps what is shown, says the core's words, and offers Try again.
        core.emit("asset:" + ref("img_dock"), "event", {kind: "manifest"})
        tryVerify(() => open(core, "asset.get").length === 1, 2000)
        core.respond(open(core, "asset.get")[0].id, Shapes.refusal("store.io", "The manifest couldn't be read."))
        tryVerify(() => find(panel, "reviewError").visible, 2000)
        compare(find(panel, "reviewError").text, "The asset couldn't be read: The manifest couldn't be read.")
        compare(cells(panel).length, 6, "what is shown is kept")
        // The panel's column is laid out again with the error's row in it.
        waitForItemPolished(find(panel, "reviewTryAgain").parent.parent)
        mouseClick(find(panel, "reviewTryAgain"))
        tryVerify(() => open(core, "asset.get").length === 1, 2000, "Try again reads it again")
        // Not connected: everything that writes is off.
        core.applyState({connection: "reconnecting"})
        verify(find(panel, "reviewOffline").visible)
        verify(!find(panel.bar, "signoffButton").enabled)
        verify(!find(panel, "reviewTryAgain").enabled)
        core.applyState({connection: "ready"})
        tryVerify(() => find(panel.bar, "signoffButton").enabled, 2000)
    }

    // ---- untrusted text -----------------------------------------------------------------------

    function test_hostile_strings_are_plain_text() { // spec: APP-156, ARCH-060, P4c-R25
        const core = makeCore()
        const panel = makePanel(core)
        const long = "<b>bold</b><img src=\"http://example.invalid/x.png\">\u202E" + "w".repeat(2000)
        const cands = [{file: "t1.png", gates: {[long]: "pass"}}, {file: "t2.png", gates: {}}, {file: "t3.png", gates: {}}]
        const answer = autoPicked("img_dock", cands, "<b>x</b>\u202E" + "r".repeat(2000))
        // The open round's QA: a hostile check id and verdict.
        answer.structured.candidate_runs[2] = takesRun(r3, "2026-12-01T09:00:00Z", 2, {}, {},
                                                       {qa: {"t1.png": {[long]: "<i>pass</i>\u202E" + "v".repeat(2000)}}})
        showAsset(core, panel, "img_dock", answer)
        watchUpdates(panel)
        const texts = findAll(panel, "qaChipText")
        verify(texts.length >= 2, "the chips show: " + texts.length)
        for (const t of texts) {
            compare(t.textFormat, Text.PlainText, "a chip is plain text")
            verify(t.text.indexOf("\u202E") < 0, "no bidi control left: " + t.text.slice(0, 40))
            verify(t.text.indexOf("<b>bold</b>") === 0, "markup as written")
            tryVerify(() => t.width <= t.parent.parent.width + 1, 2000, "the chip stays inside its row")
        }
        const cell = cellNamed(panel, 3, 1)
        tryVerify(() => cell.width < 400, 2000, "the cell keeps its size: " + cell.width)
        // The banner's title (the sizes after the banner's layout).
        const title = find(panel.banner, "autoPickTitle")
        compare(title.textFormat, Text.PlainText, "the title is plain text")
        verify(title.text.indexOf("\u202E") < 0, "no bidi control in the title")
        verify(title.text.indexOf("<b>x</b>") >= 0, "the title's markup as written")
        waitForItemPolished(panel.banner)
        tryVerify(() => title.width <= panel.banner.width, 2000,
                  "the title stays inside the banner: " + title.width + " of " + panel.banner.width)
        compare(title.elide, Text.ElideRight, "the title is elided")
        // The QA line, while the grid has the keyboard on that take.
        panel.grid.choose(r3, 1, true)
        const line = find(panel, "currentQaLine")
        compare(line.textFormat, Text.PlainText, "the QA line is plain text")
        verify(line.text.indexOf("\u202E") < 0 && line.text.indexOf("<b>bold</b>") >= 0, "the QA line: " + line.text.slice(0, 60))
        compare(line.elide, Text.ElideRight, "the QA line is elided")
        tryVerify(() => line.width <= panel.width, 2000, "the QA line stays inside the panel: " + line.width)
        // A mark refused with hostile words: the message line.
        keyClick(Qt.Key_P)
        core.respond(open(core, "asset.mark")[0].id, Shapes.refusal("params.invalid", "<b>no</b>\u202E" + "m".repeat(2000)))
        const msg = panel.message
        compare(msg.textFormat, Text.PlainText, "the message line is plain text")
        verify(msg.text.indexOf("\u202E") < 0 && msg.text.indexOf("1 edit wasn't applied: <b>no</b>") === 0, "the message line: " + msg.text.slice(0, 40))
        waitForItemPolished(msg.parent)
        tryVerify(() => msg.text.length < 400 && msg.width <= panel.width, 2000, "cut: " + msg.text.length + ", " + msg.width)
        // An Override refused with hostile words: the banner's refusal; a sign-off's: the bar's.
        mouseClick(find(findAll(panel.banner, "autoPickRow")[0], "overrideButton"))
        core.respond(open(core, "asset.signoff")[0].id, Shapes.refusal("params.invalid", "<i>o</i>\u202E" + "o".repeat(3000)))
        const over = find(panel.banner, "overrideRefusal")
        compare(over.textFormat, Text.PlainText, "the banner's refusal is plain text")
        verify(over.text.indexOf("\u202E") < 0 && over.text.indexOf("<i>o</i>") === 0, "the banner's refusal: " + over.text.slice(0, 40))
        compare(over.maximumLineCount, 2, "the banner's refusal takes two lines at most")
        snap(core, "img_dock", (() => { const a = autoPicked("img_dock", cands, "x");
                                        a.structured.candidate_runs[2] = takesRun(r3, "2026-12-01T09:00:00Z", 2, {1: "pick"});
                                        return a })())
        mouseClick(find(panel.bar, "signoffButton"))
        core.respond(open(core, "asset.signoff")[0].id, Shapes.refusal("params.invalid", "<u>s</u>\u202E" + "s".repeat(3000)))
        const bar = find(panel.bar, "signoffRefusal")
        compare(bar.textFormat, Text.PlainText, "the bar's refusal is plain text")
        verify(bar.text.indexOf("\u202E") < 0 && bar.text.indexOf("<u>s</u>") === 0, "the bar's refusal: " + bar.text.slice(0, 40))
        compare(bar.maximumLineCount, 2, "the bar's refusal takes two lines at most")
        waitForItemPolished(panel.bar)
        tryVerify(() => bar.width <= panel.bar.width, 2000, "the bar's refusal stays inside the bar: " + bar.width)
        // Nothing was loaded from the markup.
        compare(core.calls.filter(c => JSON.stringify(c.args).indexOf("example.invalid") >= 0).length, 0,
                "nothing loaded from the markup")
    }

    function test_a_hostile_file_name_in_a_banner_row() { // spec: APP-156, ARCH-060
        const core = makeCore()
        const panel = makePanel(core)
        const name = "<b>f</b>\u202E" + "n".repeat(2000) + ".png"
        const cands = [{file: name, gates: {size: "pass"}}, {file: "t2.png", gates: {}}]
        const answer = autoPicked("img_dock", cands, "x")
        // The sealing run lists no takes: the rows are the record's candidates by file name.
        answer.structured.candidate_runs[1].files = []
        showAsset(core, panel, "img_dock", answer)
        const rows = findAll(panel.banner, "autoPickRow")
        compare(rows.length, 2)
        const label = find(rows[0], "autoPickRowLabel")
        compare(label.textFormat, Text.PlainText)
        verify(label.text.indexOf("\u202E") < 0 && label.text.indexOf("<b>f</b>") === 0, label.text.slice(0, 40))
        compare(label.elide, Text.ElideRight)
        verify(label.width < 400)
    }

    // ---- the first paint ----------------------------------------------------------------------

    function test_first_paint_of_500_takes_in_10_rounds_data() {
        return [{tag: "10 rounds of 50", rounds: 10, takes: 50}, {tag: "1 round of 500", rounds: 1, takes: 500}]
    }

    function test_first_paint_of_500_takes_in_10_rounds(data) { // spec: APP-038, P4c-R14
        const core = makeCore()
        const panel = makePanel(core)
        const runs = [closedRun()]
        for (let r = 0; r < data.rounds; ++r)
            runs.push(takesRun("r_202612" + String(r + 10) + "_0900", "2026-12-" + String(r + 10) + "T09:00:00Z", data.takes))
        const answer = detailOf("img_big", runs)
        panel.showView({ref: ref("img_big"), view: "grid"}, true)
        tryVerify(() => open(core, "asset.get").length === 1, 3000)
        const start = Date.now()
        core.respond(open(core, "asset.get")[0].id, answer)
        tryVerify(() => cells(panel).length > 0, 5000, "cells show")
        waitForRendering(panel)
        const ms = Date.now() - start
        compare(headings(panel)[0], "Round 2 · " + data.takes + " takes")
        wait(100)
        const asked = core.calls.filter(c => c.kind === "appCall" && c.name === "app/thumbs.request")
                                .reduce((n, c) => n + (c.args.items || []).length, 0)
        const inView = cells(panel).filter(c => {
            const p = c.mapToItem(panel.grid, 0, 0)
            return p.y < panel.grid.height && p.y + c.height > 0
        }).length
        console.log("Review first paint, " + data.tag + ": " + ms + " ms; cells made " + cells(panel).length
                    + ", in view " + inView + ", thumbnails asked " + asked)
        verify(asked > 0, "the cells in view ask")
        verify(asked <= inView, "only the cells in view ask: " + asked + " of " + inView)
        // Each at the tier nearest above the picture's size.
        const tiers = core.calls.filter(c => c.name === "app/thumbs.request").map(c => c.args.tier)
        verify(tiers.every(t => t === panel.grid.tier), "tier " + tiers)
        compare(panel.grid.tier, 160)
    }

    // ---- accessibility ------------------------------------------------------------------------

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        showAsset(core, panel, "img_dock", autoPicked("img_dock", undefined, "vision_score"))
        verify(panel.banner.visible && panel.bar.visible)
        compare(headings(panel), ["Round 3 · 2 takes"])
        // Two open rounds, the banner and the bar.
        const answer = autoPicked("img_dock")
        answer.structured.candidate_runs.push(takesRun("r_20261205_0900", "2026-12-05T09:00:00Z", 3, {1: "pick"}))
        core.emit("asset:" + ref("img_dock"), "snapshot", JSON.parse(JSON.stringify(answer.structured)))
        tryVerify(() => headings(panel).length === 2, 2000, "two open rounds: " + headings(panel))
        // The button on a take's picture is no tab stop (the grid is one, and Enter does the same).
        compare(walk.report(panel, item => item.objectName === "openInWindow"), [])
        verify(walk.interactiveCount(panel) >= 6, "the walk saw the controls")
        compare(panel.grid.Accessible.name.indexOf("Takes"), 0)
    }
}
