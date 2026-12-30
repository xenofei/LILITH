// The Asset browser's left column (APP-157, CORE-155, CORE-152, CORE-170, CORE-179; P4c-R15;
// Appendix J "Asset browser"): the sources (projects, "All", collections, saved searches,
// the Inbox and its count), the facets with the core's counts, the filter chips, the collection
// dialog and the "Recently deleted" line, and each source's filters, sort and size kept in
// browser.json; the reads on the core's events; a source that stops existing; names shown as
// plain text; the keys; the accessibility walk; and the list's race with a change of source. The
// panel runs in a window of its own at the shell's 1280 x 800, on FakeCore and the core's own
// shapes (CoreShapes.js).
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "BrowserSources"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"
    readonly property string c1: "11111111-2222-4333-8444-555555555555"
    readonly property string s1: "11111111-2222-4333-8444-666666666666"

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
            property string stateDir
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
                stateDir: host.stateDir
                shown: host.shownAtStart
                // A test writes browser.json itself (flushBrowserState), unless it says otherwise.
                stateWriteMs: 60000
            }
        }
    }

    A11yWalk { id: walk }

    function cleanup() {
        Thumbs.core = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function makeCore(over) {
        return fakeComponent.createObject(tc, over || {})
    }

    function makePanel(core, over) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, Object.assign({core: core}, over || {}))
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window is active")
        return host.panel
    }

    function projectRows() {
        return [{project: "p", name: "Pier", status: "active", assets: 5},
                {project: "q", name: "Quay", status: "active", assets: 2}]
    }

    function collectionRows() {
        return [Shapes.quickCollection(), Shapes.collection(c1, "Moodboard"),
                Shapes.savedSearch(s1, "Approved heroes", {status: ["approved"]})]
    }

    // The calls of `name` still open (neither answered nor cancelled), as FakeCore holds them: ids
    // start again with each FakeCore.
    function open(core, name) {
        return core.calls.filter(c => c.name === name && (c.id in core._open))
    }

    function answer(core, c, outcome) {
        return core.respond(c.id, outcome)
    }

    // An answer to the call `c` delivered whether or not it is still open (FakeCore's respond
    // drops a cancelled call's): what a core whose answer was already on its way does.
    function lateAnswer(core, c, outcome) {
        const rest = Object.assign({}, outcome)
        delete rest.status
        core.callFinished(c.id, JSON.stringify(rest))
    }

    // The source list's reads answered: `lists` {projects, collections, inbox (entries), inboxMore}.
    function answerLists(core, lists) {
        const l = Object.assign({projects: projectRows(), collections: collectionRows(), inbox: [], inboxMore: false}, lists || {})
        for (const c of open(core, "projects.list"))
            answer(core, c, Shapes.projectsList(l.projects))
        for (const c of open(core, "collections.list"))
            answer(core, c, Shapes.collectionsList(l.collections))
        for (const c of open(core, "inbox.list").filter(c => c.args.limit === 500))
            answer(core, c, Shapes.inboxPage(l.inbox, l.inboxMore ? "c500" : null))
    }

    // Every open `assets.query` answered over `all`; a first page's facets are `facets` (an object
    // or a function of the arguments) in place of FakeCore's.
    function answerQueries(core, all, facets) {
        let n = 0
        for (const c of open(core, "assets.query")) {
            const out = core.assetsQueryAnswer(c.args, all)
            if (c.args.facets && facets) {
                out.structured.facets = typeof facets === "function" ? facets(c.args) : facets
                out.structured.tags_more = false
            }
            if (answer(core, c, out))
                ++n
        }
        return n
    }

    // The panel with its lists read and its first page listed.
    function ready(core, panel, all, facets, lists) {
        tryVerify(() => {
            answerLists(core, lists)
            answerQueries(core, all || [], facets)
            return panel.sources.projectsRead && panel.sources.collectionsRead && panel.sources.inboxCount >= 0
                   && panel.assets.loaded
        }, 5000, "the lists are read and the first page listed")
    }

    // The arguments of the last page asked (not a facets read of one row).
    function lastQuery(core) {
        const qs = core.calls.filter(c => c.name === "assets.query" && c.args.limit !== 1)
        return qs.length > 0 ? qs[qs.length - 1].args : null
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

    function facetRow(panel, key) {
        let r = null
        tryVerify(() => (r = find(panel.facets, "facetRow_" + key)) !== null, 2000, "the facet row " + key)
        return r
    }

    function sourceRow(panel, key) {
        let r = null
        tryVerify(() => (r = find(panel.sources.view, "source_" + key)) !== null, 2000, "the source row " + key)
        return r
    }

    // A click on an item of the left column (a row: on its body, under its group's heading),
    // scrolled into view first, once laid out.
    function clickRow(panel, item) {
        waitForItemPolished(item.parent)
        panel.revealInColumn(item)
        wait(50)
        mouseClick(find(item, "rowBody") || item)
    }

    function facets1() {
        const tags = []
        for (let i = 0; i < 13; ++i)
            tags.push({value: "t" + String(i).padStart(2, "0"), count: 30 - i})
        return {status: [{value: "approved", count: 5}, {value: "draft", count: 3}],
                type: [{value: "image", count: 6}, {value: "weird_kind", count: 2}],
                tags: tags,
                rating: [{value: 0, count: 4}, {value: 4, count: 2}, {value: 5, count: 1}],
                label: [{value: "red", count: 2}, {value: null, count: 6}],
                flag: [{value: "pick", count: 1}, {value: null, count: 7}],
                notes: [{value: "open", count: 2}]}
    }

    function plain(project, n) {
        const out = []
        for (let i = 0; i < n; ++i)
            out.push(Shapes.assetSummary(project, project + "_" + String(i).padStart(3, "0")))
        return out
    }

    // ---- tests --------------------------------------------------------------------------------

    function test_facet_click_sends_or_within_and_across() { // spec: APP-157, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 8)
        ready(core, panel, all, facets1())
        const click = key => clickRow(panel, facetRow(panel, key))
        const after = (what, check) => tryVerify(() => {
            answerQueries(core, all, facets1())
            const q = lastQuery(core)
            return q && check(q)
        }, 2000, what + ": " + JSON.stringify(lastQuery(core)))
        click("status|approved")
        after("one status", q => JSON.stringify(q.status) === JSON.stringify(["approved"]))
        click("status|draft")
        after("two statuses, either", q => JSON.stringify(q.status) === JSON.stringify(["approved", "draft"]))
        click("type|image")
        after("and a type", q => JSON.stringify(q.type) === JSON.stringify(["image"]) && q.status.length === 2)
        click("label|none")
        click("label|red")
        after("no label or red", q => JSON.stringify(q.label) === JSON.stringify(["none", "red"]))
        click("flag|pick")
        after("picked", q => JSON.stringify(q.flag) === JSON.stringify(["pick"]))
        click("rating_min|4")
        after("four and up", q => q.rating_min === 4)
        click("rating_min|5")
        after("five replaces four", q => q.rating_min === 5)
        click("notes|open")
        after("open notes", q => q.notes === "open")
        click("deprecated|show")
        after("deprecated shown", q => q.deprecated === "show")
        const q = lastQuery(core)
        compare([q.project, q.status, q.type, q.label, q.flag, q.rating_min, q.notes, q.deprecated],
                ["p", ["approved", "draft"], ["image"], ["none", "red"], ["pick"], 5, "open", "show"], "every facet, together")
        verify(facetRow(panel, "status|approved").checked && facetRow(panel, "deprecated|show").checked, "ticked")
        // One click unticks one value; the last value takes its argument with it.
        click("status|approved")
        after("one left", q => JSON.stringify(q.status) === JSON.stringify(["draft"]))
        click("status|draft")
        after("none left", q => q.status === undefined)
        click("rating_min|5")
        click("deprecated|show")
        after("no rating, deprecated hidden again", q => q.rating_min === undefined && q.deprecated === "hide")
    }

    function test_counts_follow_facets() { // spec: APP-157, CORE-152, P4c-R37
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 8)
        // Before any facets: no counts.
        tryVerify(() => find(panel.facets, "facetRow_notes|open") !== null, 2000)
        compare(find(facetRow(panel, "notes|open"), "facetCount").text, "", "no count before the core's")
        ready(core, panel, all, facets1())
        const count = key => find(facetRow(panel, key), "facetCount").text
        tryVerify(() => count("status|approved") === "5", 2000, count("status|approved"))
        compare(count("status|draft"), "3")
        compare(count("type|weird_kind"), "2")
        compare(facetRow(panel, "type|weird_kind").text, "weird_kind", "an undeclared type shows by its id")
        compare(count("rating_min|4"), "3", "four and up: 2 + 1")
        compare(count("rating_min|5"), "1")
        compare(count("rating_min|1"), "3", "one and up: an unrated asset isn't counted")
        compare(count("label|none"), "6")
        compare(facetRow(panel, "label|none").text, "No label")
        compare(count("notes|open"), "2")
        verify(!find(panel.facets, "facetRow_flag|null"), "no flag has no argument, so no row")
        // Tags: the ten largest, then "More tags".
        const tagRows = () => panel.facets.rows.filter(r => r.facet === "tags").length
        compare(tagRows(), 10)
        compare(facetRow(panel, "tags_more|more").text, "More tags (3)")
        clickRow(panel, facetRow(panel, "tags_more|more"))
        tryVerify(() => tagRows() === 13, 2000, "all thirteen")
        compare(facetRow(panel, "tags_more|fewer").text, "Fewer tags")
        clickRow(panel, facetRow(panel, "tags_more|fewer"))
        tryVerify(() => tagRows() === 10, 2000, "ten again")
        // A chosen value the facets no longer name stays listed at 0, ticked, a rating too; the
        // counts follow.
        clickRow(panel, facetRow(panel, "status|draft"))
        clickRow(panel, facetRow(panel, "rating_min|5"))
        const facets2 = Object.assign(facets1(), {status: [{value: "approved", count: 4}], rating: [{value: 4, count: 2}]})
        tryVerify(() => {
            answerQueries(core, all, facets2)
            return count("status|approved") === "4"
        }, 3000, "the new counts")
        compare(count("status|draft"), "0")
        verify(facetRow(panel, "status|draft").checked, "still ticked")
        compare(count("rating_min|5"), "0", "a chosen rating at 0 stays listed")
        verify(facetRow(panel, "rating_min|5").checked, "and ticked")
        // The Inbox has no facets.
        panel.chooseSource("inbox")
        verify(!panel.facets.visible, "no facets for the Inbox")
        panel.chooseSource("project:p")
        verify(panel.facets.visible)
    }

    // Facet counts are the source's and its filters' own: a change of source drops the old ones
    // at once (M4), and so does a read that fails (L-4).
    function test_counts_never_outlive_their_source_or_a_failed_read() { // spec: APP-157, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 8).concat(plain("q", 3))
        ready(core, panel, all, facets1())
        const count = key => find(facetRow(panel, key), "facetCount").text
        tryVerify(() => count("status|approved") === "5", 2000)
        panel.chooseSource("project:q")
        verify(panel.facets.facets === null, "no count of p's under q")
        wait(50)
        verify(panel.facets.facets === null, "nor a moment later")
        tryVerify(() => {
            answerQueries(core, all, {status: [{value: "approved", count: 1}]})
            return panel.facets.facets !== null && count("status|approved") === "1"
        }, 2000, "q's own counts")
        // The next read fails: the counts of the earlier filters go.
        panel.setFilters({status: ["approved"]})
        tryVerify(() => {
            for (const c of open(core, "assets.query"))
                answer(core, c, Shapes.refusal("params.invalid", "That filter isn't known."))
            return !!panel.assets.error
        }, 2000, "the read fails")
        verify(panel.facets.facets === null, "no count of the earlier filters")
        compare(count("status|approved"), "", "the chosen value stays listed, with no count")
    }

    function test_filters_sort_and_size_restore_per_source() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("browser-state")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({
            version: 1, loupe: "speed", zoom_hint: 3,
            sources: {"collection:gone": {filters: {status: ["draft"]}, sort: {field: "asset_id", dir: "asc"}, tile_px: 96}},
            last_source: null})))
        const panel = makePanel(core, {stateDir: dir})
        compare(panel.loupe, "speed", "the loupe setting is read")
        const all = plain("p", 4).concat(plain("q", 3))
        ready(core, panel, all)
        compare(panel.source, "project:p")
        // p: a filter, a sort and a size.
        panel.setFilters({status: ["approved"]})
        panel.sortIndex = 2
        panel.tilePx = 256
        // q, never seen: the defaults.
        panel.chooseSource("project:q")
        compare([JSON.stringify(panel.filters), panel.sortIndex, panel.tilePx], ["{}", 0, 160], "q's defaults")
        tryVerify(() => { answerQueries(core, all); const q = lastQuery(core); return q.project === "q" && q.status === undefined },
                  2000, "q is read with no filter")
        panel.setFilters({tags: ["sea"]})
        panel.tilePx = 96
        // Back to p: its own.
        panel.chooseSource("project:p")
        compare([JSON.stringify(panel.filters), panel.sortIndex, panel.tilePx], ['{"status":["approved"]}', 2, 256], "p's again")
        tryVerify(() => {
            answerQueries(core, all)
            const q = lastQuery(core)
            return q.project === "p" && JSON.stringify(q.status) === '["approved"]' && q.sort.field === "updated"
        }, 2000, "p is read with its own")
        // Coalesced: nothing written yet.
        const kept = () => JSON.parse(TestFiles.read(dir + "/browser.json"))
        verify(kept().sources["collection:gone"], "not written yet")
        panel.flushBrowserState()
        const k = kept()
        compare(k.version, 1)
        compare(k.last_source, "project:p")
        compare(k.sources["project:p"].filters, {status: ["approved"]})
        compare(k.sources["project:p"].sort, {field: "updated", dir: "desc"})
        compare(k.sources["project:p"].tile_px, 256)
        compare(k.sources["project:q"].filters, {tags: ["sea"]})
        compare(k.sources["project:q"].tile_px, 96)
        compare(k.sources["collection:gone"].tile_px, 96, "a source the lists don't hold keeps its entry")
        compare([k.loupe, k.zoom_hint], ["speed", 3], "the loupe and an unknown key are kept")

        // A panel shown again: the last source with its own state.
        panel.chooseSource("project:q")
        panel.flushBrowserState()
        const again = makePanel(makeCore(), {stateDir: dir})
        compare(again.source, "project:q", "the last source")
        compare([JSON.stringify(again.filters), again.tilePx], ['{"tags":["sea"]}', 96])
        // With a short wait, a change is written by itself.
        again.stateWriteMs = 50
        again.tilePx = 384
        tryVerify(() => kept().sources["project:q"].tile_px === 384, 3000, "written after the wait")
    }

    // M-4: the file is shared by every workspace, so another workspace's sources (never in the
    // lists) keep their state; an entry goes when this panel sees its source deleted.
    function test_kept_state_survives_another_workspace_and_goes_with_a_delete() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("other-workspace")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, last_source: "project:p", sources: {
            ["collection:" + c1]: {filters: {tags: ["sea"]}, sort: null, tile_px: 256},
            ["collection:" + s1]: {filters: {}, sort: null, tile_px: 384}}})))
        const panel = makePanel(core, {stateDir: dir})
        const all = plain("p", 3).concat(plain("q", 2))
        ready(core, panel, all)
        const kept = () => JSON.parse(TestFiles.read(dir + "/browser.json")).sources
        panel.setFilters({status: ["approved"]})
        panel.chooseSource("project:q")
        panel.tilePx = 96
        panel.chooseSource("project:p")
        panel.flushBrowserState()
        compare(Object.keys(kept()).sort(), ["collection:" + c1, "collection:" + s1, "project:p", "project:q"])
        // Another workspace, its lists read, then a write: every entry stays.
        core.workspace = {id: "ws2", path: "D:/art/reef"}
        answerLists(core, {projects: [{project: "r", name: "Reef", status: "active", assets: 0}], collections: [Shapes.quickCollection()]})
        tryVerify(() => panel.sources.projectsRead && panel.sources.collectionsRead, 2000, "the other workspace's lists")
        verify(panel.source !== "project:p", "p isn't in this workspace")
        panel.flushBrowserState()
        compare(Object.keys(kept()).sort(), ["collection:" + c1, "collection:" + s1, "project:p", "project:q"],
                "the other workspace's entries are kept")
        compare(kept()["project:p"].filters, {status: ["approved"]})
        // Back: a collection deleted elsewhere (its event, then the list without it) loses its entry.
        core.workspace = {id: "0123456789abcdef", path: "D:/art/harbor"}
        answerLists(core)
        tryVerify(() => panel.sources.collectionsRead, 2000)
        core.emit("workspace", "event", Shapes.collectionEvent(s1, {id: s1, name: "Approved heroes", kind: "search", rule: {}}))
        answerLists(core, {collections: [Shapes.quickCollection(), Shapes.collection(c1, "Moodboard")]})
        panel.flushBrowserState()
        verify(!(("collection:" + s1) in kept()), "a delete seen in an event drops the entry")
        verify(("collection:" + c1) in kept())
        // This panel's own delete, of the source shown.
        clickRow(panel, sourceRow(panel, "collection:" + c1))
        compare(panel.tilePx, 256)
        clickRow(panel, panel.sources.deleteButton)
        tryVerify(() => open(core, "collection.delete").length === 1, 2000)
        answer(core, open(core, "collection.delete")[0], Shapes.collectionDeleted("tr_c1"))
        answerLists(core, {collections: [Shapes.quickCollection()]})
        tryVerify(() => panel.source === "project:p", 2000)
        panel.flushBrowserState()
        compare(Object.keys(kept()).sort(), ["project:p", "project:q"], "its own delete drops the entry")
    }

    // M-4: the file is bounded: over 500 entries, those the lists don't hold go first, in key order.
    function test_kept_state_is_bounded() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("bounded")
        const sources = {"project:p": {filters: {tags: ["sea"]}, sort: null, tile_px: 96}}
        for (let i = 0; i < 502; ++i)
            sources["project:x" + String(i).padStart(3, "0")] = {filters: {}, sort: null, tile_px: 256}
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, last_source: "project:p", sources: sources})))
        const panel = makePanel(core, {stateDir: dir})
        ready(core, panel, plain("p", 3))
        panel.tilePx = 384
        panel.flushBrowserState()
        const kept = JSON.parse(TestFiles.read(dir + "/browser.json")).sources
        compare(Object.keys(kept).length, 500)
        verify(!("project:x000" in kept) && !("project:x001" in kept) && !("project:x002" in kept), "the first three by key")
        verify("project:x003" in kept && "project:x501" in kept)
        compare(kept["project:p"].tile_px, 384, "the source the lists hold stays")
    }

    // L-B: the bound never drops the source shown, nor guesses from a list not read (or failed).
    function test_the_bound_keeps_the_source_shown() { // spec: APP-157, P4c-R15
        const sources = {"project:p": {filters: {tags: ["sea"]}, sort: null, tile_px: 96}}
        const projects = [{project: "p", name: "Pier", status: "active", assets: 3}]
        for (let i = 0; i < 500; ++i) {
            const x = "x" + String(i).padStart(3, "0")
            sources["project:" + x] = {filters: {}, sort: null, tile_px: 256}
            projects.push({project: x, name: x, status: "active", assets: 0})
        }
        const file = JSON.stringify({version: 1, last_source: "project:p", sources: sources})
        // R3: a flush before projects.list lands; R3b: with it refused; then with every key held.
        for (const how of ["unread", "refused", "held"]) {
            const core = makeCore()
            const dir = TestFiles.newDir("bound-" + how)
            verify(TestFiles.write(dir + "/browser.json", file))
            const panel = makePanel(core, {stateDir: dir})
            tryVerify(() => open(core, "projects.list").length === 1, 2000)
            if (how === "refused")
                answer(core, open(core, "projects.list")[0], Shapes.refusal("store.io", "The disk is busy."))
            else if (how === "held")
                answerLists(core, {projects: projects})
            compare(panel.source, "project:p", how)
            panel.tilePx = 384
            panel.flushBrowserState()
            const kept = JSON.parse(TestFiles.read(dir + "/browser.json")).sources
            compare(Object.keys(kept).length, 500, how)
            compare(kept["project:p"] && kept["project:p"].tile_px, 384, how + ": the source shown is kept")
            verify(!("project:x000" in kept) && "project:x001" in kept, how + ": the first other key goes")
        }
        // A key a read list lacks goes before one of a list not read yet, whatever their order.
        const mixed = {"project:p": {filters: {}, sort: null, tile_px: 96}, "project:zzz": {filters: {}, sort: null, tile_px: 96}}
        for (let i = 0; i < 499; ++i)
            mixed["collection:c" + String(i).padStart(3, "0")] = {filters: {}, sort: null, tile_px: 256}
        const core = makeCore()
        const dir = TestFiles.newDir("bound-mixed")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, last_source: "project:p", sources: mixed})))
        const panel = makePanel(core, {stateDir: dir})
        tryVerify(() => open(core, "projects.list").length === 1, 2000)
        answer(core, open(core, "projects.list")[0], Shapes.projectsList(projectRows()))
        verify(panel.sources.projectsRead && !panel.sources.collectionsRead)
        panel.tilePx = 384
        panel.flushBrowserState()
        const kept = JSON.parse(TestFiles.read(dir + "/browser.json")).sources
        compare(Object.keys(kept).length, 500)
        verify(!("project:zzz" in kept), "the key the projects lack goes")
        verify("collection:c000" in kept, "not one of the collections, unread")
    }

    // L-1, L-2, L-3: values that aren't the shape are left out when restored; an entry keeps the
    // keys this build doesn't know; nothing is written when nothing changed.
    function test_kept_state_is_checked_and_written_only_when_changed() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("checked")
        const text = JSON.stringify({version: 1, last_source: "project:p", loupe: "speed", sources: {
            "project:p": {filters: {tags: ["sea"]}, sort: {field: "updated", dir: "desc"}, tile_px: 256, later: {x: 1}},
            "project:q": {filters: {status: {x: 1}, tags: ["sea", 3], rating_min: "4", notes: "yes", deprecated: "only",
                                    text: "crane", type: ["image"], label: "red"}, sort: null, tile_px: 96},
            "all": {filters: {rating_min: 3, notes: "open", deprecated: "maybe"}, sort: null, tile_px: 96}}})
        verify(TestFiles.write(dir + "/browser.json", text))
        const panel = makePanel(core, {stateDir: dir})
        compare([JSON.stringify(panel.filters), panel.sortIndex, panel.tilePx], ['{"tags":["sea"]}', 2, 256])
        ready(core, panel, plain("p", 3).concat(plain("q", 2)))
        // Nothing changed: nothing written (the file stays as it was, compact).
        panel.flushBrowserState()
        compare(TestFiles.read(dir + "/browser.json"), text, "not written")
        // Restored: only the values in their shape.
        panel.chooseSource("project:q")
        compare(panel.filters, {deprecated: "only", text: "crane", type: ["image"], label: ["red"]}, "only the right shapes")
        panel.chooseSource("all")
        compare(panel.filters, {rating_min: 3, notes: "open"})
        panel.chooseSource("project:p")
        panel.tilePx = 160
        panel.flushBrowserState()
        const k = JSON.parse(TestFiles.read(dir + "/browser.json"))
        compare(k.sources["project:p"].tile_px, 160)
        compare(k.sources["project:p"].later, {x: 1}, "an entry's unknown key is kept")
        compare(k.sources["project:q"].filters, {deprecated: "only", text: "crane", type: ["image"], label: ["red"]})
        compare(k.loupe, "speed")
        // Nothing changed since the last write: nothing written.
        verify(TestFiles.write(dir + "/browser.json", "{\"marker\": true}"))
        panel.flushBrowserState()
        compare(TestFiles.read(dir + "/browser.json"), "{\"marker\": true}", "not written again")
    }

    // The state is written when the panel hides and when it goes, a change not yet written.
    function test_kept_state_is_written_on_hide_and_destruction() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("flushes")
        const panel = makePanel(core, {stateDir: dir})
        ready(core, panel, plain("p", 3))
        const kept = () => {
            const t = TestFiles.read(dir + "/browser.json")
            return t ? JSON.parse(t).sources : {}
        }
        panel.tilePx = 256
        verify(!kept()["project:p"], "not written yet")
        panel.visible = false
        compare(kept()["project:p"].tile_px, 256, "written on hide")
        panel.visible = true
        panel.tilePx = 384
        verify(kept()["project:p"].tile_px === 256, "not written yet")
        panel.Window.window.destroy()
        tryVerify(() => kept()["project:p"].tile_px === 384, 2000, "written when it goes")
    }

    function test_save_search_stores_the_filters_as_rule() { // spec: APP-157, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const button = panel.sources.saveSearchButton
        panel.setFilters({status: ["approved", "draft"], text: "hero", rating_min: 3})
        const dialog = panel.sources.dialog
        clickRow(panel, panel.sources.saveSearchButton)
        tryVerify(() => dialog.opened, 2000, "the dialog opens")
        compare(dialog.title, "Save search")
        tryVerify(() => dialog.nameField.activeFocus, 2000, "the name has the keyboard")
        keyClick("H")
        keyClick("i")
        keyClick(Qt.Key_Return)
        const saves = () => open(core, "collection.save")
        tryVerify(() => saves().length === 1, 2000, "saved")
        compare(saves()[0].args, {name: "Hi", rule: {status: ["approved", "draft"], text: "hero", rating_min: 3, project: "p"}},
                "the project's scope is in the rule")
        answer(core, saves()[0], Shapes.collectionSaved(Shapes.savedSearch(s1, "Hi", {status: ["approved", "draft"]})))
        tryVerify(() => !dialog.visible, 2000, "closed")
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "the collections are read again")
        answerLists(core)
        // From All: the filters as they are.
        panel.chooseSource("all")
        panel.setFilters({tags: ["sea"]})
        verify(button.enabled)
        compare(button.Accessible.description, "")
        panel.sources.saveSearch()
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.text = "Sea"
        mouseClick(dialog.actionButton)
        tryVerify(() => saves().length === 1, 2000)
        compare(saves()[0].args, {name: "Sea", rule: {tags: ["sea"]}})
        answer(core, saves()[0], Shapes.collectionSaved(Shapes.savedSearch(s1, "Sea", {tags: ["sea"]})))
        tryVerify(() => !dialog.visible, 2000)
        answerLists(core)
        // Not from a collection, a saved search or the Inbox, and it says why.
        const why = "A search can be saved from a project or from All."
        for (const key of ["collection:" + Shapes.quickId, "collection:" + c1, "collection:" + s1, "inbox"]) {
            panel.chooseSource(key)
            verify(!button.enabled, key)
            compare(button.Accessible.description, why, key)
            panel.sources.saveSearch()
            verify(!dialog.visible, key + ": no dialog")
        }
        const tip = panel.sources.saveSearchTip
        verify(tip && !tip.visible)
        clickRow(panel, button)
        mouseMove(button)
        tryVerify(() => tip.visible, 2000, "the tooltip says why")
        compare(tip.text, why)
        panel.chooseSource("project:q")
        verify(button.enabled)
        tryVerify(() => !tip.visible, 2000, "no tooltip while it can be saved")
    }

    function test_collection_create_rename_delete() { // spec: APP-157, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 3)
        ready(core, panel, all)
        const sources = panel.sources
        const dialog = sources.dialog
        // Create.
        clickRow(panel, sources.newCollectionButton)
        tryVerify(() => dialog.opened, 2000)
        compare(dialog.title, "New collection")
        compare(dialog.actionButton.text, "Create")
        dialog.nameField.text = "Boats"
        mouseClick(dialog.actionButton)
        tryVerify(() => open(core, "collection.save").length === 1, 2000)
        compare(open(core, "collection.save")[0].args, {name: "Boats", refs: []})
        const boats = "11111111-2222-4333-8444-777777777777"
        answer(core, open(core, "collection.save")[0], Shapes.collectionSaved(Shapes.collection(boats, "Boats")))
        tryVerify(() => !dialog.visible, 2000)
        answerLists(core, {collections: collectionRows().concat([Shapes.collection(boats, "Boats")])})
        const row = sourceRow(panel, "collection:" + boats)
        clickRow(panel, row)
        compare(panel.source, "collection:" + boats)
        tryVerify(() => { answerQueries(core, []); return lastQuery(core).collection === boats }, 2000, "the collection is listed")
        // Rename: the current row's name, selected.
        verify(sources.renameButton.enabled && sources.deleteButton.enabled)
        clickRow(panel, sources.renameButton)
        tryVerify(() => dialog.opened, 2000)
        compare(dialog.title, "Rename “Boats”")
        compare(dialog.nameField.selectedText, "Boats")
        dialog.nameField.text = "Ships"
        mouseClick(dialog.actionButton)
        tryVerify(() => open(core, "collection.save").length === 1, 2000)
        compare(open(core, "collection.save")[0].args, {id: boats, name: "Ships"})
        answer(core, open(core, "collection.save")[0], Shapes.collectionSaved(Shapes.collection(boats, "Ships")))
        tryVerify(() => !dialog.visible, 2000)
        answerLists(core, {collections: collectionRows().concat([Shapes.collection(boats, "Ships")])})
        tryVerify(() => find(sourceRow(panel, "collection:" + boats), "sourceName").text === "Ships", 2000, "renamed")
        // Delete: the Recently deleted line, and the source falls back.
        clickRow(panel, sources.deleteButton)
        tryVerify(() => open(core, "collection.delete").length === 1, 2000)
        compare(open(core, "collection.delete")[0].args, {id: boats})
        answer(core, open(core, "collection.delete")[0], Shapes.collectionDeleted("tr_boats"))
        tryVerify(() => sources.recentLine.visible, 2000, "the Recently deleted line")
        compare(find(sources.recentLine, "recentlyDeletedText").text, "Recently deleted: “Ships”")
        core.emit("workspace", "event", Shapes.collectionEvent(boats, {id: boats, name: "Ships", kind: "collection", refs: []}))
        answerLists(core)
        tryVerify(() => panel.source === "project:p", 2000, "back to the session's project")
        compare(panel.sourceNotice, "“Ships” is no longer there, so “Pier” is shown.")
        verify(panel.sourceNoticeLine.visible)
        // The quick collection is neither renamed nor deleted here.
        clickRow(panel, sourceRow(panel, "collection:" + Shapes.quickId))
        compare(panel.source, "collection:" + Shapes.quickId)
        compare(panel.sourceNotice, "", "the notice goes with another choice")
        verify(!sources.renameButton.enabled && !sources.deleteButton.enabled, "the quick collection")
        sources.renameShown()
        sources.deleteShown()
        verify(!dialog.visible)
        compare(open(core, "collection.delete").length, 0)
    }

    // M-1: Rename and Delete act on the source shown, never on the keyboard's row, and say which.
    function test_rename_and_delete_act_on_the_source_shown() { // spec: APP-156, APP-157, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const sources = panel.sources
        const view = sources.view
        verify(!sources.renameButton.enabled && !sources.deleteButton.enabled, "a project is shown")
        compare([sources.renameButton.text, sources.deleteButton.text], ["Rename", "Delete"])
        // (1) The keyboard on "Approved heroes" without choosing it: nothing to delete.
        view.forceActiveFocus(Qt.TabFocusReason)
        compare(sources.currentRow.key, "project:p")
        while (sources.currentRow.key !== "collection:" + s1)
            keyClick(Qt.Key_Down)
        compare(panel.source, "project:p")
        verify(!sources.deleteButton.enabled, "Delete stays off while Pier is shown")
        sources.deleteShown()
        compare(open(core, "collection.delete").length, 0, "nothing deleted")
        // Chosen: it is the one named and acted on, wherever the keyboard goes next.
        keyClick(Qt.Key_Return)
        compare(panel.source, "collection:" + s1)
        verify(sources.renameButton.enabled && sources.deleteButton.enabled)
        compare(sources.renameButton.Accessible.name, "Rename saved search Approved heroes")
        compare(sources.deleteButton.Accessible.name, "Delete saved search Approved heroes")
        keyClick(Qt.Key_Up)
        compare(sources.currentRow.key, "collection:" + c1)
        clickRow(panel, sources.deleteButton)
        tryVerify(() => open(core, "collection.delete").length === 1, 2000)
        compare(open(core, "collection.delete")[0].args, {id: s1}, "the source shown")
        // After the delete, the keyboard is on the source list's row of the source shown.
        answer(core, open(core, "collection.delete")[0], Shapes.collectionDeleted("tr_s1"))
        verify(view.activeFocus, "the source list has the keyboard")
        answerLists(core, {collections: [Shapes.quickCollection(), Shapes.collection(c1, "Moodboard")]})
        tryVerify(() => panel.source === "project:p", 2000, "back to the session's project")
        verify(view.activeFocus)
        compare(sources.currentRow.key, "project:p", "on the row of the source now shown")
        // (2) Moodboard chosen, then a switch from elsewhere: the current row follows the source.
        clickRow(panel, sourceRow(panel, "collection:" + c1))
        compare(sources.renameButton.Accessible.name, "Rename collection Moodboard")
        compare(sources.deleteButton.Accessible.name, "Delete collection Moodboard")
        panel.setFilter({field: "status", value: "approved", source: "project:p"}, false)
        compare(panel.source, "project:p")
        compare(sources.currentRow.key, "project:p", "the current row moves to the source shown")
        verify(!sources.renameButton.enabled && !sources.deleteButton.enabled, "nothing to rename or delete")
        compare([sources.renameButton.Accessible.name, sources.deleteButton.Accessible.name], ["Rename", "Delete"])
        sources.deleteShown()
        sources.renameShown()
        compare(open(core, "collection.delete").length, 0, "Moodboard isn't deleted")
        verify(!sources.dialog.visible)
    }

    function test_name_taken_text() { // spec: APP-157, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const dialog = panel.sources.dialog
        clickRow(panel, panel.sources.newCollectionButton)
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.text = "Moodboard"
        mouseClick(dialog.actionButton)
        tryVerify(() => open(core, "collection.save").length === 1, 2000)
        answer(core, open(core, "collection.save")[0], Shapes.nameTaken("Moodboard"))
        tryVerify(() => dialog.errorText.visible, 2000, "the refusal is said")
        compare(dialog.errorText.text, "A saved search or collection is already called Moodboard.", "the panel's words (refusalText)")
        verify(dialog.visible, "the dialog stays open")
        compare(dialog.nameField.selectedText, "Moodboard", "with the name selected")
        verify(dialog.nameField.activeFocus)
        // Typing clears it; an empty name is refused here.
        dialog.nameField.selectAll()
        keyClick(Qt.Key_Backspace)
        compare(dialog.error, "")
        mouseClick(dialog.actionButton)
        compare(dialog.errorText.text, "Give it a name.")
        compare(open(core, "collection.save").length, 0, "nothing sent")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000, "Escape closes it")
    }

    function test_recently_deleted_restores_a_replaced_list() { // spec: APP-157, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const sources = panel.sources
        verify(!sources.recentLine.visible, "nothing deleted yet")
        // A save elsewhere replaced Moodboard's list.
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: ["p/p_000"]}, "tr_1"))
        tryVerify(() => sources.recentLine.visible, 2000)
        compare(find(sources.recentLine, "recentlyDeletedText").text, "Recently deleted: the earlier list of “Moodboard”")
        compare(sources.restoreButton.Accessible.name, "Restore the earlier list of “Moodboard”")
        answerLists(core)
        // Restore: trash.restore {entry_id}; the line goes when it succeeds.
        clickRow(panel, sources.restoreButton)
        tryVerify(() => open(core, "trash.restore").length === 1, 2000)
        compare(open(core, "trash.restore")[0].args, {entry_id: "tr_1"})
        answer(core, open(core, "trash.restore")[0], Shapes.trashRestored())
        tryVerify(() => !sources.recentLine.visible, 2000, "gone once restored")
        // A refusal is said, and the line stays (pipeline/collections.rs restore).
        const taken = "Another saved search or collection has this name already, so this one wasn't restored; rename that "
                    + "one first (collection.save {id: " + s1 + ", name}), then restore again."
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: []}, "tr_2"))
        tryVerify(() => sources.recentLine.visible, 2000)
        clickRow(panel, sources.restoreButton)
        tryVerify(() => open(core, "trash.restore").length === 1, 2000)
        answer(core, open(core, "trash.restore")[0], Shapes.refusal("trash.restore_conflict", taken))
        tryVerify(() => sources.message !== "", 2000)
        compare(sources.message, "“Moodboard” wasn't brought back: " + taken)
        verify(sources.recentLine.visible)
        // Another entry takes its place: the latest only.
        answerLists(core)
        clickRow(panel, sourceRow(panel, "collection:" + s1))
        clickRow(panel, sources.deleteButton)
        tryVerify(() => open(core, "collection.delete").length === 1, 2000)
        answer(core, open(core, "collection.delete")[0], Shapes.collectionDeleted("tr_3"))
        tryVerify(() => find(sources.recentLine, "recentlyDeletedText").text === "Recently deleted: “Approved heroes”", 2000)
        clickRow(panel, sources.restoreButton)
        tryVerify(() => open(core, "trash.restore").length === 1, 2000)
        compare(open(core, "trash.restore")[0].args, {entry_id: "tr_3"})
        answer(core, open(core, "trash.restore")[0], Shapes.trashRestored())
        tryVerify(() => !sources.recentLine.visible, 2000)
        // This panel's own save that replaced a list: its answer's replaced_entry_id.
        answerLists(core)
        panel.chooseSource("project:p")
        const dialog = sources.dialog
        sources.saveSearch()
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.text = "Approved heroes"
        mouseClick(dialog.actionButton)
        tryVerify(() => open(core, "collection.save").length === 1, 2000)
        answer(core, open(core, "collection.save")[0],
               Shapes.collectionSaved(Shapes.savedSearch(s1, "Approved heroes", {project: "p"}), "tr_4"))
        tryVerify(() => sources.recentLine.visible, 2000, "its own replaced list")
        compare(find(sources.recentLine, "recentlyDeletedText").text, "Recently deleted: the earlier list of “Approved heroes”")
        clickRow(panel, sources.restoreButton)
        tryVerify(() => open(core, "trash.restore").length === 1, 2000)
        compare(open(core, "trash.restore")[0].args, {entry_id: "tr_4"})
    }

    // PDF-R23: while an entry's restore is out one click has sent the one restore; after the
    // slow-call wait the line says so, and "Hide" hides that line only. A restore that ends late is
    // taken as any other: a swap leaves the list it replaced (one saved meanwhile) as the recently
    // deleted entry, so nothing saved meanwhile is lost.
    function test_a_slow_restore_is_sent_once_and_can_be_hidden() { // spec: APP-157, CORE-155, APP-034
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const sources = panel.sources
        sources.slowWaitMs = 2000
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: ["p/p_000"]}, "tr_1"))
        tryVerify(() => sources.recentLine.visible, 2000)
        answerLists(core)
        clickRow(panel, sources.restoreButton)
        // Before anything runs the event loop: the timer can't have fired.
        verify(!sources.restoreSlowLine.visible, "no line before the slow-call wait")
        tryVerify(() => open(core, "trash.restore").length === 1, 2000)
        const r = open(core, "trash.restore")[0]
        verify(!sources.restoreButton.enabled, "off while its restore is out")
        sources.restoreRecent()
        mouseClick(sources.restoreButton)
        compare(core.calls.filter(c => c.name === "trash.restore").length, 1, "a second click sends nothing")
        tryVerify(() => sources.restoreSlowLine.visible, 5000)
        compare(sources.restoreSlowLine.text, "This is taking longer than usual.")
        compare(sources.restoreSlowLine.button.text, "Hide")
        clickRow(panel, sources.restoreSlowLine.button)
        tryVerify(() => !sources.restoreSlowLine.visible, 2000, "hidden")
        verify(!sources.restoreButton.enabled, "the restore is still out")
        compare(core.cancelled.indexOf(r.id), -1, "and goes on")
        compare(core.calls.filter(c => c.name === "trash.restore").length, 1)

        // Moodboard was saved again meanwhile; the restore then ends, swapping the lists.
        answer(core, r, Shapes.trashRestored())
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: ["p/p_000"]}, "tr_2"))
        tryVerify(() => sources.recentlyDeleted !== null && sources.recentlyDeleted.entryId === "tr_2", 2000)
        compare(find(sources.recentLine, "recentlyDeletedText").text, "Recently deleted: the earlier list of “Moodboard”")
        verify(sources.restoreButton.enabled, "the list saved meanwhile can be brought back")
        verify(!sources.restoreSlowLine.visible)
    }

    // PDF-R23: a restore whose connection was lost may have gone through, so
    // it isn't said to have failed: the line says it may or may not be back. A list a save
    // replaced says where to look, until that source is shown or the line's entry changes. A
    // deleted list is read back by its id: listed, it is back; not listed once the core restarted,
    // it wasn't brought back; not listed by the same core, the words stay.
    function test_a_restore_that_lost_its_connection_may_be_back() { // spec: APP-157, CORE-155, APP-034
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const sources = panel.sources
        // The earlier list was called "Old board"; the row that holds its id now, "Moodboard".
        const lostReplaced = "The earlier list of “Old board” may or may not be back: the connection was lost before "
                             + "the answer came. Open “Moodboard” under Collections to see which list it holds."
        const loseRestore = () => {
            clickRow(panel, sources.restoreButton)
            tryVerify(() => open(core, "trash.restore").length === 1, 2000)
            core.applyState({connection: "reconnecting"})
            answer(core, open(core, "trash.restore")[0], {status: "error", error: Shapes.unreachable("closed")})
            tryVerify(() => sources.message !== "", 2000)
        }
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Old board", kind: "collection", refs: ["p/p_000"]}, "tr_1"))
        tryVerify(() => sources.recentLine.visible, 2000)
        answerLists(core)
        // A replaced list: where to look, until it is shown.
        loseRestore()
        compare(sources.message, lostReplaced)
        verify(sources.recentLine.visible)
        core.applyState({connection: "ready"})
        answerLists(core)
        compare(sources.message, lostReplaced, "not read back")
        clickRow(panel, sourceRow(panel, "collection:" + c1))
        tryCompare(sources, "message", "", 2000, "gone once that source is shown")
        // ...also when it is shown already: chosen again.
        compare(sources.chosen, "collection:" + c1)
        loseRestore()
        compare(sources.message, lostReplaced)
        core.applyState({connection: "ready"})
        clickRow(panel, sourceRow(panel, "collection:" + c1))
        tryCompare(sources, "message", "", 2000, "gone once the source shown is chosen again")
        // ...or until the line's entry changes.
        clickRow(panel, sourceRow(panel, "all"))
        loseRestore()
        compare(sources.message, lostReplaced)
        core.applyState({connection: "ready"})
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: ["p/p_001"]}, "tr_2"))
        tryVerify(() => sources.recentlyDeleted.entryId === "tr_2", 2000)
        compare(sources.message, "", "gone once the line's entry changes")
        answerLists(core)

        // A deleted list.
        const without = collectionRows().filter(c => c.id !== s1)
        clickRow(panel, sourceRow(panel, "collection:" + s1))
        clickRow(panel, sources.deleteButton)
        tryVerify(() => open(core, "collection.delete").length === 1, 2000)
        answer(core, open(core, "collection.delete")[0], Shapes.collectionDeleted("tr_3"))
        tryVerify(() => find(sources.recentLine, "recentlyDeletedText").text === "Recently deleted: “Approved heroes”", 2000)
        answerLists(core, {collections: without})
        const lostDeleted = "“Approved heroes” may or may not be back: the connection was lost before the answer came. "
                            + "The sources list will show it if it is."
        // Not back: the same core doesn't list it (it may still be at it), then a restarted one doesn't.
        loseRestore()
        compare(sources.message, lostDeleted)
        core.applyState({connection: "ready"})
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "read again at the ready")
        answerLists(core, {collections: without})
        compare(sources.message, lostDeleted, "the same core may still be at it")
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready", coreInstance: "c_0000000000000002"})
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "read again at the restart")
        answerLists(core, {collections: without})
        tryCompare(sources, "message", "“Approved heroes” wasn't brought back.")
        verify(sources.recentLine.visible, "it can be restored again")
        // Back, said by the core's own event: the restore's `collection` event reads the
        // collections again, and they list its id.
        loseRestore()
        compare(sources.message, lostDeleted)
        core.applyState({connection: "ready"})
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "read again at the ready")
        answerLists(core, {collections: without})
        compare(sources.message, lostDeleted, "not yet")
        core.emit("workspace", "event", Shapes.collectionEvent(s1))
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "read again on the event")
        answerLists(core)
        tryCompare(sources, "message", "“Approved heroes” is back.")
        verify(!sources.recentLine.visible, "its line goes, as after a success")
        const deleteAgain = entry => {
            clickRow(panel, sourceRow(panel, "collection:" + s1))
            clickRow(panel, sources.deleteButton)
            tryVerify(() => open(core, "collection.delete").length === 1, 2000)
            answer(core, open(core, "collection.delete")[0], Shapes.collectionDeleted(entry))
            tryVerify(() => sources.recentLine.visible, 2000)
            answerLists(core, {collections: without})
        }
        // Back, found by the read at the ready.
        deleteAgain("tr_4")
        loseRestore()
        core.applyState({connection: "ready"})
        tryVerify(() => open(core, "collections.list").length === 1, 2000, "read again at the ready")
        answerLists(core)
        tryCompare(sources, "message", "“Approved heroes” is back.")

        // Nothing was sent: it wasn't brought back.
        clickRow(panel, sourceRow(panel, "collection:" + s1))
        clickRow(panel, sources.deleteButton)
        tryVerify(() => open(core, "collection.delete").length === 1, 2000)
        answer(core, open(core, "collection.delete")[0], Shapes.collectionDeleted("tr_5"))
        tryVerify(() => sources.recentLine.visible, 2000)
        answerLists(core, {collections: without})
        clickRow(panel, sources.restoreButton)
        tryVerify(() => open(core, "trash.restore").length === 1, 2000)
        answer(core, open(core, "trash.restore")[0], {status: "error", error: Shapes.unreachable("notConnected")})
        tryCompare(sources, "message", "“Approved heroes” wasn't brought back: The core isn't connected, so nothing was sent. "
                                       + "Try again once it is.")
    }

    function test_chips_remove_filters() { // spec: APP-157, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 3)
        ready(core, panel, all)
        panel.setFilters({status: ["approved", "draft"], tags: ["sea"], notes: "open", deprecated: "show", text: "x"})
        const chip = name => find(panel.chips, name)
        tryVerify(() => chip("filterChip_status_1") !== null, 2000)
        compare(chip("filterChip_status_0").text, "Status: Approved")
        compare(chip("filterChip_status_0").Accessible.role, Accessible.Button)
        compare(chip("filterChip_status_0").Accessible.name, "Remove filter: Status Approved")
        compare(chip("filterChip_status_1").Accessible.name, "Remove filter: Status draft")
        compare(chip("filterChip_tags_0").Accessible.name, "Remove filter: Tag sea")
        compare(chip("filterChip_notes_0").text, "Has open notes")
        compare(chip("filterChip_deprecated_0").text, "Show deprecated")
        verify(!chip("filterChip_text_0"), "the search is the field's, not a chip")
        // A click removes one value.
        waitForItemPolished(panel.chips)
        mouseClick(chip("filterChip_status_0"))
        compare(panel.filters.status, ["draft"])
        // Delete on the last one removes the argument.
        tryVerify(() => chip("filterChip_status_0") && chip("filterChip_status_0").text === "Status: draft", 2000)
        chip("filterChip_status_0").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Delete)
        verify(panel.filters.status === undefined, "the argument goes with its last value")
        chip("filterChip_notes_0").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(panel.filters.notes === undefined)
        tryVerify(() => {
            answerQueries(core, all)
            const q = lastQuery(core)
            return q.status === undefined && q.notes === undefined && JSON.stringify(q.tags) === '["sea"]' && q.text === "x"
        }, 2000, "read without them")
        compare(panel.chips.chips.map(c => c.field).sort(), ["deprecated", "tags"], "tags and deprecated left")
    }

    function test_set_filter_switches_the_source() { // spec: APP-111, APP-157, P4c-R15
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 3).concat(plain("q", 2))
        ready(core, panel, all)
        panel.setFilter({field: "project", value: "q"}, false)
        compare(panel.source, "project:q")
        panel.setFilters({tags: ["sea"]})
        // A filter naming no source: on the source shown, whatever the field.
        panel.setFilter({field: "status", value: "draft"}, false)
        compare(panel.source, "project:q", "the source shown stays")
        compare(panel.filters, {tags: ["sea"], status: "draft"})
        // Home's status link names its project's source: that source first, then its status.
        panel.setFilter({field: "status", value: "approved", source: "project:p"}, true)
        compare(panel.source, "project:p")
        compare(panel.filters, {status: "approved"})
        verify(panel.grid.activeFocus, "with focus")
        tryVerify(() => {
            answerQueries(core, all)
            const q = lastQuery(core)
            return q.project === "p" && q.status === "approved"
        }, 2000, "p's approved")
        // A filter naming its source.
        panel.setFilter({field: "type", value: "image", source: "all"}, false)
        compare(panel.source, "all")
        compare(panel.filters, {type: "image"})
        // The top bar's project: followed while its source is shown, not otherwise.
        core.project = "q"
        compare(panel.source, "all", "all stays")
        panel.chooseSource("project:q")
        core.project = "p"
        compare(panel.source, "project:p", "follows the switcher from q's source")
    }

    function test_the_inbox_row() { // spec: APP-157, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const entries = []
        for (let i = 0; i < 500; ++i)
            entries.push(Shapes.inboxEntry("imp_" + i, "f" + i + ".png"))
        ready(core, panel, plain("p", 3), null, {inbox: entries.slice(0, 3)})
        const inbox = sourceRow(panel, "inbox")
        compare(find(inbox, "sourceCount").text, "3")
        compare(inbox.Accessible.name, "Inbox, 3 new")
        verify(open(core, "inbox.list").length === 0)
        compare(core.calls.filter(c => c.name === "inbox.list")[0].args, {state: "new", limit: 500})
        // An Inbox event reads the count again: past 500, "500+".
        // inbox/watch.rs: a new entry is `{kind: "new", import_id}`.
        // At most once a second, however many come.
        const counted = () => core.calls.filter(c => c.name === "inbox.list" && c.args.limit === 500).length
        const before = counted()
        for (let i = 0; i < 3; ++i)
            core.emit("inbox", "event", {kind: "new", import_id: "imp_new" + i})
        compare(counted(), before, "not at each event")
        tryVerify(() => open(core, "inbox.list").length === 1, 2000, "read again")
        answerLists(core, {inbox: entries, inboxMore: true})
        tryVerify(() => find(inbox, "sourceCount").text === "500+", 2000)
        wait(1200)
        compare(counted(), before + 1, "once for the three")
        // Chosen: the Inbox's new items, no facets.
        clickRow(panel, inbox)
        compare(panel.source, "inbox")
        compare(panel.filters, {state: "new"})
        verify(!panel.facets.visible)
        const pages = () => open(core, "inbox.list").filter(c => c.args.limit !== 500)
        tryVerify(() => pages().length === 1, 2000, "the Inbox is listed")
        compare(pages()[0].args.state, "new")
        verify(panel.chips.chips.length === 0, "its state isn't a chip")
    }

    function test_reads_follow_the_cores_events() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        answerLists(core)
        const asked = name => core.calls.filter(c => c.name === name).length
        const counts = () => [asked("projects.list"), asked("collections.list"), asked("inbox.list")]
        // No polling.
        let before = counts()
        wait(1500)
        compare(counts(), before, "nothing read on a timer")
        // A collection changed: the collections.
        core.emit("workspace", "event", Shapes.collectionEvent(c1))
        compare(counts(), [before[0], before[1] + 1, before[2]])
        answerLists(core)
        // A rescan: the projects and the collections.
        before = counts()
        core.emit("workspace", "event", {kind: "rescan"})
        compare(counts(), [before[0] + 1, before[1] + 1, before[2]])
        answerLists(core)
        // An asset of a project the list doesn't hold: the projects, within a second, once.
        before = counts()
        core.emit("workspace", "event", {kind: "asset_changed", project: "new_one", asset_id: "x", change: "created"})
        core.emit("workspace", "event", {kind: "asset_changed", project: "new_one", asset_id: "y", change: "created"})
        core.emit("workspace", "event", {kind: "asset_changed", project: "p", asset_id: "p_000", change: "updated"})
        tryVerify(() => asked("projects.list") === before[0] + 1, 2000, "the projects once")
        answerLists(core, {projects: projectRows().concat([{project: "new_one", name: "New one", status: "active", assets: 2}])})
        sourceRow(panel, "project:new_one")
        // resync_required: everything.
        before = counts()
        core.emit("workspace", "resync_required", null)
        tryVerify(() => counts()[0] === before[0] + 1 && counts()[1] === before[1] + 1 && counts()[2] === before[2] + 1, 2000,
                  "everything: " + counts())
        answerLists(core)
        // One read per list at a time: a second wanted meanwhile follows the first.
        before = counts()
        core.emit("workspace", "event", Shapes.collectionEvent(c1))
        core.emit("workspace", "event", Shapes.collectionEvent(c1))
        compare(counts()[1], before[1] + 1, "one out")
        answerLists(core)
        compare(counts()[1], before[1] + 2, "then the one wanted")
        answerLists(core)
    }

    // A list asked in the workspace before the last change, answered after it, is dropped.
    function test_a_list_of_the_previous_workspace_is_dropped() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const panel = makePanel(core)
        const sources = panel.sources
        tryVerify(() => open(core, "projects.list").length === 1, 2000)
        const old = open(core, "projects.list")[0]
        core.workspace = {id: "ws2", path: "D:/art/reef"}
        answer(core, old, Shapes.projectsList(projectRows()))
        verify(!sources.projectsRead, "the old workspace's projects aren't taken")
        compare(sources.projects, [])
        tryVerify(() => open(core, "projects.list").length === 1, 2000, "this workspace's are asked")
        answerLists(core, {projects: [{project: "r", name: "Reef", status: "active", assets: 0}]})
        verify(sources.projectsRead)
        compare(sources.projects.map(p => p.project), ["r"])
    }

    // M-3: a list whose read failed can be read again from its message.
    // ARCH-025: a list tool's page ends by bytes too. The projects and the collections are read to
    // their last page, each row once, before the list counts as read; a later page that fails keeps
    // the rows read so far, with the line that says which list failed.
    function test_the_lists_are_read_to_their_last_page() { // spec: ARCH-025, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        const sources = panel.sources
        const paged = (rows, key, cursor) => {
            const out = Shapes.tool({[key]: rows})
            out.structured.next_cursor = cursor
            return out
        }
        tryVerify(() => open(core, "projects.list").length === 1 && open(core, "collections.list").length === 1, 2000)
        const rows = projectRows(), cols = collectionRows()
        answer(core, open(core, "projects.list")[0], paged([rows[0]], "projects", "1"))
        answer(core, open(core, "collections.list")[0], paged(cols.slice(0, 2), "collections", "2"))
        verify(!sources.projectsRead && !sources.collectionsRead, "not before the last page")
        tryVerify(() => open(core, "projects.list").length === 1, 2000, "the next page")
        compare(open(core, "projects.list")[0].args, {cursor: "1"})
        compare(open(core, "collections.list")[0].args, {cursor: "2"})
        answer(core, open(core, "projects.list")[0], Shapes.projectsList(rows))
        answer(core, open(core, "collections.list")[0], Shapes.collectionsList(cols.slice(1)))
        answerLists(core)
        tryVerify(() => sources.projectsRead && sources.collectionsRead, 2000)
        compare(sources.projects.map(p => p.project), ["p", "q"], "each once")
        compare(sources.collections.map(c => c.id), cols.map(c => c.id))

        // Read again, and the next page fails: the rows read stay, with the words.
        sources.reread("projects")
        tryVerify(() => open(core, "projects.list").length === 1, 2000)
        answer(core, open(core, "projects.list")[0], paged([rows[1]], "projects", "1"))
        tryVerify(() => open(core, "projects.list").length === 1, 2000)
        answer(core, open(core, "projects.list")[0], Shapes.refusal("store.io", "The disk is busy."))
        const readLine = find(sources, "sourceReadMessage")
        tryVerify(() => readLine.visible, 2000)
        compare(readLine.text, "The projects couldn't be read: The disk is busy.")
        compare(sources.projects.map(p => p.project), ["q"], "the rows read so far")
        verify(sources.tryAgainButton.visible)
    }

    // ARCH-025's backstop: rows too large to list come as stubs of their ids. A project or a
    // collection is listed by its name (a project's slug) with "(too large to list)", the quick
    // collection still as the quick one; an asset's tile says "too large to list" in place of a
    // status it doesn't have, and `asset.get` reads it whole, which then replaces it.
    function test_stub_rows_are_named_and_an_asset_is_read_whole() { // spec: ARCH-025, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        const quick = Shapes.quickCollection()
        const lists = {projects: [{project: "p", row_cut: true}, projectRows()[1]],
                       collections: [{id: quick.id, name: quick.name, kind: "collection", builtin: "quick", row_cut: true},
                                     {id: c1, name: "Moodboard", kind: "collection", row_cut: true}]}
        const big = {ref: ws + "p/big", project: "p", asset_id: "big", row_cut: true}
        ready(core, panel, [Shapes.assetSummary("p", "a1"), big], null, lists)
        const rows = panel.sources.rows
        compare(rows.find(r => r.key === "project:p").name, "p (too large to list)")
        compare(rows.find(r => r.key === "project:q").name, "Quay")
        const q = rows.find(r => r.key === "collection:" + quick.id)
        compare(q.kind, "quick")
        compare(q.name, "Quick collection (too large to list)")
        compare(rows.find(r => r.key === "collection:" + c1).name, "Moodboard (too large to list)")

        tryVerify(() => find(panel, "rowCutBadge") !== null, 2000, "the stub's tile")
        compare(find(panel, "rowCutBadge").text, "too large to list")
        const gets = () => open(core, "asset.get").filter(c => c.args.asset_id === "big")
        tryVerify(() => gets().length === 1, 2000, "the stub is read whole")
        compare(gets()[0].args, {project: "p", asset_id: "big"})
        answer(core, gets()[0], Shapes.tool(Shapes.assetSummary("p", "big")))
        tryVerify(() => find(panel, "rowCutBadge") === null, 2000, "the whole row replaces it")
    }

    function test_a_failed_list_can_be_tried_again() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const panel = makePanel(core)
        const sources = panel.sources
        tryVerify(() => open(core, "projects.list").length === 1, 2000, "the projects are asked")
        answer(core, open(core, "projects.list")[0], Shapes.refusal("store.io", "The disk is busy."))
        answerLists(core)
        const readLine = find(sources, "sourceReadMessage")
        verify(readLine && readLine.visible, "the line says which list failed")
        compare(readLine.text, "The projects couldn't be read: The disk is busy.")
        verify(!sources.projectsRead)
        const again = sources.tryAgainButton
        verify(again.visible, "Try again is offered")
        compare([again.text, LilShim.accessibleOf(again).role], ["Try again", Accessible.Button])
        const asked = () => core.calls.filter(c => c.name === "projects.list").length
        compare(asked(), 1)
        clickRow(panel, again)
        compare(asked(), 2, "one new call")
        compare(core.calls.filter(c => c.name === "collections.list").length, 1, "only the list that failed")
        answerLists(core)
        verify(sources.projectsRead)
        compare(find(sourceRow(panel, "project:q"), "sourceName").text, "Quay")
        verify(!readLine.visible, "the line goes once it is read")
        verify(!again.visible)
    }

    // L-C, N-A: the keyboard leaves "Try again" for the list when the read succeeds; while it
    // shows, the line saying which list failed shows with it, whatever else is said.
    function test_try_again_keeps_its_line_and_gives_the_keyboard_back() { // spec: APP-156, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        const sources = panel.sources
        tryVerify(() => open(core, "projects.list").length === 1, 2000)
        answer(core, open(core, "projects.list")[0], Shapes.refusal("store.io", "The disk is busy."))
        answerLists(core)
        const again = sources.tryAgainButton
        const readLine = find(sources, "sourceReadMessage")
        verify(again.visible && readLine && readLine.visible)
        // Another message (a new collection saved) leaves the line in place.
        const dialog = sources.dialog
        clickRow(panel, sources.newCollectionButton)
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.text = "Boats"
        mouseClick(dialog.actionButton)
        tryVerify(() => open(core, "collection.save").length === 1, 2000)
        answer(core, open(core, "collection.save")[0],
               Shapes.collectionSaved(Shapes.collection("11111111-2222-4333-8444-777777777777", "Boats")))
        tryVerify(() => !dialog.visible, 2000)
        verify(again.visible, "Try again still shows")
        verify(readLine.visible, "and so does the line saying what failed")
        compare(readLine.text, "The projects couldn't be read: The disk is busy.")
        answerLists(core)
        // Space on Try again; the read succeeds: the keyboard goes to the list.
        again.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => open(core, "projects.list").length === 1, 2000)
        answerLists(core)
        verify(!again.visible)
        verify(sources.view.activeFocus, "the source list has the keyboard")
        keyClick(Qt.Key_Tab)
        verify(sources.newCollectionButton.activeFocus, "Tab goes on from the list")
    }

    // L-A, L-D: a collections read that fails, or whose answer holds no list, keeps the deletes
    // it was to see for the next read that lands.
    function test_a_failed_collections_read_keeps_the_deletes_to_see() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("named-kept")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, last_source: "project:p", sources: {
            ["collection:" + c1]: {filters: {tags: ["sea"]}, sort: null, tile_px: 256}}})))
        const panel = makePanel(core, {stateDir: dir})
        ready(core, panel, plain("p", 3))
        const sources = panel.sources
        const kept = () => JSON.parse(TestFiles.read(dir + "/browser.json")).sources
        const withoutC1 = [Shapes.quickCollection(), Shapes.savedSearch(s1, "Approved heroes", {status: ["approved"]})]
        // L-D: an answer with no list deletes nothing and counts as a failure.
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: []}))
        tryVerify(() => open(core, "collections.list").length === 1, 2000)
        answer(core, open(core, "collections.list")[0], Shapes.tool({}))
        panel.tilePx = 384
        panel.flushBrowserState()
        verify(("collection:" + c1) in kept(), "nothing deleted on an answer with no list")
        verify(sources.readFailed && sources.tryAgainButton.visible, "the failure shows")
        compare(find(sources, "sourceReadMessage").text, "The collections couldn't be read: the core's answer held no list.")
        // L-A: the read after it fails too; Try again's read, without c1, sees the delete.
        clickRow(panel, sources.tryAgainButton)
        tryVerify(() => open(core, "collections.list").length === 1, 2000)
        answer(core, open(core, "collections.list")[0], Shapes.refusal("store.io", "The disk is busy."))
        verify(sources.tryAgainButton.visible)
        clickRow(panel, sources.tryAgainButton)
        tryVerify(() => open(core, "collections.list").length === 1, 2000)
        answerLists(core, {collections: withoutC1})
        panel.flushBrowserState()
        verify(!(("collection:" + c1) in kept()), "the delete is seen by the read that lands")
    }

    function test_a_gone_last_source_falls_back_and_says_so() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("gone-last")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, last_source: "collection:" + c1})))
        const panel = makePanel(core, {stateDir: dir})
        compare(panel.source, "collection:" + c1, "the last source, until the lists say otherwise")
        ready(core, panel, plain("p", 3), null, {collections: [Shapes.quickCollection()]})
        tryVerify(() => panel.source === "project:p", 2000)
        compare(panel.sourceNotice, "The source shown is no longer there, so “Pier” is shown.")
        // A last source that exists is kept.
        const core2 = makeCore()
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, last_source: "all"})))
        const panel2 = makePanel(core2, {stateDir: dir})
        ready(core2, panel2, plain("p", 3))
        compare(panel2.source, "all")
        compare(panel2.sourceNotice, "")
        // A source chosen by key that the lists don't hold: checked at once.
        panel2.setFilter({field: "project", value: "nope"}, false)
        compare(panel2.source, "project:p", "back to the session's project")
        compare(panel2.sourceNotice, "The source shown is no longer there, so “Pier” is shown.")
    }

    // H-1: a link that comes before the first show (the shell calls setFilter at once, and the
    // panel is shown 50 ms later) wins over browser.json's last source; the chosen source's kept
    // state is restored first and the link's filter put on top.
    function test_a_link_before_the_first_show_wins() { // spec: APP-111, APP-157, P4c-R15, P4c-R18
        const all = plain("p", 3)
        const dir = TestFiles.newDir("link-first")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, last_source: "all"})))
        const core = makeCore()
        const panel = makePanel(core, {stateDir: dir, shownAtStart: false})
        panel.setFilter({field: "status", value: "approved", source: "project:p"}, false)
        panel.shown = true
        ready(core, panel, all)
        compare(panel.source, "project:p", "the link's source, not the last one")
        compare(panel.filters, {status: "approved"})
        tryVerify(() => {
            answerQueries(core, all)
            const q = lastQuery(core)
            return q && q.project === "p" && q.status === "approved"
        }, 2000, "p's approved is read")
        // The same source, with filters kept: those first, the link's on top.
        const dir2 = TestFiles.newDir("link-kept")
        verify(TestFiles.write(dir2 + "/browser.json", JSON.stringify({
            version: 1, last_source: "project:p",
            sources: {"project:p": {filters: {tags: ["sea"]}, sort: null, tile_px: 256}}})))
        const core2 = makeCore()
        const panel2 = makePanel(core2, {stateDir: dir2, shownAtStart: false})
        panel2.setFilter({field: "status", value: "approved", source: "project:p"}, false)
        panel2.shown = true
        ready(core2, panel2, all)
        compare(panel2.source, "project:p")
        compare(panel2.filters, {tags: ["sea"], status: "approved"})
        compare(panel2.tilePx, 256, "the rest of its kept state")
    }

    // H-1: a showAsset before the first show waits for the list of the source shown then.
    function test_show_asset_before_the_first_show() { // spec: APP-147, APP-157, P4c-R18
        const all = plain("p", 3).concat(plain("q", 2))
        const dir = TestFiles.newDir("show-first")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, last_source: "all"})))
        const core = makeCore()
        const panel = makePanel(core, {stateDir: dir, shownAtStart: false})
        panel.showAsset(all[3].ref, false)
        panel.shown = true
        ready(core, panel, all)
        compare(panel.source, "all")
        tryVerify(() => panel.grid.selectedRefs().length === 1, 2000, "the asset is selected")
        compare(panel.grid.selectedRefs(), [all[3].ref])
        compare(panel.selection.active, all[3].ref)
    }

    function test_keys_reach_the_lists_and_move_in_them() { // spec: APP-156, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3), facets1())
        const view = panel.sources.view
        // Tab reaches the source list, on the source shown.
        panel.toolbar.searchField.forceActiveFocus(Qt.TabFocusReason)
        let tabs = 0
        while (!view.activeFocus && tabs++ < 30)
            keyClick(Qt.Key_Tab)
        verify(view.activeFocus, "Tab reaches the source list")
        compare(panel.sources.currentRow.key, "project:p")
        keyClick(Qt.Key_Down)
        compare(panel.sources.currentRow.key, "project:q")
        compare(panel.source, "project:p", "moving doesn't choose")
        keyClick(Qt.Key_A)
        compare(panel.source, "project:p", "no letter key")
        keyClick(Qt.Key_Return)
        compare(panel.source, "project:q")
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Space)
        compare(panel.source, "project:p")
        tryVerify(() => { answerQueries(core, plain("p", 3), facets1()); return panel.facets.rows.length > 5 }, 2000, "p's facets")
        // On to the facets.
        tabs = 0
        while (!panel.facets.activeFocus && tabs++ < 30)
            keyClick(Qt.Key_Tab)
        verify(panel.facets.activeFocus, "Tab reaches the facets")
        compare(panel.facets.currentIndex, 0)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Space)
        compare(panel.filters.status, ["draft"])
        keyClick(Qt.Key_Return)
        verify(panel.filters.status === undefined, "Return unticks it")
    }

    function test_hostile_names_are_plain_text() { // spec: APP-156, ARCH-060
        const before = TestFiles.networkRequests()
        const core = makeCore()
        const panel = makePanel(core)
        const markup = "<b>bold</b><img src=\"http://127.0.0.1:9/x.png\">"
        const long = "y".repeat(2000)
        const rtl = "abc\u202Egnp.exe"
        ready(core, panel, plain("p", 2), {tags: [{value: markup + long, count: 2}]}, {
            projects: [{project: "p", name: markup, status: "active", assets: 2}, {project: "q", name: long, status: "active", assets: 0}],
            collections: [Shapes.quickCollection(), Shapes.collection(c1, rtl), Shapes.savedSearch(s1, markup)]})
        for (const key of ["project:p", "project:q", "collection:" + c1, "collection:" + s1]) {
            const name = find(sourceRow(panel, key), "sourceName")
            compare(name.textFormat, Text.PlainText, key)
            compare(name.lineCount, 1, key + ": one line")
        }
        compare(find(sourceRow(panel, "project:p"), "sourceName").text, markup, "markup shows as written")
        const l = find(sourceRow(panel, "project:q"), "sourceName")
        verify(l.text.length <= 200 && l.truncated, "cut and elided: " + l.text.length)
        const r = find(sourceRow(panel, "collection:" + c1), "sourceName").text
        verify(r.indexOf("⟨U+202E⟩") > 0 && r.indexOf("\u202E") < 0, "shown, not obeyed: " + r)
        // A tag in the facets, and its chip.
        const tag = find(facetRow(panel, "tags|" + markup + long), "facetText")
        compare(tag.textFormat, Text.PlainText)
        verify(tag.text.indexOf(markup) === 0 && tag.lineCount === 1 && tag.truncated, tag.text.length)
        panel.setFilters({tags: [markup + long]})
        let chip = null
        tryVerify(() => (chip = find(panel.chips, "filterChip_tags_0")) !== null, 2000)
        compare(chip.contentItem.textFormat, Text.PlainText)
        verify(chip.contentItem.text.indexOf("Tag: " + markup) === 0 && chip.contentItem.lineCount === 1, chip.contentItem.text.length)
        panel.setFilters({})
        // The Rename title.
        const dialog = panel.sources.dialog
        panel.chooseSource("collection:" + s1)
        clickRow(panel, panel.sources.renameButton)
        tryVerify(() => dialog.opened, 2000)
        const title = find(dialog.contentItem, "collectionDialogTitle")
        compare(title.textFormat, Text.PlainText)
        compare(title.text, "Rename “" + markup + "”", "markup shows as written")
        compare(title.lineCount, 1)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
        panel.chooseSource("project:p")
        // The dialog's refusal and the Recently deleted line.
        clickRow(panel, panel.sources.newCollectionButton)
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.text = markup + long
        mouseClick(dialog.actionButton)
        tryVerify(() => open(core, "collection.save").length === 1, 2000)
        answer(core, open(core, "collection.save")[0], Shapes.nameTaken(markup + long))
        tryVerify(() => dialog.errorText.visible, 2000)
        compare(dialog.errorText.textFormat, Text.PlainText)
        verify(dialog.errorText.text.indexOf(markup) > 0 && dialog.errorText.lineCount === 1 && dialog.errorText.truncated,
               dialog.errorText.text.length)
        keyClick(Qt.Key_Escape)
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: markup + long, kind: "collection", refs: []}, "tr_9"))
        const line = find(panel.sources.recentLine, "recentlyDeletedText")
        tryVerify(() => line.text !== "", 2000)
        compare(line.textFormat, Text.PlainText)
        verify(line.text.indexOf(markup) > 0 && line.lineCount === 1 && line.truncated, line.text.length)
        // The notice of a gone source.
        panel.chooseSource("collection:" + c1)
        answerLists(core, {collections: [Shapes.quickCollection()]})
        tryVerify(() => panel.sourceNotice !== "", 2000)
        verify(panel.sourceNotice.indexOf("\u202E") < 0, panel.sourceNotice)
        wait(300)
        compare(TestFiles.networkRequests(), before, "nothing loaded the <img>")
    }

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3), facets1())
        panel.setFilters({status: ["approved"], notes: "open"})
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: []}, "tr_1"))
        tryVerify(() => panel.sources.recentLine.visible && panel.chips.visible, 2000)
        answerLists(core)
        compare(walk.report(panel), [])
        verify(walk.interactiveCount(panel) >= 12, "the lists, their controls, the chips, the toolbar and the grid: "
               + walk.interactiveCount(panel))
        compare(panel.sources.view.Accessible.role, Accessible.List)
        compare(panel.facets.Accessible.role, Accessible.List)
        const p = sourceRow(panel, "project:p")
        compare(p.Accessible.role, Accessible.ListItem)
        compare(p.Accessible.name, "Pier, shown")
        compare(find(sourceRow(panel, "all"), "sourceName").text, "All", "the spec's word")
        compare(sourceRow(panel, "all").Accessible.name, "All")
        compare(sourceRow(panel, "collection:" + c1).Accessible.name, "Moodboard, collection")
        compare(sourceRow(panel, "collection:" + s1).Accessible.name, "Approved heroes, saved search")
        compare(sourceRow(panel, "collection:" + Shapes.quickId).Accessible.name, "Quick collection, quick collection")
        const approved = facetRow(panel, "status|approved")
        compare(approved.Accessible.role, Accessible.ListItem)
        compare(approved.Accessible.name, "Status Approved, 5")
        verify(approved.Accessible.checked && approved.Accessible.checkable)
        // The dialog.
        const dialog = panel.sources.dialog
        clickRow(panel, panel.sources.newCollectionButton)
        tryVerify(() => dialog.opened, 2000)
        compare(walk.report(dialog.contentItem), [])
        keyClick(Qt.Key_Escape)
        // The Inbox shown: no facets, and still nothing wrong.
        panel.chooseSource("inbox")
        compare(walk.report(panel), [])
    }

    // Decision 14: a change of source while the old source's page is out. The old answer lands
    // after the change, before the new read starts: none of its rows may be listed under the new
    // source, and the Selection never names one.
    function test_an_old_sources_page_is_never_listed_under_the_new_one() { // spec: APP-157, APP-145
        const core = makeCore()
        const panel = makePanel(core)
        const p = plain("p", 5)
        const q = plain("q", 2)
        tryVerify(() => open(core, "assets.query").length > 0, 2000, "p's first page is asked")
        answerLists(core)
        // One of p's selected, then p read again: its page is out at the change.
        answerQueries(core, p)
        tryVerify(() => panel.assets.loaded && panel.assets.rowCount() === 5, 2000)
        panel.grid.selectRow(1, "only")
        compare(panel.selection.refs, [p[1].ref], "p's asset is selected")
        panel.assets.reload()
        const old = open(core, "assets.query")
        verify(old.length > 0 && old.every(c => c.args.project === "p"), "p's page is out")
        const named = []
        panel.selection.selectionChanged.connect(() => {
            for (const r of panel.selection.refs.concat([panel.selection.active]))
                if (r.indexOf("/p/") >= 0)
                    named.push(r)
        })
        // The change, then the old answer in the same turn (already on its way: delivered though
        // its request is cancelled).
        panel.chooseSource("project:q")
        for (const c of old)
            lateAnswer(core, c, core.assetsQueryAnswer(c.args, p))
        const listedP = () => {
            for (let i = 0; i < panel.assets.rowCount(); ++i)
                if (panel.assets.get(i).ref.indexOf("/p/") >= 0)
                    return true
            return false
        }
        verify(!listedP(), "no row of p under q at once")
        wait(100)
        verify(!listedP(), "nor a moment later")
        tryVerify(() => {
            answerQueries(core, q)
            return panel.assets.loaded && panel.assets.rowCount() === 2
        }, 2000, "q's rows")
        verify(!listedP(), "q's rows only")
        compare(named, [], "the Selection never named one of p's")
    }

    // ---- fix round 3 ----------------------------------------------------------------------------

    // M-1: a saved search keeps its own `deprecated`: chosen with no kept state, the filters start
    // with it; once the source has kept state, that state rules.
    function test_a_saved_search_keeps_its_deprecated_choice() { // spec: APP-157, CORE-155, P4c-R15
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 3)
        ready(core, panel, all, facets1())
        const sources = panel.sources
        clickRow(panel, facetRow(panel, "deprecated|show"))
        clickRow(panel, facetRow(panel, "status|approved"))
        compare(panel.filters, {deprecated: "show", status: ["approved"]})
        const dialog = sources.dialog
        sources.saveSearch()
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.text = "Old ones"
        mouseClick(dialog.actionButton)
        const saves = () => open(core, "collection.save")
        tryVerify(() => saves().length === 1, 2000, "saved")
        const rule = saves()[0].args.rule
        compare(rule, {deprecated: "show", status: ["approved"], project: "p"})
        const s2 = "11111111-2222-4333-8444-888888888888"
        answer(core, saves()[0], Shapes.collectionSaved(Shapes.savedSearch(s2, "Old ones", rule)))
        tryVerify(() => open(core, "collections.list").length === 1, 2000)
        answerLists(core, {collections: collectionRows().concat([Shapes.savedSearch(s2, "Old ones", rule)])})
        const deprecatedQuery = want => tryVerify(() => {
            answerQueries(core, all, facets1())
            const q = lastQuery(core)
            return q && q.collection === s2 && q.deprecated === want
        }, 2000, "deprecated " + want + ": " + JSON.stringify(lastQuery(core)))
        clickRow(panel, sourceRow(panel, "collection:" + s2))
        compare(panel.source, "collection:" + s2)
        deprecatedQuery("show")
        tryVerify(() => facetRow(panel, "deprecated|show").checked, 2000, "Show deprecated is ticked")
        // Unticked, it stays so when the saved search is chosen again.
        clickRow(panel, facetRow(panel, "deprecated|show"))
        deprecatedQuery("hide")
        panel.chooseSource("project:p")
        clickRow(panel, sourceRow(panel, "collection:" + s2))
        deprecatedQuery("hide")
        verify(!facetRow(panel, "deprecated|show").checked, "still unticked")
        // A rule of `deprecated: "only"`.
        const core2 = makeCore()
        const panel2 = makePanel(core2)
        ready(core2, panel2, all, null, {collections: [Shapes.quickCollection(),
                                                       Shapes.savedSearch(s1, "Gone by", {deprecated: "only"})]})
        panel2.chooseSource("collection:" + s1)
        tryVerify(() => {
            answerQueries(core2, all)
            const q = lastQuery(core2)
            return q && q.collection === s1 && q.deprecated === "only"
        }, 2000, "only: " + JSON.stringify(lastQuery(core2)))
        // browser.json's last source, with no kept state: the rule is seen when the list lands.
        const core3 = makeCore()
        const dir = TestFiles.newDir("seed-late")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, last_source: "collection:" + s1})))
        const panel3 = makePanel(core3, {stateDir: dir})
        compare(panel3.source, "collection:" + s1)
        ready(core3, panel3, all, null, {collections: [Shapes.quickCollection(),
                                                       Shapes.savedSearch(s1, "Gone by", {deprecated: "show"})]})
        tryVerify(() => {
            answerQueries(core3, all)
            const q = lastQuery(core3)
            return q && q.collection === s1 && q.deprecated === "show"
        }, 2000, "late: " + JSON.stringify(lastQuery(core3)))
    }

    // M-3: the Inbox's answer is read in Rust (InboxCount), never parsed in QML: an answer that
    // isn't JSON at all is a failed read, where JSON.parse would have thrown.
    function test_the_inbox_count_is_read_outside_qml() { // spec: APP-157, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        const sources = panel.sources
        tryVerify(() => open(core, "inbox.list").length === 1, 2000)
        const first = open(core, "inbox.list")[0]
        core.callFinished(first.id, "not JSON")
        core.respond(first.id, Shapes.tool({}))
        tryVerify(() => sources.readFailed, 2000, "a failed read")
        compare(find(sources, "sourceReadMessage").text, "The Inbox couldn't be read: the core's answer couldn't be read.")
        compare(find(sourceRow(panel, "inbox"), "sourceCount").text, "")
        clickRow(panel, sources.tryAgainButton)
        tryVerify(() => open(core, "inbox.list").length === 1, 2000, "asked again")
        answerLists(core, {inbox: [Shapes.inboxEntry("imp_1", "a.png"), Shapes.inboxEntry("imp_2", "b.png")]})
        tryVerify(() => find(sourceRow(panel, "inbox"), "sourceCount").text === "2", 2000)
        verify(!sources.readFailed)
    }

    // L-1, L-5: a restored filter is kept only in the shape assets.query takes; a setFilter value
    // that isn't changes nothing.
    function test_filters_keep_only_what_the_query_takes() { // spec: APP-157, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("shapes")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, last_source: "project:p", sources: {
            "project:p": {filters: {label: "red", tags: "sea", rating_min: 9, state: "kept"}, sort: null, tile_px: 160}}})))
        const panel = makePanel(core, {stateDir: dir})
        compare(panel.filters, {label: ["red"], tags: ["sea"]})
        const all = plain("p", 3)
        ready(core, panel, all)
        const q = lastQuery(core)
        compare([q.label, q.tags, q.rating_min, q.state], [["red"], ["sea"], undefined, undefined], JSON.stringify(q))
        // setFilter: a value out of its shape changes nothing, and says which field.
        const before = JSON.stringify(panel.filters)
        const queries = () => core.calls.filter(c => c.name === "assets.query").length
        const asked = queries()
        ignoreWarning(new RegExp("\"deprecated\""))
        panel.setFilter({field: "deprecated", value: "yes"}, false)
        ignoreWarning(new RegExp("\"rating_min\""))
        panel.setFilter({field: "rating_min", value: "high", source: "all"}, false)
        compare(JSON.stringify(panel.filters), before)
        compare(panel.source, "project:p", "nor the source")
        wait(50)
        compare(queries(), asked, "nothing asked")
        // A Save search can't send a rating of null.
        panel.setFilter({field: "rating_min", value: 4}, false)
        compare(panel.filters.rating_min, 4)
    }

    // The fallback's last step: a gone source whose session project the lists don't hold (or with
    // no session project) shows none, and says so.
    function test_a_gone_source_with_no_project_to_fall_back_to_shows_none() { // spec: APP-157, P4c-R15
        for (const project of ["zz", ""]) {
            const core = makeCore({project: project})
            const panel = makePanel(core)
            tryVerify(() => {
                answerLists(core)
                return panel.sources.projectsRead && panel.sources.collectionsRead
            }, 2000, "the lists are read")
            compare(panel.source, "", project + ": none to start with")
            panel.chooseSource("collection:" + c1)
            compare(panel.source, "collection:" + c1)
            core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: []}))
            tryVerify(() => open(core, "collections.list").length === 1, 2000)
            answerLists(core, {collections: [Shapes.quickCollection()]})
            tryVerify(() => panel.source === "", 2000, project + ": no source")
            compare(panel.sourceNotice, "“Moodboard” is no longer there, so no source is shown.", project)
        }
    }

    // L-2: a restore that succeeds gives the keyboard, if on Restore, to the list.
    function test_restore_gives_the_keyboard_back() { // spec: APP-156, APP-157
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const sources = panel.sources
        core.emit("workspace", "event", Shapes.collectionEvent(c1, {id: c1, name: "Moodboard", kind: "collection", refs: []}, "tr_1"))
        tryVerify(() => sources.recentLine.visible, 2000)
        answerLists(core)
        sources.restoreButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => open(core, "trash.restore").length === 1, 2000)
        answer(core, open(core, "trash.restore")[0], Shapes.trashRestored())
        tryVerify(() => !sources.recentLine.visible, 2000)
        verify(sources.view.activeFocus, "the source list has the keyboard")
    }

    // L-3: tags compare without case: one row, the facet's spelling and count, ticked; unticking
    // removes the chosen value whatever its case.
    function test_tags_compare_without_case() { // spec: APP-157, CORE-152
        const core = makeCore()
        const panel = makePanel(core)
        const all = plain("p", 3)
        const f = Object.assign(facets1(), {tags: [{value: "Sea", count: 3}]})
        ready(core, panel, all, f)
        panel.setFilters({tags: ["sea"]})
        const tagRows = () => panel.facets.rows.filter(r => r.facet === "tags")
        tryVerify(() => {
            answerQueries(core, all, f)
            return tagRows().length === 1
        }, 2000, "one row: " + JSON.stringify(tagRows()))
        const row = facetRow(panel, "tags|Sea")
        compare([find(row, "facetText").text, find(row, "facetCount").text], ["Sea", "3"])
        verify(row.checked, "ticked")
        clickRow(panel, row)
        verify(panel.filters.tags === undefined, JSON.stringify(panel.filters))
        tryVerify(() => {
            answerQueries(core, all, f)
            const q = lastQuery(core)
            return q && q.tags === undefined
        }, 2000, "no tags sent")
    }

    // L-4: the Inbox has no search and no sort: both are off, and say why; no search text is kept
    // or carried for it; its empty line is the plain one.
    function test_the_inbox_has_no_search_or_sort() { // spec: APP-156, APP-157, CORE-179
        const core = makeCore({project: ""})
        const panel = makePanel(core)
        const toolbar = panel.toolbar
        tryVerify(() => {
            answerLists(core)
            return panel.sources.projectsRead && panel.sources.collectionsRead
        }, 2000)
        compare(panel.source, "")
        verify(toolbar.searchField.enabled && toolbar.sortBox.enabled)
        compare([toolbar.searchField.Accessible.description, toolbar.sortBox.Accessible.description], ["", ""])
        // From none, a search text isn't carried to the Inbox.
        panel.setFilters({text: "boat"})
        panel.chooseSource("inbox")
        compare(panel.filters, {state: "new"})
        compare(toolbar.searchField.text, "")
        verify(!toolbar.searchField.enabled, "no search")
        verify(!toolbar.sortBox.enabled, "no sort")
        compare(toolbar.searchField.Accessible.description, "The Inbox can't be searched.")
        compare(toolbar.sortBox.Accessible.description, "The Inbox can't be sorted.")
        // Not the count (500) nor the watch line's read (1).
        const pages = () => open(core, "inbox.list").filter(c => c.args.limit !== 500 && c.args.limit !== 1)
        tryVerify(() => pages().length === 1, 2000, "the Inbox is listed")
        verify(pages()[0].args.text === undefined, JSON.stringify(pages()[0].args))
        answer(core, pages()[0], Shapes.inboxPage([], null))
        tryVerify(() => panel.stateLine.text !== "" && panel.stateLine.text !== "Reading the assets…", 2000)
        compare(panel.stateLine.text, "Nothing here yet.")
        // The tooltips say why.
        mouseMove(toolbar.searchField)
        tryVerify(() => toolbar.searchTip.visible, 2000, "the search's tooltip")
        compare(toolbar.searchTip.text, "The Inbox can't be searched.")
        mouseMove(toolbar.sortBox)
        tryVerify(() => toolbar.sortTip.visible, 2000, "the sort's tooltip")
        compare(toolbar.sortTip.text, "The Inbox can't be sorted.")
        panel.chooseSource("all")
        verify(toolbar.searchField.enabled && toolbar.sortBox.enabled)
        tryVerify(() => !toolbar.searchTip.visible && !toolbar.sortTip.visible, 2000, "no tooltips once on")
        // A kept Inbox state with a text: not restored, nor written back.
        const core2 = makeCore()
        const dir = TestFiles.newDir("inbox-search")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {
            "inbox": {filters: {state: "new", text: "crane", status: ["approved"], tags: ["sea"]}, sort: null, tile_px: 256}}})))
        const panel2 = makePanel(core2, {stateDir: dir})
        ready(core2, panel2, plain("p", 3))
        panel2.chooseSource("inbox")
        compare(panel2.filters, {state: "new"})
        compare([panel2.toolbar.searchField.text, panel2.tilePx], ["", 256])
        panel2.flushBrowserState()
        compare(JSON.parse(TestFiles.read(dir + "/browser.json")).sources.inbox.filters, {state: "new"})
    }

    // M28: the dialog's action, triggered again while its call is out, sends nothing more.
    function test_the_dialog_sends_once_while_its_call_is_out() { // spec: APP-157, CORE-155
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        const dialog = panel.sources.dialog
        panel.sources.newCollection()
        tryVerify(() => dialog.opened, 2000)
        dialog.nameField.text = "Boats"
        dialog.submit()
        dialog.submit()
        compare(core.calls.filter(c => c.name === "collection.save").length, 1, "one save")
        verify(dialog.busy)
    }

    // ---- fix round 4 ----------------------------------------------------------------------------

    // L-6: the Inbox takes only its own filter, `state`: a setFilter naming it warns and changes
    // nothing, and facet filters set while no source is shown aren't carried to it.
    function test_the_inbox_takes_only_its_state() { // spec: APP-157, CORE-179
        const core = makeCore()
        const panel = makePanel(core)
        ready(core, panel, plain("p", 3))
        panel.chooseSource("inbox")
        compare(panel.filters, {state: "new"})
        ignoreWarning(new RegExp("\"status\""))
        panel.setFilter({field: "status", value: "approved", source: "inbox"}, false)
        compare(panel.source, "inbox")
        compare(panel.filters, {state: "new"}, "nothing put on the Inbox")
        compare(panel.chips.chips.length, 0, "no chip")
        // From none.
        const core2 = makeCore({project: ""})
        const panel2 = makePanel(core2)
        tryVerify(() => {
            answerLists(core2)
            return panel2.sources.projectsRead && panel2.sources.collectionsRead
        }, 2000)
        compare(panel2.source, "")
        panel2.setFilters({status: ["approved"], rating_min: 3})
        panel2.chooseSource("inbox")
        compare(panel2.filters, {state: "new"}, "no facet filter carried")
        compare(panel2.chips.chips.length, 0, "no chip")
    }

    // L-7: a filter changed before the collections are read doesn't lose the saved search's
    // `deprecated`: it is put on when the list lands, beside the change, and kept on leaving.
    function test_a_late_seed_survives_a_filter_changed_before_it() { // spec: APP-157, CORE-155, P4c-R15
        const core = makeCore()
        const dir = TestFiles.newDir("seed-after-change")
        verify(TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, last_source: "collection:" + s1})))
        const panel = makePanel(core, {stateDir: dir})
        compare(panel.source, "collection:" + s1)
        const all = plain("p", 3)
        // Everything but the collections answered; the first page lists with its facets.
        tryVerify(() => {
            for (const c of open(core, "projects.list"))
                answer(core, c, Shapes.projectsList(projectRows()))
            for (const c of open(core, "inbox.list").filter(c => c.args.limit === 500))
                answer(core, c, Shapes.inboxPage([], null))
            answerQueries(core, all, facets1())
            return panel.sources.projectsRead && panel.assets.loaded
        }, 5000, "listed, the collections not read")
        verify(!panel.sources.collectionsRead)
        clickRow(panel, facetRow(panel, "status|approved"))
        compare(panel.filters, {status: ["approved"]})
        for (const c of open(core, "collections.list"))
            answer(core, c, Shapes.collectionsList([Shapes.quickCollection(), Shapes.savedSearch(s1, "Gone by", {deprecated: "show"})]))
        verify(panel.sources.collectionsRead)
        tryVerify(() => {
            answerQueries(core, all, facets1())
            const q = lastQuery(core)
            return q && q.collection === s1 && q.deprecated === "show" && JSON.stringify(q.status) === '["approved"]'
        }, 2000, "both: " + JSON.stringify(lastQuery(core)))
        compare(panel.filters, {status: ["approved"], deprecated: "show"})
        panel.chooseSource("project:p")
        panel.flushBrowserState()
        compare(JSON.parse(TestFiles.read(dir + "/browser.json")).sources["collection:" + s1].filters,
                {status: ["approved"], deprecated: "show"}, "kept with both")
    }
}
