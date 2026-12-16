// The Inspector (APP-145, APP-148, CORE-156, ARCH-060; Appendix J "Inspector"; P4c-R29, P4c-R36):
// the panel over the shell's Selection and one AssetDetail, on FakeCore's answers in the core's own
// shapes (CoreShapes.js), with a shell that records the open requests it is asked for
// (ShellScene.shellStub). Each test checks what the panel shows and the calls it makes: the field
// presets, the filter links, a link that selects an asset, the several-selected view with shared
// and "‹mixed›" values, the scope chip, the marks and tags edits (one `asset.mark` per asset, at
// most 8 out, a failure line), an Inbox item, a gone asset, hostile strings, the keys, what is
// created and read before the panel is shown, and the accessibility walk. The panel runs in a
// window of its own, inside a ScopeKeys that stands for the browser's.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as Scene

TestCase {
    id: tc
    name: "Inspector"
    when: windowShown
    width: 200
    height: 100

    readonly property string ws: "lil://0123456789abcdef/"

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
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
            property bool shownAtStart: false
            readonly property alias panel: panel
            readonly property alias keys: keys
            // The scope keys that reached the stand-in for the browser's ScopeKeys.
            property var actions: []
            width: 420
            height: 800
            visible: true
            color: Theme.bg

            ScopeKeys {
                id: keys
                anchors.fill: parent
                scope: "browser_review"
                bindings: [{keys: "P", action: "flag.pick", scope: "browser_review"},
                           {keys: "X", action: "flag.reject", scope: "browser_review"},
                           {keys: "5", action: "rate.5", scope: "browser_review"},
                           {keys: "Space", action: "view.quick_look", scope: "browser_review"}]
                onAction: name => host.actions = host.actions.concat([name])

                InspectorPanel {
                    id: panel
                    anchors.fill: parent
                    core: host.core
                    title: "Inspector"
                    shown: host.shownAtStart
                }
            }
        }
    }

    // The real Asset browser, not shown (it reads nothing), on a FakeCore of its own: a filter
    // link's argument goes through its setFilter.
    Component {
        id: browserHostComponent
        Window {
            id: browserHost
            required property var core
            readonly property alias browser: browser
            width: 900
            height: 600
            visible: false

            BrowserPanel {
                id: browser
                anchors.fill: parent
                core: browserHost.core
                title: "Asset browser"
                shown: false
                stateWriteMs: 60000
            }
        }
    }

    A11yWalk { id: walk }

    property var answered: ({})

    function init() {
        answered = {}
    }

    function cleanup() {
        Thumbs.core = null
    }

    // ---- helpers ------------------------------------------------------------------------------

    function makeCore() {
        return fakeComponent.createObject(tc)
    }

    // The panel in its window, active, with a Selection and a recording shell; shown unless asked.
    function makePanel(core, notShown) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = Scene.shellStub()
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        tryVerify(() => host.panel.height > 0, 5000, "the panel is laid out")
        if (!notShown)
            host.panel.shown = true
        return host
    }

    function ref(id) {
        return ws + "sketchbook/" + id
    }

    function summary(id, over) {
        return Shapes.assetSummary("sketchbook", id, over)
    }

    function row(id, over) {
        return Shapes.listRow(summary(id, over))
    }

    // `rows` as the other workspace the tests switch to ("fedcba9876543210") lists them.
    function inOther(rows) {
        return rows.map(r => Object.assign({}, r, {ref: r.ref.replace("lil://0123456789abcdef/", "lil://fedcba9876543210/")}))
    }

    // Writes the Selection as the browser does, then tells it.
    function select(panel, rows, over) {
        const s = panel.selection
        const o = over || {}
        s.refs = rows.map(r => r.ref)
        s.rows = rows
        s.active = o.active !== undefined ? o.active : rows.length > 0 ? rows[0].ref : ""
        s.source = o.source !== undefined ? o.source : "project:sketchbook"
        s.scope = o.scope || "grid"
        s.selectionChanged()
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && !answered[c.id] && core.cancelled.indexOf(c.id) < 0)
    }

    function answer(core, c, outcome) {
        answered[c.id] = true
        return core.respond(c.id, outcome)
    }

    // The one open call of `name`, waited for.
    function nextCall(core, name) {
        let c = null
        tryVerify(() => (c = open(core, name)[0] || null) !== null, 3000, name + " is asked")
        return c
    }

    // The asset `id` shown and read with `result` (asset.get's structured result).
    function showAsset(host, id, result) {
        const panel = host.panel
        select(panel, [row(id)])
        const get = nextCall(host.core, "asset.get")
        compare(get.args.asset_id, id)
        answer(host.core, get, Shapes.tool(result))
        tryVerify(() => panel.detail.loaded, 2000, "the read is shown")
        return panel
    }

    // asset.get for img_dock with marks and links.
    function dockResult(over) {
        return Shapes.assetGetResult("sketchbook", "img_dock", Object.assign({
            tags: ["sea", "dock"], rating: 3, label: "red"}, over || {}))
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
        const all = out || []
        if (!item)
            return all
        if (item.objectName === name)
            all.push(item)
        for (let i = 0; i < item.children.length; ++i)
            findAll(item.children[i], name, all)
        return all
    }

    function visibleAll(item, name) {
        return findAll(item, name).filter(i => i.visible)
    }

    // Every Text under `item`, visible.
    function texts(item, out) {
        const all = out || []
        if (!item)
            return all
        if (item.visible === false)
            return all
        if (String(item).startsWith("QQuickText(") || String(item).startsWith("QQuickText_QML"))
            all.push(item)
        for (let i = 0; i < item.children.length; ++i)
            texts(item.children[i], all)
        return all
    }

    function info(panel) {
        return panel.tabPage("info")
    }

    // The shown field rows of the Info tab, by key.
    function fieldKeys(panel) {
        return visibleAll(info(panel), "fieldRow").map(f => f.key)
    }

    function field(panel, key) {
        return visibleAll(info(panel), "fieldRow").find(f => f.key === key) || null
    }

    function usePreset(panel, preset) {
        info(panel).preset = preset
        wait(0)
    }

    function shellCalls(panel) {
        return panel.shell.calls
    }

    function lastShellCall(panel) {
        const calls = panel.shell.calls
        return calls.length > 0 ? JSON.parse(JSON.stringify(calls[calls.length - 1])) : null
    }

    function clickItem(item) {
        verify(item, "an item to click")
        waitForRendering(item)
        mouseClick(item)
    }

    // Every interactive thing a write goes through, in the view shown: the tag field, the stars,
    // the label dots, and each tag chip's remove control (the chip itself is a filter link).
    function checkWritesOn(view) {
        for (const name of ["tagField", "ratingStars", "labelDots"])
            verify(find(view, name).enabled, name + " is enabled")
        for (const chip of findAll(view, "tagChip"))
            verify(chip.enabled && find(chip, "removeArea").enabled, "the chip and its remove control: " + chip.tag)
    }

    function checkWritesOff(view, reason) {
        for (const name of ["tagField", "ratingStars", "labelDots"]) {
            const c = find(view, name)
            verify(!c.enabled, name + " is disabled")
            compare(c.Accessible.description, reason, name + "'s description")
        }
        const chips = findAll(view, "tagChip")
        for (const chip of chips) {
            verify(chip.enabled, "a tag chip stays a filter link: " + chip.tag)
            verify(!find(chip, "removeArea").enabled, "its remove control is off: " + chip.tag)
            verify(String(chip.Accessible.description).indexOf(reason) >= 0, chip.Accessible.description)
        }
        return chips
    }

    // ---- tests --------------------------------------------------------------------------------

    function test_nothing_is_read_or_made_before_shown() { // spec: APP-145; P4c-R18
        const core = makeCore()
        const host = makePanel(core, true)
        const panel = host.panel
        select(panel, [row("img_dock")])
        wait(300)
        compare(core.calls.filter(c => c.name === "asset.get").length, 0, "no read before shown")
        compare(core.subscribed.filter(t => t.startsWith("asset:")), [], "no asset: topic before shown")
        compare(panel.assetView, null, "the asset view isn't made")
        compare(panel.severalView, null)
        compare(panel.inboxView, null)
        panel.shown = true
        const get = nextCall(core, "asset.get")
        compare(get.args, {project: "sketchbook", asset_id: "img_dock"})
        verify(core.subscribed.indexOf("asset:" + ref("img_dock")) >= 0, "the asset's topic once shown")
        answer(core, get, Shapes.tool(dockResult()))
        tryVerify(() => panel.detail.loaded, 2000)
        // A tab other than Info is made when it is first shown; the several view when several are.
        compare(panel.tabPage("links"), null, "Links isn't made yet")
        compare(panel.severalView, null, "the several view isn't made yet")
        panel.showTab("links")
        verify(panel.tabPage("links") !== null, "Links is made when shown")
        // Nothing selected: one plain line, and the asset's topic is left.
        select(panel, [])
        compare(panel.mode, "none")
        const nothing = find(panel, "nothingSelected")
        verify(nothing.visible)
        compare(nothing.text, "Nothing is selected.")
        compare(nothing.textFormat, Text.PlainText)
        tryVerify(() => core.subscribed.filter(t => t.startsWith("asset:")).length === 0, 2000, "the topic is left")
        // Several selected before the first show: no pass and no view for them until it is shown.
        const early = makePanel(core, true).panel
        select(early, [row("img_a"), row("img_b")])
        wait(100)
        compare(early.passCount, 0, "no pass before shown")
        compare(early.shared, null)
        compare(early.severalView, null, "no several view before shown")
        early.shown = true
        tryVerify(() => early.passCount === 1 && early.severalView !== null, 2000, "one pass once shown")
        wait(50)
        compare(early.passCount, 1)
    }

    function test_field_presets() { // spec: APP-145, CORE-156
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult({open_notes: 2}))
        compare(panel.mode, "asset")
        // The tabs that exist now, in the owner's order.
        compare(panel.tabs.map(t => t.title), ["Info", "Versions", "Notes", "Links"])
        const presetSwitch = find(info(panel), "presetSwitch")
        verify(presetSwitch.visible)
        // Generation: the approved version's recipe, read on demand.
        compare(info(panel).preset, "generation")
        const vget = nextCall(core, "asset.get_version")
        compare(vget.args, {project: "sketchbook", asset_id: "img_dock", version: "1.1.0"})
        const vd = Shapes.versionDetail("sketchbook", "img_dock", "1.1.0")
        vd.recipe = {tool: "comfyui", seed: 184467, model: "sdxl_base.safetensors", prompt: "a harbour at dawn"}
        answer(core, vget, Shapes.tool(vd))
        tryVerify(() => fieldKeys(panel).indexOf("recipe_seed") >= 0, 2000, "the recipe shows")
        // Known recipe keys in a fixed order (a map reaches QML with its keys sorted), then the rest.
        compare(fieldKeys(panel), ["project", "type", "status", "version", "recipe_tool", "recipe_model",
                                   "recipe_seed", "recipe_prompt"])
        compare(field(panel, "recipe_seed").valueText, "184467")
        compare(field(panel, "version").valueText, "1.1.0")
        // File.
        usePreset(panel, "file")
        compare(fieldKeys(panel), ["project", "type", "status", "display", "kind", "hash", "updated", "versions",
                                   "external", "working_doc"])
        compare(field(panel, "display").valueText, "b.png")
        compare(field(panel, "kind").valueText, "image")
        compare(field(panel, "versions").valueText, "2")
        compare(field(panel, "external").valueText, "No")
        // QA: the open round's checks, by take.
        usePreset(panel, "qa")
        compare(fieldKeys(panel), ["project", "type", "status", "repair", "untrusted", "qa_3_2"])
        compare(field(panel, "repair").valueText, "No")
        compare(field(panel, "untrusted").valueText, "None")
        compare(field(panel, "qa_3_2").label, "Round 3, take 2")
        compare(field(panel, "qa_3_2").valueText, "size: pass, vision_score: 0.8")
        // Usage.
        usePreset(panel, "usage")
        compare(fieldKeys(panel), ["project", "type", "status", "runs_waiting", "open_notes", "uses", "used_by",
                                   "last_change", "flag_pick"])
        compare(field(panel, "open_notes").valueText, "2")
        compare(field(panel, "uses").valueText, "1")
        compare(field(panel, "used_by").valueText, "1")
        compare(field(panel, "flag_pick").valueText, "Picked: 1 take")
        // The switch is the kit's combo box, and the choice sticks across another asset.
        presetSwitch.currentIndex = 1
        presetSwitch.activated(1)
        compare(info(panel).preset, "file")
        // The status log, newest first, as a timeline of plain text.
        const entries = visibleAll(info(panel), "timelineEntry")
        compare(entries.length, 2)
        verify(entries[0].change.indexOf("draft") >= 0 && entries[0].change.indexOf("Approved") >= 0, entries[0].change)
        verify(entries[1].change.indexOf("Planned") >= 0, entries[1].change)
    }

    // A candidate is a take waiting (APP-163): the Info tab's Status and Last status change rows, and
    // the Status row of several selected.
    function test_a_candidate_reads_as_a_take_waiting() { // spec: APP-145, APP-163
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult({status: "candidate",
                                                              last_change: {to: "candidate", by: "user", utc: "2026-12-01T10:00:00Z"}}))
        compare(field(panel, "status").valueText, "Take waiting")
        const was = info(panel).preset
        usePreset(panel, "usage")
        compare(field(panel, "last_change").valueText, "Take waiting")
        usePreset(panel, was)
        select(panel, [row("img_a", {status: "candidate"}), row("img_b", {status: "candidate"})])
        tryVerify(() => panel.severalView !== null && panel.shared !== null && panel.shared.count === 2, 2000)
        compare(find(panel.severalView, "shared_status").valueText, "Take waiting")
    }

    function test_filter_link_sets_the_browsers_filter() { // spec: APP-145, APP-157; P4c-R36
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const browserHost = createTemporaryObject(browserHostComponent, tc, {core: makeCore()})
        const browser = browserHost.browser
        browser.chooseSource("project:harbor")
        // Each link's request, then its effect on the real browser: the argument as recorded goes
        // through BrowserPanel.setFilter, and the browser's filters (or its source) say so.
        const expectCall = (item, field, value) => {
            const before = shellCalls(panel).length
            clickItem(item)
            compare(shellCalls(panel).length, before + 1, field + " sends one request")
            const call = lastShellCall(panel)
            compare(call, {id: "browser", method: "setFilter", arg: {field: field, value: value}, focus: true})
            browser.removeFilter(field)
            browser.setFilter(panel.shell.calls[panel.shell.calls.length - 1].arg, false)
            if (field === "project")
                compare(browser.source, "project:" + value, "the browser shows the project")
            else
                compare(JSON.stringify(browser.filters[field]), JSON.stringify(value), "the browser filters on " + field)
        }
        expectCall(field(panel, "project").link, "project", "sketchbook")
        expectCall(field(panel, "status").link, "status", "approved")
        expectCall(field(panel, "type").link, "type", "image")
        const sea = findAll(info(panel), "tagChip").find(c => c.tag === "sea")
        expectCall(sea, "tags", ["sea"])
        expectCall(find(info(panel), "ratingLink"), "rating_min", 3)
        expectCall(find(info(panel), "labelLink"), "label", ["red"])
        usePreset(panel, "usage")
        expectCall(field(panel, "flag_pick").link, "flag", ["pick"])
        // From the keyboard too.
        const before = shellCalls(panel).length
        field(panel, "status").link.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        compare(shellCalls(panel).length, before + 1)
        compare(lastShellCall(panel).arg, {field: "status", value: "approved"})
        // A link is a link to a screen reader; a seed, a model or a date is plain text.
        compare(field(panel, "status").link.Accessible.role, Accessible.Link)
        usePreset(panel, "generation")
        const vget = nextCall(core, "asset.get_version")
        const vd = Shapes.versionDetail("sketchbook", "img_dock", "1.1.0")
        vd.recipe = {seed: 7, model: "m.safetensors"}
        answer(core, vget, Shapes.tool(vd))
        tryVerify(() => field(panel, "recipe_seed") !== null, 2000)
        for (const key of ["recipe_seed", "recipe_model", "version"]) {
            const f = field(panel, key)
            compare(f.link, null, key + " is no link")
            compare(f.valueItem.textFormat, Text.PlainText)
        }
        usePreset(panel, "file")
        compare(field(panel, "updated").link, null, "a date is no link")
    }

    function test_mixed_values_over_three_assets() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = [row("img_a", {status: "approved", rating: 3, label: "red", tags: ["sea", "dock"]}),
                      row("img_b", {status: "draft", rating: 3, label: "blue", tags: ["Sea"]}),
                      row("img_c", {status: "approved", rating: 3, label: "red", tags: ["sea", "night"]})]
        select(panel, rows)
        compare(panel.mode, "several")
        tryVerify(() => panel.severalView !== null && panel.shared !== null && panel.shared.count === 3, 2000)
        const view = panel.severalView
        // No read for several: the values come from the rows.
        wait(200)
        compare(core.calls.filter(c => c.name === "asset.get").length, 0, "no asset.get for several")
        const value = key => find(view, "shared_" + key)
        compare(value("project").valueText, "sketchbook")
        verify(value("project").link !== null, "a shared project is a link")
        compare(value("type").valueText, "image")
        compare(value("status").valueText, "‹mixed›")
        compare(value("status").link, null, "‹mixed› is no link")
        compare(value("label").valueText, "‹mixed›")
        // Mixed label dots say so.
        const dots = find(view, "labelDots")
        verify(dots.mixed, "the dots know the label is mixed")
        compare(dots.Accessible.name, "Label, ‹mixed›")
        compare(value("rating").valueText, "3 of 5")
        compare(find(view, "ratingStars").value, 3)
        // Tags: those every asset has (whatever their case), and ‹mixed› for the rest.
        compare(findAll(view, "tagChip").map(c => c.tag), ["sea"])
        verify(find(view, "tagsMixed").visible, "‹mixed› for the tags not on all")
        // A confirmed edit shows at once, without the browser writing again.
        find(view, "ratingStars").rate(5)
        const marks = open(core, "asset.mark")
        compare(marks.length, 3)
        for (const c of marks)
            answer(core, c, Shapes.markResultWithTags(["sea"], 5, "red"))
        tryVerify(() => find(view, "ratingStars").value === 5, 2000, "the panel's own edit shows")
        compare(value("rating").valueText, "5 of 5")
        // The next selectionChanged drops what the panel kept: the rows are the browser's.
        select(panel, rows)
        tryVerify(() => find(panel.severalView, "ratingStars").value === 3, 2000, "the rows again")
        // Several signals in one turn make one pass.
        const before = panel.passCount
        select(panel, rows)
        select(panel, rows)
        select(panel, rows)
        tryVerify(() => panel.passCount > before, 2000)
        wait(50)
        compare(panel.passCount, before + 1, "one pass for three signals")
    }

    function test_shared_pass_over_10000_rows() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = []
        for (let i = 0; i < 10000; ++i)
            rows.push(row("img_" + i, {tags: ["sea", "t" + (i % 7)], rating: i % 5, status: "approved"}))
        const t0 = Date.now()
        const shared = panel.computeShared(rows, {})
        const ms = Date.now() - t0
        console.log("Inspector: one shared-values pass over 10000 rows took " + ms + " ms")
        compare(shared.count, 10000)
        compare(shared.status.mixed, false)
        compare(shared.rating.mixed, true)
        compare(shared.tags.common, ["sea"])
        // Through the Selection, as the browser writes it.
        const t1 = Date.now()
        select(panel, rows)
        tryVerify(() => panel.shared !== null && panel.shared.count === 10000, 5000)
        console.log("Inspector: selectionChanged to the shared values shown, 10000 rows: " + (Date.now() - t1) + " ms")
    }

    function test_scope_chip_in_grid_and_loupe() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = [row("img_a"), row("img_b"), row("img_c")]
        // The grid: every selected item.
        select(panel, rows)
        tryVerify(() => panel.severalView !== null, 2000)
        const chip = find(panel.severalView, "scopeChip")
        verify(chip.visible)
        compare(chip.text, "Applies to 3 selected")
        find(panel.severalView, "ratingStars").rate(4)
        compare(open(core, "asset.mark").map(c => c.args.asset_id), ["img_a", "img_b", "img_c"])
        for (const c of open(core, "asset.mark"))
            answer(core, c, Shapes.markResultWithTags([], 4))
        // Loupe (Review writes scope "active"): the active item only.
        select(panel, rows, {scope: "active", active: rows[1].ref})
        compare(panel.mode, "asset")
        compare(panel.assetRef, rows[1].ref)
        const get = nextCall(core, "asset.get")
        compare(get.args.asset_id, "img_b")
        answer(core, get, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_b")))
        tryVerify(() => panel.detail.loaded, 2000)
        const activeChip = find(panel.assetView, "scopeChip")
        verify(activeChip.visible)
        compare(activeChip.text, "Applies to the active item")
        find(info(panel), "ratingStars").rate(2)
        const marks = open(core, "asset.mark")
        compare(marks.length, 1)
        compare(marks[0].args, {project: "sketchbook", asset_id: "img_b", rating: 2})
        // One asset in the grid: no chip.
        select(panel, [rows[0]])
        compare(panel.mode, "asset")
        verify(!find(panel.assetView, "scopeChip").visible, "no chip for one asset")
    }

    function test_marks_edits_send_asset_mark() { // spec: APP-145, APP-143, CORE-152
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const stars = find(info(panel), "ratingStars")
        compare(stars.value, 3)
        stars.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        let c = nextCall(core, "asset.mark")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock", rating: 4})
        answer(core, c, Shapes.markResultWithTags(["sea", "dock"], 4, "red"))
        const dots = find(info(panel), "labelDots")
        compare(dots.value, "red")
        dots.choose("blue")
        c = nextCall(core, "asset.mark")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock", label: "blue"})
        answer(core, c, Shapes.markResultWithTags(["sea", "dock"], 4, "blue"))
        dots.choose("")
        c = nextCall(core, "asset.mark")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock", label: null}, "none clears the label")
        answer(core, c, Shapes.markResultWithTags(["sea", "dock"], 4, null))
        compare(panel.editError, "", "a batch that ends well shows nothing")
        // The clear control (the stars' 0) sends rating 0.
        stars.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_0)
        c = nextCall(core, "asset.mark")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock", rating: 0})
        answer(core, c, Shapes.markResultWithTags(["sea", "dock"], 0, null))
        // A mixed rating: the clear control sends 0 to every ref, a star sends that rating to all.
        select(panel, [row("img_m1", {rating: 2}), row("img_m2", {rating: 5})])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        const mixedStars = find(panel.severalView, "ratingStars")
        verify(panel.shared.rating.mixed)
        mixedStars.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_0)
        compare(open(core, "asset.mark").map(x => [x.args.asset_id, x.args.rating]), [["img_m1", 0], ["img_m2", 0]])
        for (const x of open(core, "asset.mark"))
            answer(core, x, Shapes.markResultWithTags([], 0))
        select(panel, [row("img_m1", {rating: 2}), row("img_m2", {rating: 5})])
        tryVerify(() => panel.shared && panel.shared.rating.mixed, 2000)
        find(panel.severalView, "ratingStars").rate(3)
        compare(open(core, "asset.mark").map(x => [x.args.asset_id, x.args.rating]), [["img_m1", 3], ["img_m2", 3]])
        for (const x of open(core, "asset.mark"))
            answer(core, x, Shapes.markResultWithTags([], 3))

        // Twelve selected: one call per asset in the browser's order, at most 8 out at a time.
        const rows = []
        for (let i = 0; i < 12; ++i)
            rows.push(row("img_" + String(i).padStart(2, "0")))
        select(panel, rows)
        tryVerify(() => panel.severalView !== null, 2000)
        find(panel.severalView, "ratingStars").rate(1)
        let out = open(core, "asset.mark")
        compare(out.map(x => x.args.asset_id), rows.slice(0, 8).map(r => r.asset_id), "8 out, in order")
        // Another rating edit waits for the batch out.
        find(panel.severalView, "ratingStars").rate(2)
        compare(open(core, "asset.mark").length, 8, "the second batch waits")
        // A label edit is another field: it goes at once.
        find(panel.severalView, "labelDots").choose("green")
        out = open(core, "asset.mark")
        compare(out.filter(x => x.args.label === "green").length, 8, "another field's batch isn't held")
        for (const x of out.filter(x => x.args.label === "green"))
            answer(core, x, Shapes.markResultWithTags([], 0, "green"))
        tryVerify(() => open(core, "asset.mark").filter(x => x.args.label === "green").length === 4, 2000)
        for (const x of open(core, "asset.mark").filter(x => x.args.label === "green"))
            answer(core, x, Shapes.markResultWithTags([], 0, "green"))
        // The first answer lets the ninth go.
        const first = open(core, "asset.mark").filter(x => x.args.rating === 1)
        answer(core, first[0], Shapes.markResultWithTags([], 1))
        tryVerify(() => open(core, "asset.mark").filter(x => x.args.rating === 1).length === 8, 2000, "the ninth goes")
        compare(open(core, "asset.mark").filter(x => x.args.rating === 1).map(x => x.args.asset_id)[7], "img_08")
        // Two fail: one line, how many of how many, with the first failure's words.
        let failed = 0
        for (let n = 0; n < 20 && open(core, "asset.mark").some(x => x.args.rating === 1); ++n) {
            for (const x of open(core, "asset.mark").filter(x => x.args.rating === 1)) {
                if (failed < 2 && (x.args.asset_id === "img_03" || x.args.asset_id === "img_10")) {
                    ++failed
                    answer(core, x, Shapes.refusal("store.io", x.args.asset_id === "img_03" ? "The manifest is locked."
                                                                                            : "Second failure."))
                } else {
                    answer(core, x, Shapes.markResultWithTags([], 1))
                }
            }
            wait(0)
        }
        tryVerify(() => panel.editError !== "", 2000, "the failure line")
        compare(panel.editError, "2 changes weren't applied: The manifest is locked.")
        const line = find(panel.severalView, "editError")
        verify(line.visible)
        compare(line.textFormat, Text.PlainText)
        // Then the waiting rating batch goes.
        tryVerify(() => open(core, "asset.mark").filter(x => x.args.rating === 2).length === 8, 2000, "the waiting batch goes")
    }

    // Answers every open asset.mark, up to 8 a turn as the review's probe did, with `outcome(call)`,
    // until none is open; the time it took.
    function answerMarks(core, outcome) {
        const t0 = Date.now()
        for (let n = 0; n < 5000; ++n) {
            const out = open(core, "asset.mark")
            if (out.length === 0)
                break
            for (const c of out)
                answer(core, c, outcome(c))
            wait(0)
        }
        return Date.now() - t0
    }

    function test_edit_batch_makes_one_pass() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = n => {
            const out = []
            for (let i = 0; i < n; ++i)
                out.push(row("img_" + String(i).padStart(4, "0"), {rating: i % 2 === 0 ? 2 : 3}))
            return out
        }
        select(panel, rows(200))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 200, 2000)
        const view = panel.severalView
        verify(panel.shared.rating.mixed)
        const before = panel.passCount
        find(view, "ratingStars").rate(4)
        let answered = 0
        for (let n = 0; n < 100 && open(core, "asset.mark").length > 0; ++n) {
            for (const c of open(core, "asset.mark")) {
                answer(core, c, Shapes.markResultWithTags([], 4))
                ++answered
            }
            wait(0)
            if (answered < 200)
                compare(panel.passCount, before, "no pass while the batch is out")
        }
        compare(answered, 200)
        tryVerify(() => panel.passCount === before + 1, 2000, "one pass after the last answer")
        wait(50)
        compare(panel.passCount, before + 1, "exactly one pass for the batch")
        compare(find(view, "ratingStars").value, 4, "the confirmed values are shown")
        compare(panel.shared.rating.mixed, false)
        // Timed as the review timed it: 3,000 refs, answered 8 a turn, to the values shown.
        select(panel, rows(3000))
        tryVerify(() => panel.shared && panel.shared.count === 3000, 5000)
        const t0 = Date.now()
        find(panel.severalView, "ratingStars").rate(5)
        answerMarks(core, () => Shapes.markResultWithTags([], 5))
        tryVerify(() => find(panel.severalView, "ratingStars").value === 5, 5000)
        console.log("Inspector: a rating edit over 3000 refs, answered 8 a turn, to the values shown: "
                    + (Date.now() - t0) + " ms")
    }

    // Answers the open asset.mark calls that `pick` takes, with `outcome(call)`, until none is open.
    function answerMarksWhere(core, pick, outcome) {
        for (let n = 0; n < 500; ++n) {
            const out = open(core, "asset.mark").filter(pick)
            if (out.length === 0)
                break
            for (const c of out)
                answer(core, c, outcome(c))
            wait(0)
        }
    }

    // `n` rows named `prefix` and a two-digit number, rated 2.
    function rowsOf(prefix, n) {
        const out = []
        for (let i = 0; i < n; ++i)
            out.push(row(prefix + String(i).padStart(2, "0"), {rating: 2}))
        return out
    }

    // Every asset.mark call made so far, answered or not.
    function marksMade(core) {
        return core.calls.filter(c => c.name === "asset.mark")
    }

    function test_edits_stop_when_the_connection_goes() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = rowsOf("img_a", 12)
        select(panel, rows)
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 12, 2000)
        const view = panel.severalView
        // Rate 4 (8 out, 4 to go), then 5 (waiting behind it).
        find(view, "ratingStars").rate(4)
        find(view, "ratingStars").rate(5)
        compare(marksMade(core).length, 8)
        // The connection goes: said at once, the 4 left and the 12 waiting not sent, the 8 out
        // maybe not applied.
        const inFlight = open(core, "asset.mark")
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "16 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        verify(find(view, "editError").visible)
        // Back on the same workspace before the calls out settle; then they fail, as the session
        // fails them: none of the dropped ones goes.
        core.applyState({connection: "ready"})
        for (const c of inFlight)
            answer(core, c, ({status: "error", error: Shapes.unreachable("closed")}))
        wait(50)
        compare(marksMade(core).length, 8, "nothing more is sent, after the reconnect either")
        compare(panel.editError, "16 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        compare(panel.editProgress, "")
        // A new edit works, and clears the line.
        find(view, "ratingStars").rate(3)
        compare(panel.editError, "")
        compare(open(core, "asset.mark").length, 8)
        answerMarksWhere(core, () => true, () => Shapes.markResultWithTags([], 3))
        compare(marksMade(core).length, 20)
        tryVerify(() => panel.shared.rating.value === 3 && !panel.shared.rating.mixed, 2000)
        compare(panel.editError, "")
        // One change not sent: said in the singular.
        select(panel, rowsOf("img_c", 9))
        tryVerify(() => panel.shared && panel.shared.count === 9, 2000)
        find(view, "ratingStars").rate(4)
        core.applyState({connection: "closed"})
        compare(panel.editError, "1 change wasn't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
    }

    // The calls out when the connection goes: an answer that isn't a connection failure counts as
    // applied, once the dropped batch's last call settles.
    function test_calls_out_when_the_connection_goes() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const lost = " may not have been applied: the connection closed while it was under way; it may have run."
        const unreachable = () => ({status: "error", error: Shapes.unreachable("closed")})
        const rated = c => Shapes.markResultWithTags([], c.args.rating || 0)
        select(panel, rowsOf("img_a", 12))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 12, 2000)
        const stars = () => find(panel.severalView, "ratingStars")
        // 3 of the 8 out answered normally after the change, 5 with a connection failure.
        stars().rate(4)
        stars().rate(5)
        let out = open(core, "asset.mark")
        compare(out.length, 8)
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "16 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes" + lost)
        for (let i = 0; i < 3; ++i)
            answer(core, out[i], rated(out[i]))
        compare(panel.editError, "16 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes" + lost, "brought up to date when the last call settles")
        for (let i = 3; i < 8; ++i)
            answer(core, out[i], unreachable())
        compare(panel.editError, "16 changes weren't applied: the core isn't connected, so nothing was sent. 5 changes" + lost)
        // All 8 answered normally: only the first half.
        core.applyState({connection: "ready"})
        stars().rate(3)
        compare(panel.editError, "")
        out = open(core, "asset.mark")
        compare(out.length, 8)
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "4 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes" + lost)
        for (const c of out)
            answer(core, c, rated(c))
        compare(panel.editError, "4 changes weren't applied: the core isn't connected, so nothing was sent.")
        // Nothing left unsent: only the second half; 1 in the singular; none at all: no line.
        core.applyState({connection: "ready"})
        select(panel, rowsOf("img_b", 8))
        tryVerify(() => panel.shared && panel.shared.count === 8, 2000)
        stars().rate(1)
        out = open(core, "asset.mark")
        compare(out.length, 8)
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "8 changes" + lost)
        answer(core, out[0], rated(out[0]))
        for (let i = 1; i < 8; ++i)
            answer(core, out[i], unreachable())
        compare(panel.editError, "7 changes" + lost)
        core.applyState({connection: "ready"})
        select(panel, rowsOf("img_c", 2))
        tryVerify(() => panel.shared && panel.shared.count === 2, 2000)
        stars().rate(4)
        out = open(core, "asset.mark")
        answer(core, out[0], rated(out[0]))
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "1 change" + lost)
        answer(core, out[1], unreachable())
        compare(panel.editError, "1 change" + lost)
        core.applyState({connection: "ready"})
        stars().rate(5)
        out = open(core, "asset.mark")
        compare(out.length, 2)
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "2 changes" + lost)
        for (const c of out)
            answer(core, c, rated(c))
        compare(panel.editError, "", "every call out was applied: nothing to tell")
        // A dropped batch's answers that come after the next edit leave that edit's line alone.
        core.applyState({connection: "ready"})
        select(panel, rowsOf("img_d", 12))
        tryVerify(() => panel.shared && panel.shared.count === 12, 2000)
        stars().rate(1)
        const old = open(core, "asset.mark")
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready"})
        verify(panel.edit("label", {label: "red"}))
        const labels = open(core, "asset.mark").filter(c => c.args.label === "red")
        compare(labels.length, 8)
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "4 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes" + lost)
        for (const c of old)
            answer(core, c, rated(c))
        compare(panel.editError, "4 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes" + lost, "the older batch's answers don't count")
        for (const c of labels)
            answer(core, c, unreachable())
        compare(panel.editError, "4 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes" + lost)
    }

    // M-3: a call out when its batch was dropped, answered that nothing was sent
    // (`workspaceChanged`), moves from "may not have been applied" to "weren't applied".
    function test_a_dropped_call_answered_not_sent_wasnt_applied() { // spec: APP-145, APP-028
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        select(panel, rowsOf("img_a", 12))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 12, 2000)
        find(panel.severalView, "ratingStars").rate(4)
        const out = open(core, "asset.mark")
        compare(out.length, 8)
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, "4 changes weren't applied: the core isn't connected, so nothing was sent."
                                 + " 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        for (const c of out)
            answer(core, c, {status: "error", error: Shapes.unreachable("workspaceChanged")})
        compare(panel.editError, "12 changes weren't applied: the core isn't connected, so nothing was sent.")
    }

    // A connection failure can be answered before QML sees the connection go (audit R-M1): the
    // answer itself stops its batch, and the batches waiting in that session.
    function test_a_connection_failure_stops_its_batch() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        select(panel, rowsOf("img_a", 20))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 20, 2000)
        const stars = find(panel.severalView, "ratingStars")
        stars.rate(4)
        stars.rate(5)
        const out = open(core, "asset.mark")
        compare(out.length, 8)
        compare(core.connection, "ready")
        answer(core, out[0], ({status: "error", error: Shapes.unreachable("closed")}))
        compare(core.connection, "ready", "QML still reads the connection as ready")
        compare(marksMade(core).length, 8, "nothing more is sent after a connection failure")
        compare(panel.editError, "32 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        // The rest answer normally: still nothing sent; they come off M.
        for (let i = 1; i < 8; ++i)
            answer(core, out[i], Shapes.markResultWithTags([], 4))
        wait(50)
        compare(marksMade(core).length, 8, "an ordinary answer after it sends nothing either")
        compare(panel.editError, "32 changes weren't applied: the core isn't connected, so nothing was sent. 1 change may not have been applied: the connection closed while it was under way; it may have run.")
        compare(panel.editProgress, "")
        // An ordinary refusal is a failure of its own: the batch goes on.
        select(panel, rowsOf("img_b", 12))
        tryVerify(() => panel.shared && panel.shared.count === 12, 2000)
        stars.rate(3)
        compare(panel.editError, "")
        const next = open(core, "asset.mark")
        compare(next.length, 8)
        answer(core, next[0], Shapes.refusal("params.invalid", "That rating isn't one it takes."))
        compare(marksMade(core).length, 17, "a refusal pumps the next target")
        answerMarksWhere(core, () => true, c => Shapes.markResultWithTags([], 3))
        compare(marksMade(core).length, 20)
        compare(panel.editError, "1 change wasn't applied: That rating isn't one it takes.")
    }

    // A real switch goes through "connecting" (no workspace) to "ready" on the other workspace: the
    // batches dropped as a lost connection were the old workspace's (audit R-L1).
    function test_a_real_switch_says_the_workspace_changed() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const unreachable = () => ({status: "error", error: Shapes.unreachable("closed")})
        select(panel, rowsOf("img_a", 20))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 20, 2000)
        find(panel.severalView, "ratingStars").rate(4)
        let out = open(core, "asset.mark")
        core.applyState({connection: "connecting"})
        compare(panel.editError, "12 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        compare(panel.editError, "12 changes weren't applied: the workspace changed, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        for (const c of out)
            answer(core, c, unreachable())
        compare(marksMade(core).length, 8)
        compare(panel.editError, "12 changes weren't applied: the workspace changed, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        // A reconnect to the same workspace (a new object, the same id): the reason stays.
        select(panel, inOther(rowsOf("img_b", 20)))
        tryVerify(() => panel.shared && panel.shared.count === 20, 2000)
        find(panel.severalView, "ratingStars").rate(3)
        out = open(core, "asset.mark")
        compare(out.length, 8)
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        for (const c of out)
            answer(core, c, unreachable())
        compare(marksMade(core).length, 16)
        compare(panel.editError, "12 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
    }

    // L-3: an outage, a reconnect to the same workspace, then a later switch with no edit between:
    // the line keeps the reason it was written with.
    function test_a_switch_after_a_reconnect_keeps_the_outages_reason() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const said = "12 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run."
        select(panel, rowsOf("img_a", 20))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 20, 2000)
        find(panel.severalView, "ratingStars").rate(4)
        const out = open(core, "asset.mark")
        core.applyState({connection: "reconnecting"})
        compare(panel.editError, said)
        core.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
        for (const c of out)
            answer(core, c, ({status: "error", error: Shapes.unreachable("closed")}))
        compare(panel.editError, said)
        // Later, a real switch to another workspace.
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        compare(panel.editError, said, "the outage's reason stays")
    }

    // The not-sent line stays over an Inbox item and shows there (audit R25).
    function test_inbox_view_shows_the_not_sent_line() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        select(panel, rowsOf("img_a", 12))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 12, 2000)
        find(panel.severalView, "ratingStars").rate(4)
        core.applyState({connection: "reconnecting"})
        const said = "4 changes weren't applied: the core isn't connected, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run."
        compare(panel.editError, said)
        const rows = [Shapes.inboxListRow(Shapes.inboxEntry("in_0000000000000001", "first.png"))]
        select(panel, rows, {source: "inbox"})
        compare(panel.mode, "inbox")
        tryVerify(() => panel.inboxView !== null, 2000)
        const line = find(panel.inboxView, "editError")
        verify(line.visible, "the line shows over the Inbox item")
        compare(line.text, said)
        compare(line.textFormat, Text.PlainText)
        compare(line.Accessible.role, Accessible.StaticText)
        compare(line.Accessible.name, said)
        // The next edit clears it: in the Inbox view, none shows.
        core.applyState({connection: "ready"})
        select(panel, rowsOf("img_b", 2))
        tryVerify(() => panel.shared && panel.shared.count === 2, 2000)
        find(panel.severalView, "ratingStars").rate(1)
        select(panel, rows, {source: "inbox"})
        verify(!find(panel.inboxView, "editError").visible)
    }

    function test_edits_stop_when_the_workspace_changes() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = rowsOf("img_b", 20)
        select(panel, rows)
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 20, 2000)
        find(panel.severalView, "ratingStars").rate(4)
        const out = open(core, "asset.mark")
        compare(out.length, 8)
        // Another workspace, and the browser clears the selection.
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        select(panel, [])
        compare(panel.mode, "none")
        compare(marksMade(core).length, 8, "nothing more is sent after the workspace changed")
        compare(panel.editError, "12 changes weren't applied: the workspace changed, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        const lines = visibleAll(panel, "editError")
        compare(lines.length, 1, "the line shows with nothing selected")
        compare(lines[0].text, "12 changes weren't applied: the workspace changed, so nothing was sent. 8 changes may not have been applied: the connection closed while it was under way; it may have run.")
        // The same names selected there: the old workspace's answers merge nothing.
        select(panel, inOther(rows.slice(0, 8)))
        tryVerify(() => panel.shared && panel.shared.count === 8, 2000)
        for (const c of out)
            answer(core, c, Shapes.markResultWithTags([], 4))
        wait(50)
        compare(marksMade(core).length, 8, "still nothing more")
        compare(JSON.stringify(panel.confirmed), "{}", "no answer of the old workspace is kept")
        compare(panel.shared.rating.value, 2)
        compare(panel.editError, "12 changes weren't applied: the workspace changed, so nothing was sent.", "the 8 out were applied (on the old workspace)")
        // A new edit on the new workspace goes.
        find(panel.severalView, "ratingStars").rate(3)
        compare(open(core, "asset.mark").length, 8)
        answerMarksWhere(core, () => true, () => Shapes.markResultWithTags([], 3))
        tryVerify(() => panel.shared.rating.value === 3 && !panel.shared.rating.mixed, 2000)
        compare(panel.editError, "")
    }

    function test_a_long_batch_says_it_is_running() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = (prefix, n) => {
            const out = []
            for (let i = 0; i < n; ++i)
                out.push(row(prefix + String(i).padStart(2, "0"), {rating: 2}))
            return out
        }
        const seen = []
        panel.editProgressChanged.connect(() => seen.push(panel.editProgress))
        const ok = c => Shapes.markResultWithTags([], c.args.rating || 0, c.args.label || null)
        // 20 selected, the answers held: the line from the edit to the last answer, set once.
        select(panel, rows("img_a", 20))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 20, 2000)
        const view = panel.severalView
        const line = find(view, "editProgress")
        compare(panel.editProgress, "")
        verify(!line.visible)
        find(view, "ratingStars").rate(4)
        compare(panel.editProgress, "Changing 20 assets…")
        verify(line.visible)
        compare(line.text, "Changing 20 assets…")
        compare(line.textFormat, Text.PlainText)
        compare(line.Accessible.role, Accessible.StaticText)
        compare(line.Accessible.name, "Changing 20 assets…")
        answerMarksWhere(core, () => true, ok)
        compare(panel.editProgress, "")
        verify(!line.visible)
        compare(seen, ["Changing 20 assets…", ""], "set once, cleared once")
        // 3 selected: never shown.
        seen.length = 0
        select(panel, rows("img_b", 3))
        tryVerify(() => panel.shared && panel.shared.count === 3, 2000)
        find(view, "ratingStars").rate(1)
        answerMarksWhere(core, () => true, ok)
        compare(seen, [], "a batch of 8 or fewer never shows it")
        // A failing batch of 20: the failure line at the end, no progress line.
        select(panel, rows("img_c", 20))
        tryVerify(() => panel.shared && panel.shared.count === 20, 2000)
        find(view, "ratingStars").rate(3)
        compare(panel.editProgress, "Changing 20 assets…")
        answerMarksWhere(core, () => true,
                         c => c.args.asset_id === "img_c07" ? Shapes.refusal("store.io", "Locked.") : ok(c))
        compare(panel.editProgress, "")
        compare(panel.editError, "1 change wasn't applied: Locked.")
        verify(find(view, "editError").visible)
        verify(!line.visible)
        // Two batches out (two fields): the line stays until neither is out.
        select(panel, rows("img_d", 12))
        tryVerify(() => panel.shared && panel.shared.count === 12, 2000)
        seen.length = 0
        find(view, "ratingStars").rate(5)
        find(view, "labelDots").choose("red")
        compare(panel.editProgress, "Changing 12 assets…")
        answerMarksWhere(core, c => c.args.rating !== undefined, ok)
        compare(panel.editProgress, "Changing 12 assets…", "the label batch is still out")
        answerMarksWhere(core, () => true, ok)
        compare(panel.editProgress, "")
        compare(seen, ["Changing 12 assets…", ""])
        // The selection changes while two batches are out: "" at once, and stays "" when one of
        // them ends; and the other ending later clears nothing of the new view's.
        find(view, "ratingStars").rate(1)
        find(view, "labelDots").choose("green")
        compare(panel.editProgress, "Changing 12 assets…")
        select(panel, rows("img_e", 10))
        compare(panel.editProgress, "", "the line goes with its selection")
        tryVerify(() => panel.shared && panel.shared.count === 10, 2000)
        answerMarksWhere(core, c => c.args.label !== undefined, ok)
        compare(panel.editProgress, "", "an earlier selection's batch doesn't come back")
        find(view, "labelDots").choose("blue")
        compare(panel.editProgress, "Changing 10 assets…")
        answerMarksWhere(core, c => c.args.rating !== undefined, ok)
        compare(panel.editProgress, "Changing 10 assets…", "the old batch clears nothing of the new view's")
        answerMarksWhere(core, () => true, ok)
        compare(panel.editProgress, "")
        // A long batch of an earlier selection, waiting behind another, that starts under the new
        // selection: no line on the new view.
        select(panel, rows("img_f", 20))
        tryVerify(() => panel.shared && panel.shared.count === 20, 2000)
        seen.length = 0
        find(view, "ratingStars").rate(4)
        find(view, "ratingStars").rate(5)
        compare(open(core, "asset.mark").filter(c => c.args.rating === 5).length, 0, "the second waits")
        compare(panel.editProgress, "Changing 20 assets…")
        select(panel, rows("img_g", 3))
        compare(panel.editProgress, "")
        tryVerify(() => panel.shared && panel.shared.count === 3, 2000)
        answerMarksWhere(core, c => c.args.rating === 4, ok)
        tryVerify(() => open(core, "asset.mark").some(c => c.args.rating === 5), 2000, "the waiting batch starts")
        compare(panel.editProgress, "", "a waiting batch of an earlier selection shows nothing here")
        answerMarksWhere(core, () => true, ok)
        compare(panel.editProgress, "")
        compare(seen, ["Changing 20 assets…", ""])
        // Exactly 8: never shown; 9: shown.
        seen.length = 0
        select(panel, rows("img_h", 8))
        tryVerify(() => panel.shared && panel.shared.count === 8, 2000)
        find(view, "ratingStars").rate(4)
        compare(open(core, "asset.mark").length, 8)
        answerMarksWhere(core, () => true, ok)
        compare(seen, [], "a batch of exactly 8 never shows it")
        select(panel, rows("img_i", 9))
        tryVerify(() => panel.shared && panel.shared.count === 9, 2000)
        find(view, "ratingStars").rate(4)
        compare(panel.editProgress, "Changing 9 assets…")
        answerMarksWhere(core, () => true, ok)
        compare(seen, ["Changing 9 assets…", ""])
    }

    function test_active_outside_the_selection_is_shown() { // spec: APP-145, APP-147
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = [row("img_a"), row("img_b"), row("img_c")]
        // The browser's unlisted way with three selected: `active` isn't among `refs`.
        select(panel, rows, {active: ref("img_far")})
        compare(panel.mode, "asset")
        compare(panel.assetRef, ref("img_far"))
        const get = nextCall(core, "asset.get")
        compare(get.args.asset_id, "img_far")
        answer(core, get, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_far")))
        tryVerify(() => panel.detail.loaded, 2000)
        verify(!find(panel.assetView, "scopeChip").visible, "the chip reads as for one asset")
        // An edit goes to that asset alone.
        find(info(panel), "ratingStars").rate(2)
        const marks = open(core, "asset.mark")
        compare(marks.map(c => c.args), [{project: "sketchbook", asset_id: "img_far", rating: 2}])
        answer(core, marks[0], Shapes.markResultWithTags([], 2))
        // `active` back on one of the refs: the several view again.
        select(panel, rows, {active: rows[1].ref})
        compare(panel.mode, "several")
        tryVerify(() => panel.severalView !== null && panel.severalView.visible, 2000)
    }

    function test_failure_line_stays_with_its_selection() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        // A failed batch, then another selection: no failure line.
        select(panel, [row("img_a"), row("img_b")])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        find(panel.severalView, "ratingStars").rate(1)
        let marks = open(core, "asset.mark")
        answer(core, marks[0], Shapes.markResultWithTags([], 1))
        answer(core, marks[1], Shapes.refusal("store.io", "Locked."))
        tryVerify(() => panel.editError !== "", 2000)
        select(panel, [row("img_c"), row("img_d"), row("img_e")])
        compare(panel.editError, "", "the line goes with its selection")
        verify(!find(panel.severalView, "editError").visible)
        // A batch whose failure lands after the selection changed: nothing on the new view, and no
        // value of the old batch for a ref that isn't selected now, though its call succeeded.
        select(panel, [row("img_a", {rating: 2}), row("img_b", {rating: 2}), row("img_c", {rating: 2})])
        tryVerify(() => panel.shared && panel.shared.count === 3, 2000)
        find(panel.severalView, "ratingStars").rate(5)
        marks = open(core, "asset.mark")
        compare(marks.map(c => c.args.asset_id), ["img_a", "img_b", "img_c"])
        select(panel, [row("img_b", {rating: 2}), row("img_f", {rating: 2})])
        answer(core, marks[0], Shapes.markResultWithTags([], 5))
        answer(core, marks[1], Shapes.markResultWithTags([], 5))
        answer(core, marks[2], Shapes.refusal("store.io", "Locked."))
        wait(50)
        compare(panel.editError, "", "an old batch's failure isn't shown")
        verify(panel.confirmed[ref("img_a")] === undefined, "nothing kept for a ref no longer selected")
        compare(panel.confirmed[ref("img_b")].rating, 5, "a ref still selected keeps its confirmed mark")
        // The same for one asset: rate img_dock, show img_pier, then the call fails.
        const shown = showAsset(host, "img_dock", dockResult())
        find(info(shown), "ratingStars").rate(1)
        const one = nextCall(core, "asset.mark")
        select(shown, [row("img_pier")])
        answer(core, one, Shapes.refusal("store.io", "Locked."))
        wait(50)
        compare(shown.assetRef, ref("img_pier"))
        compare(shown.editError, "", "img_dock's failure isn't shown on img_pier")
        // Two assets shown the unlisted way in turn, the same refs selected: another asset shown
        // raises the generation, so img_far's failure isn't shown on img_near.
        const listed = [row("img_g"), row("img_h")]
        const readOf = id => {
            let c = null
            tryVerify(() => (c = open(core, "asset.get").find(x => x.args.asset_id === id) || null) !== null, 3000)
            return c
        }
        select(shown, listed, {active: ref("img_far")})
        compare(shown.assetRef, ref("img_far"))
        answer(core, readOf("img_far"), Shapes.tool(Shapes.assetGetResult("sketchbook", "img_far")))
        tryVerify(() => shown.canWrite, 2000, "img_far is read")
        find(info(shown), "ratingStars").rate(2)
        answer(core, nextCall(core, "asset.mark"), Shapes.refusal("store.io", "Locked."))
        tryVerify(() => shown.editError === "1 change wasn't applied: Locked.", 2000)
        const gen = shown.selectionGeneration
        select(shown, listed, {active: ref("img_near")})
        compare(shown.assetRef, ref("img_near"))
        compare(shown.editError, "", "img_far's failure isn't shown on img_near")
        verify(!find(info(shown), "editError").visible)
        verify(shown.selectionGeneration > gen, "another asset shown raises the generation")
    }

    // The field an asset.mark call edits: "rating", "label" or "tags".
    function markField(c) {
        return c.args.rating !== undefined ? "rating" : c.args.label !== undefined ? "label" : "tags"
    }

    function test_a_later_batch_keeps_another_fields_mark() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = []
        for (let i = 0; i < 20; ++i)
            rows.push(row("img_a" + String(i).padStart(2, "0"), {rating: 2, label: ""}))
        // 20 rated 4; the first 8 answers land.
        select(panel, rows)
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 20, 2000)
        find(panel.severalView, "ratingStars").rate(4)
        const first = open(core, "asset.mark")
        compare(first.length, 8)
        for (const c of first)
            answer(core, c, Shapes.markResultWithTags([], 4, null))
        tryVerify(() => open(core, "asset.mark").length === 8, 2000, "the next 8 go")
        // Narrowed to two of those; labelled red, and that batch ends at once.
        select(panel, rows.slice(0, 2))
        tryVerify(() => panel.shared && panel.shared.count === 2, 2000)
        find(panel.severalView, "labelDots").choose("red")
        answerMarksWhere(core, c => markField(c) === "label", () => Shapes.markResultWithTags([], 4, "red"))
        tryVerify(() => panel.shared.label.value === "red", 2000, "the label batch's red")
        // Then the rating batch ends, its answers from before the label: red stays, and the rating
        // shows the new value.
        const before = panel.passCount
        answerMarksWhere(core, () => true, () => Shapes.markResultWithTags([], 4, null))
        tryVerify(() => panel.passCount > before, 2000, "a pass when the rating batch ends")
        compare(panel.shared.label.mixed, false)
        compare(panel.shared.label.value, "red", "the label stays red")
        compare(find(panel.severalView, "labelDots").value, "red")
        compare(panel.shared.rating.mixed, false)
        compare(panel.shared.rating.value, 4, "the rating shows the new value")
        // The kept records hold only the fields an answer was trusted for.
        const kept = panel.confirmed[rows[0].ref]
        compare(kept.label, "red")
        compare(kept.rating, 4)
        verify(kept.tags === undefined, "no tags kept: no answer was trusted for them")
    }

    function test_two_fields_answered_out_of_order() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = [row("img_a", {rating: 2, label: "", tags: []}), row("img_b", {rating: 2, label: "", tags: []})]
        const mark = Shapes.markResultWithTags
        // Two batches out on one selection; `answers[field][asset_id]` is what the core answered,
        // the core having applied the two fields in a different order on each asset. The batch of
        // `firstField` ends first.
        const run = (edits, answers, firstField) => {
            select(panel, rows)
            tryVerify(() => panel.shared && panel.shared.count === 2 && !panel.shared.rating.mixed
                      && panel.shared.rating.value === 2, 2000)
            edits()
            compare(open(core, "asset.mark").length, 4, "both batches out")
            const before = panel.passCount
            const fields = [firstField].concat(Object.keys(answers).filter(f => f !== firstField))
            for (const f of fields)
                answerMarksWhere(core, c => markField(c) === f, c => answers[f][c.args.asset_id])
            tryVerify(() => panel.passCount >= before + 2, 2000, "a pass per batch")
            wait(0)
        }
        const view = () => panel.severalView
        // A rating and a label: img_a got the rating first, img_b the label first.
        const ratingAndLabel = {rating: {img_a: mark([], 4, null), img_b: mark([], 4, "red")},
                                label: {img_a: mark([], 4, "red"), img_b: mark([], 2, "red")}}
        for (const firstField of ["label", "rating"]) {
            run(() => {
                find(view(), "ratingStars").rate(4)
                find(view(), "labelDots").choose("red")
            }, ratingAndLabel, firstField)
            const where = " (" + firstField + " first)"
            compare(panel.shared.rating.mixed, false, "the rating isn't mixed" + where)
            compare(panel.shared.rating.value, 4, where)
            compare(panel.shared.label.mixed, false, "the label isn't mixed" + where)
            compare(panel.shared.label.value, "red", where)
            verify(!find(view(), "labelDots").mixed, where)
        }
        // Tags and a rating: img_a got the tag first, img_b the rating first.
        const tagsAndRating = {tags: {img_a: mark(["night"], 2, null), img_b: mark(["night"], 4, null)},
                               rating: {img_a: mark(["night"], 4, null), img_b: mark([], 4, null)}}
        for (const firstField of ["tags", "rating"]) {
            run(() => {
                find(view(), "ratingStars").rate(4)
                verify(panel.edit("tags", {add_tags: ["night"]}))
            }, tagsAndRating, firstField)
            const where = " (" + firstField + " first)"
            compare(panel.shared.rating.mixed, false, "the rating isn't mixed" + where)
            compare(panel.shared.rating.value, 4, where)
            compare(panel.shared.tags.mixed, false, "the tags aren't mixed" + where)
            compare(panel.shared.tags.common, ["night"], where)
            verify(!find(view(), "tagsMixed").visible, where)
        }
    }

    function test_same_field_batches_end_in_order() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = [row("img_a", {rating: 2}), row("img_b", {rating: 2}), row("img_c", {rating: 2})]
        select(panel, rows)
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 3, 2000)
        find(panel.severalView, "ratingStars").rate(4)
        compare(open(core, "asset.mark").length, 3)
        // Narrowed while the first is out; the second waits for it.
        select(panel, rows.slice(0, 2))
        tryVerify(() => panel.shared && panel.shared.count === 2, 2000)
        find(panel.severalView, "ratingStars").rate(5)
        compare(open(core, "asset.mark").length, 3, "the second batch waits")
        answerMarksWhere(core, c => c.args.rating === 4, () => Shapes.markResultWithTags([], 4))
        tryVerify(() => open(core, "asset.mark").filter(c => c.args.rating === 5).length === 2, 2000, "the second goes")
        tryVerify(() => panel.shared.rating.value === 4 && !panel.shared.rating.mixed, 2000, "the first's value")
        answerMarksWhere(core, c => c.args.rating === 5, () => Shapes.markResultWithTags([], 5))
        tryVerify(() => panel.shared.rating.value === 5 && !panel.shared.rating.mixed, 2000, "the second's value")
        compare(find(panel.severalView, "ratingStars").value, 5)
        verify(panel.confirmed[rows[2].ref] === undefined, "nothing kept for a ref no longer selected")
    }

    function test_writes_wait_for_a_new_read_after_hiding() { // spec: APP-145; P4c-R18
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        verify(panel.canWrite)
        panel.visible = false
        tryVerify(() => !panel.detail.active, 2000)
        panel.visible = true
        tryVerify(() => panel.detail.active, 2000)
        const get = nextCall(core, "asset.get")
        compare(panel.canWrite, false, "no write before the new read lands")
        verify(!find(info(panel), "ratingStars").enabled)
        answer(core, get, Shapes.tool(dockResult()))
        tryVerify(() => panel.canWrite, 2000, "writes once it lands")
    }

    // An asset of a workspace other than the one shown isn't shown, read or written: after a switch
    // the panel shows nothing selected; back on that workspace, or with an asset of the new one
    // selected, it shows the asset again, read anew before writes are on.
    function test_an_asset_of_another_workspace_is_not_shown() { // spec: APP-145, ARCH-030
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        verify(panel.canWrite)
        const stars = find(info(panel), "ratingStars")
        const gets = () => core.calls.filter(c => c.name === "asset.get").length
        const marks = () => core.calls.filter(c => c.name === "asset.mark").length
        const read = gets()
        const other = {id: "fedcba9876543210", path: "D:/art/other"}
        core.applyState({connection: "ready", workspace: other})
        compare(panel.mode, "none")
        compare(panel.assetRef, "")
        compare(panel.detail.assetRef, "", "AssetDetail is handed no ref")
        verify(find(panel, "nothingSelected").visible, "the nothing-selected line shows")
        verify(!panel.assetView.visible, "the asset view doesn't")
        compare(panel.canWrite, false)
        compare(panel.edit("rating", {rating: 4}), false, "an edit sends nothing")
        stars.rate(5)
        wait(300)
        compare(marks(), 0, "the stars send nothing")
        compare(gets(), read, "nothing is read for the old ref")

        // Back on its workspace: shown again, read anew.
        core.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
        compare(panel.mode, "asset")
        compare(panel.assetRef, ref("img_dock"))
        const get = nextCall(core, "asset.get")
        compare(get.args.asset_id, "img_dock")
        compare(panel.canWrite, false, "no write before the new read lands")
        answer(core, get, Shapes.tool(dockResult()))
        tryVerify(() => panel.canWrite, 2000, "writes once it lands")

        // Away again, and an asset of the workspace shown is selected: it shows.
        core.applyState({connection: "ready", workspace: other})
        compare(panel.mode, "none")
        const there = "lil://fedcba9876543210/sketchbook/img_pier"
        select(panel, [Shapes.listRow(summary("img_pier", {ref: there}))])
        compare(panel.mode, "asset")
        compare(panel.assetRef, there)
        const pier = nextCall(core, "asset.get")
        compare(pier.args.asset_id, "img_pier")
        answer(core, pier, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_pier", {ref: there})))
        tryVerify(() => panel.canWrite, 2000, "writes once it lands")
        compare(marks(), 0)
    }

    // Several selected, then a switch to another workspace: the panel shows nothing selected, can
    // write nothing, and the keyboard goes to what it shows; back on the workspace, several again.
    function test_several_of_another_workspace_are_not_written() { // spec: APP-145, ARCH-030
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        select(panel, rowsOf("img_b", 3))
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 3, 2000)
        verify(panel.canWrite)
        const stars = find(panel.severalView, "ratingStars")
        stars.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => stars.activeFocus, 2000, "the stars have the keyboard")
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        compare(panel.mode, "none")
        verify(find(panel, "nothingSelected").visible, "the nothing-selected line shows")
        verify(!panel.severalView.visible, "the several view doesn't")
        compare(panel.chipText, "")
        compare(panel.canWrite, false)
        compare(panel.edit("rating", {rating: 5}), false, "an edit sends nothing")
        stars.rate(5)
        wait(50)
        compare(marksMade(core).length, 0, "the stars send nothing")
        tryVerify(() => host.activeFocusItem !== null && host.activeFocusItem.visible, 2000,
                  "the keyboard is on something shown: " + host.activeFocusItem)
        core.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
        compare(panel.mode, "several")
        verify(panel.canWrite)
    }

    // One asset with the keyboard on its tab row, then a switch: the keyboard goes to what the
    // panel shows. A legacy `ww://` ref of another workspace is hidden like a `lil://` one.
    function test_the_keyboard_leaves_a_hidden_asset() { // spec: APP-145, APP-156, ARCH-030
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        panel.focusTabs()
        tryVerify(() => host.activeFocusItem !== null && host.activeFocusItem.visible && panel.activeFocus, 2000,
                  "the tab row has the keyboard")
        core.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/other"}})
        compare(panel.mode, "none")
        tryVerify(() => host.activeFocusItem !== null && host.activeFocusItem.visible, 2000,
                  "the keyboard is on something shown: " + host.activeFocusItem)
        verify(panel.activeFocus, "and stays in the panel")

        // `ww://` refs: of the workspace shown, shown; of another, hidden.
        select(panel, [row("img_ww", {ref: "ww://fedcba9876543210/sketchbook/img_ww"})])
        compare(panel.mode, "asset", "of the workspace shown now")
        select(panel, [row("img_ww", {ref: "ww://0123456789abcdef/sketchbook/img_ww"})])
        compare(panel.mode, "none", "of another workspace")
        compare(panel.detail.assetRef, "")
    }

    function test_arrow_keys_on_mixed_ratings() { // spec: APP-143, APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        select(panel, [row("img_a", {rating: 2}), row("img_b", {rating: 4})])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        const stars = find(panel.severalView, "ratingStars")
        compare(stars.Accessible.name, "Rating, ‹mixed›")
        stars.forceActiveFocus(Qt.TabFocusReason)
        // Left or Down on ‹mixed› does nothing.
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Down)
        wait(50)
        compare(open(core, "asset.mark").length, 0, "Left and Down send nothing on mixed")
        // Right sets 1 on all; Up too.
        keyClick(Qt.Key_Right)
        compare(open(core, "asset.mark").map(c => [c.args.asset_id, c.args.rating]), [["img_a", 1], ["img_b", 1]])
        for (const c of open(core, "asset.mark"))
            answer(core, c, Shapes.markResultWithTags([], 1))
        select(panel, [row("img_a", {rating: 2}), row("img_b", {rating: 4})])
        tryVerify(() => panel.shared && panel.shared.rating.mixed, 2000)
        find(panel.severalView, "ratingStars").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Up)
        compare(open(core, "asset.mark").map(c => c.args.rating), [1, 1])
        for (const c of open(core, "asset.mark"))
            answer(core, c, Shapes.markResultWithTags([], 1))
        // Not mixed: the stars' own keys as before.
        select(panel, [row("img_a", {rating: 2}), row("img_b", {rating: 2})])
        tryVerify(() => panel.shared && !panel.shared.rating.mixed, 2000)
        find(panel.severalView, "ratingStars").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Left)
        compare(open(core, "asset.mark").map(c => c.args.rating), [1, 1])
    }

    function test_statuses_are_filter_links() { // spec: APP-145; P4c-R36, P4c-R37
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult({
            status: "on_hold_x",
            status_log: [{from: "draft", to: "approved", by: "user", utc: "2026-11-01T09:05:00Z"},
                         {from: "approved", to: "on_hold_x", by: "user", utc: "2026-12-01T10:00:00Z"}],
            last_change: {to: "on_hold_x", by: "user", utc: "2026-12-01T10:00:00Z"}}))
        // The status log, newest first: each "from" and "to" is a link.
        const links = visibleAll(info(panel), "statusLink")
        compare(links.map(l => l.statusId), ["approved", "on_hold_x", "draft", "approved"])
        for (const l of links) {
            compare(l.Accessible.role, Accessible.Link)
            verify(String(l.Accessible.name).indexOf("Status: ") === 0, l.Accessible.name)
            compare(l.Accessible.description, "Shows the assets with this status in the Asset browser")
        }
        compare(links[1].text, "on hold x", "a status no studio declares shows by its id")
        // By mouse.
        for (const l of links) {
            clickItem(l)
            compare(lastShellCall(panel), {id: "browser", method: "setFilter",
                                           arg: {field: "status", value: l.statusId}, focus: true})
        }
        // By keyboard.
        for (const l of links) {
            const before = shellCalls(panel).length
            l.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Return)
            compare(shellCalls(panel).length, before + 1)
            compare(lastShellCall(panel).arg, {field: "status", value: l.statusId})
        }
        // The status in "Last status change".
        usePreset(panel, "usage")
        const last = field(panel, "last_change")
        verify(last.link !== null, "the last change's status is a link")
        compare(last.valueText, "on hold x")
        verify(last.detailItem.visible && last.detailItem.text.indexOf("by user") === 0, last.detailItem.text)
        clickItem(last.link)
        compare(lastShellCall(panel).arg, {field: "status", value: "on_hold_x"})
        last.link.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        compare(lastShellCall(panel).arg, {field: "status", value: "on_hold_x"})
    }

    // The asset re-read with `tags` after a mark event, as the core tells it.
    function rereadTags(core, panel, tags) {
        core.emit("asset:" + ref("img_dock"), "event", {kind: "manifest"})
        const get = nextCall(core, "asset.get")
        answer(core, get, Shapes.tool(dockResult({tags: tags})))
        tryVerify(() => JSON.stringify(findAll(info(panel), "tagChip").map(c => c.tag)) === JSON.stringify(tags), 2000)
        wait(0)
    }

    function test_focus_after_a_tag_chip_goes() { // spec: APP-145, APP-156; Review Focus 2
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult({tags: ["sea", "dock", "har"]}))
        const chip = tag => findAll(info(panel), "tagChip").find(c => c.tag === tag)
        const removeBy = tag => {
            chip(tag).forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Delete)
            const c = nextCall(core, "asset.mark")
            compare(c.args.remove_tags, [tag])
            answer(core, c, Shapes.markResultWithTags([], 3, "red"))
        }
        // The chip that takes its place.
        removeBy("dock")
        rereadTags(core, panel, ["sea", "har"])
        tryVerify(() => chip("har").activeFocus, 2000, "the chip that took its place")
        // The last chip: the one before it.
        removeBy("har")
        rereadTags(core, panel, ["sea"])
        tryVerify(() => chip("sea").activeFocus, 2000, "the chip before it")
        // The only chip: the tag field.
        removeBy("sea")
        rereadTags(core, panel, [])
        tryVerify(() => find(info(panel), "tagField").activeFocus, 2000, "the tag field")
    }

    function test_several_tag_chips_gating_and_focus() { // spec: APP-145, APP-156; Review Focus 2
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const tags = ["sea", "dock", "har"]
        select(panel, [row("img_a", {tags: tags}), row("img_b", {tags: tags})])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        const view = panel.severalView
        checkWritesOn(view)
        // Writes off (the core not connected): each chip stays a link, its remove control is off.
        core.connection = "closed"
        tryVerify(() => !panel.canWrite, 2000)
        compare(checkWritesOff(view, "Needs the core, which isn't connected.").length, 3)
        findAll(view, "tagChip")[0].forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Delete)
        wait(50)
        compare(open(core, "asset.mark").length, 0, "Delete removes nothing while writes are off")
        verify(!panel.edit("tags", {add_tags: ["night"]}), "edit() refuses")
        compare(open(core, "asset.mark").length, 0, "edit() sends nothing while writes are off")
        core.connection = "ready"
        tryVerify(() => panel.canWrite, 2000)
        checkWritesOn(view)
        // After a chip goes: the chip that took its place, else the chip before it, else the field.
        const chip = tag => findAll(view, "tagChip").find(c => c.tag === tag) || null
        const removeBy = (tag, left) => {
            chip(tag).forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Delete)
            const calls = open(core, "asset.mark")
            compare(calls.map(c => [c.args.asset_id, c.args.remove_tags]), [["img_a", [tag]], ["img_b", [tag]]])
            for (const c of calls)
                answer(core, c, Shapes.markResultWithTags(left, 0, null))
        }
        removeBy("dock", ["sea", "har"])
        tryVerify(() => chip("har") !== null && chip("har").activeFocus, 2000, "the chip that took its place")
        removeBy("har", ["sea"])
        tryVerify(() => chip("sea") !== null && chip("sea").activeFocus, 2000, "the chip before it")
        removeBy("sea", [])
        tryVerify(() => find(view, "tagField").activeFocus, 2000, "the tag field")
    }

    function test_tags_add_and_remove() { // spec: APP-145, CORE-152; Review Focus 2
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const fieldItem = find(info(panel), "tagField")
        fieldItem.forceActiveFocus(Qt.TabFocusReason)
        // Typing fires no key of the browser's scope.
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_5)
        keyClick(Qt.Key_Space)
        compare(host.actions, [], "no scope key while typing")
        compare(fieldItem.text, "px5 ")
        // Escape clears the text first, and keeps the field.
        keyClick(Qt.Key_Escape)
        compare(fieldItem.text, "")
        verify(fieldItem.activeFocus, "the field keeps the keyboard")
        keyClick(Qt.Key_Escape)
        verify(!fieldItem.activeFocus, "a second Escape leaves the field")
        verify(panel.activeFocus, "the keyboard stays in the panel")
        // Return adds the tag and keeps the field.
        fieldItem.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_H)
        keyClick(Qt.Key_A)
        keyClick(Qt.Key_R)
        keyClick(Qt.Key_Return)
        const add = nextCall(core, "asset.mark")
        compare(add.args, {project: "sketchbook", asset_id: "img_dock", add_tags: ["har"]})
        verify(fieldItem.activeFocus, "Return keeps the field")
        compare(fieldItem.text, "")
        answer(core, add, Shapes.markResultWithTags(["sea", "dock", "har"], 3, "red"))
        // A chip's Delete removes its tag.
        const dock = findAll(info(panel), "tagChip").find(c => c.tag === "dock")
        dock.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Delete)
        const remove = nextCall(core, "asset.mark")
        compare(remove.args, {project: "sketchbook", asset_id: "img_dock", remove_tags: ["dock"]})
        answer(core, remove, Shapes.markResultWithTags(["sea", "har"], 3, "red"))
        // A blank tag isn't sent.
        fieldItem.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        keyClick(Qt.Key_Return)
        wait(50)
        compare(open(core, "asset.mark").length, 0, "nothing for a blank tag")
        // Several selected: added and removed on each.
        select(panel, [row("img_a", {tags: ["sea"]}), row("img_b", {tags: ["sea"]})])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        const sf = find(panel.severalView, "tagField")
        sf.forceActiveFocus(Qt.TabFocusReason)
        sf.text = "night"
        keyClick(Qt.Key_Return)
        compare(open(core, "asset.mark").map(x => [x.args.asset_id, x.args.add_tags]),
                [["img_a", ["night"]], ["img_b", ["night"]]])
        verify(sf.activeFocus, "Return keeps the field")
        // Escape clears the text first, and leaves the field second, for a real control.
        keyClick(Qt.Key_A)
        compare(sf.text, "a")
        keyClick(Qt.Key_Escape)
        compare(sf.text, "")
        verify(sf.activeFocus, "the field keeps the keyboard")
        keyClick(Qt.Key_Escape)
        verify(!sf.activeFocus, "a second Escape leaves the field")
        verify(find(panel.severalView, "ratingStars").activeFocus, "the keyboard is on the stars")
    }

    function test_tag_field_text_stays_with_its_asset() { // spec: APP-145; Review Focus 2
        const core = makeCore()
        const host = makePanel(core)
        // One asset: text typed for img_dock, without Return; then img_pier is shown and read.
        const panel = showAsset(host, "img_dock", dockResult())
        const fieldItem = find(info(panel), "tagField")
        fieldItem.forceActiveFocus(Qt.TabFocusReason)
        fieldItem.text = "night"
        select(panel, [row("img_pier")])
        answer(core, nextCall(core, "asset.get"), Shapes.tool(Shapes.assetGetResult("sketchbook", "img_pier")))
        tryVerify(() => panel.canWrite, 2000)
        compare(fieldItem.text, "", "the text goes with the asset it was typed for")
        fieldItem.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        wait(50)
        compare(open(core, "asset.mark").length, 0, "Return sends nothing")
        // Several: the text goes when the set of selected refs changes.
        select(panel, [row("img_a"), row("img_b")])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        const sf = find(panel.severalView, "tagField")
        sf.forceActiveFocus(Qt.TabFocusReason)
        sf.text = "night"
        select(panel, [row("img_c"), row("img_d")])
        tryVerify(() => panel.shared && panel.shared.count === 2 && panel.selection.refs[0] === ref("img_c"), 2000)
        compare(sf.text, "")
        sf.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        wait(50)
        compare(open(core, "asset.mark").length, 0, "Return sends nothing")
    }

    function test_no_pass_while_hidden() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        select(panel, [row("img_a", {rating: 1}), row("img_b", {rating: 1})])
        tryVerify(() => panel.shared && panel.shared.count === 2, 2000)
        wait(50)
        const before = panel.passCount
        panel.visible = false
        select(panel, [row("img_c", {rating: 3}), row("img_d", {rating: 3}), row("img_e", {rating: 3})])
        select(panel, [row("img_c", {rating: 4}), row("img_d", {rating: 4})])
        wait(100)
        compare(panel.passCount, before, "no pass while the panel is hidden")
        panel.visible = true
        tryVerify(() => panel.passCount > before, 2000, "one pass when it is shown again")
        wait(50)
        compare(panel.passCount, before + 1)
        compare(panel.shared.count, 2)
        compare(panel.shared.rating.value, 4, "the selection as it is now")
        // Hidden and shown again with nothing changed: no pass.
        panel.visible = false
        panel.visible = true
        wait(100)
        compare(panel.passCount, before + 1)
    }

    // True when `item` lies inside the window and inside the viewport of the Flickable holding it.
    function inViewport(item) {
        const w = item.mapToItem(null, 0, 0)
        if (w.y < -0.5 || w.y + item.height > item.Window.height + 0.5)
            return false
        for (let p = item.parent; p; p = p.parent) {
            if (p.contentItem !== undefined && p.contentY !== undefined && p.flickableDirection !== undefined) {
                const y = item.mapToItem(p, 0, 0).y
                return y >= -0.5 && y + item.height <= p.height + 0.5
            }
        }
        return true
    }

    // Tab from the item before `last` reaches it, inside the viewport; then Home goes to the top
    // and Page Down moves down.
    function checkScrolls(flick, before, last, where) {
        before.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(last.activeFocus, where + ": Tab reaches the last control")
        verify(inViewport(last), where + ": the focused control is in view")
        verify(flick.contentY > 0, where + ": the view scrolled to it")
        keyClick(Qt.Key_Home)
        compare(flick.contentY, 0, where + ": Home goes to the top")
        keyClick(Qt.Key_PageDown)
        verify(flick.contentY > 0, where + ": Page Down moves down")
        const down = flick.contentY
        keyClick(Qt.Key_End)
        verify(flick.contentY >= down, where + ": End goes to the bottom")
        keyClick(Qt.Key_PageUp)
        verify(flick.contentY < flick.contentHeight - flick.height, where + ": Page Up moves up")
    }

    function test_views_scroll_for_the_keyboard() { // spec: APP-145, APP-156; Review Focus 2
        const core = makeCore()
        const host = makePanel(core)
        const log = []
        for (let i = 0; i < 50; ++i)
            log.push({from: i % 2 === 0 ? "draft" : "approved", to: i % 2 === 0 ? "approved" : "draft", by: "user",
                      utc: "2026-11-01T09:05:00Z"})
        const uses = []
        for (let i = 0; i < 40; ++i)
            uses.push({ref: "img_r" + String(i).padStart(2, "0") + "@1.0.0", role: "reference"})
        const panel = showAsset(host, "img_dock", dockResult({status_log: log, uses: uses}))
        // The Info tab: the status log's last link, by Tab.
        const info1 = info(panel)
        tryVerify(() => info1.contentHeight > info1.height * 2, 2000, "the Info tab is taller than its view")
        const links = visibleAll(info1, "statusLink")
        compare(links.length, 100)
        checkScrolls(info1, links[98], links[99], "Info")
        // The Links tab.
        panel.showTab("links")
        const linksTab = panel.tabPage("links")
        tryVerify(() => linksTab.contentHeight > linksTab.height * 2, 2000, "the Links tab is taller than its view")
        const useLinks = visibleAll(linksTab, "useEntry").map(u => u.link)
        compare(useLinks.length, 40)
        checkScrolls(linksTab, useLinks[38], useLinks[39], "Links")
        // Plain text with no control in its view: Page Down from the tab row scrolls the tab shown.
        // (Home and End are the tab row's own keys.)
        linksTab.contentY = 0
        find(panel.assetView, "inspectorTabs").itemAt(1).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_PageDown)
        verify(linksTab.contentY > 0, "Page Down on the tab row scrolls the tab shown")
        compare(panel.tabPage("links").visible, true, "the Links tab is still shown")
        // Several selected, with many tags on all: the last shared link.
        const tags = []
        for (let i = 0; i < 200; ++i)
            tags.push("tag" + String(i).padStart(3, "0"))
        select(panel, [row("img_a", {tags: tags}), row("img_b", {tags: tags})])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        const view = panel.severalView
        const flick = find(view, "severalScroll")
        tryVerify(() => flick.contentHeight > flick.height, 2000, "the several view is taller than its view")
        checkScrolls(flick, find(view, "shared_project").link, find(view, "shared_type").link, "several")
        // An Inbox item with much metadata: Dismiss, below it.
        const metadata = {untrusted: true}
        for (let i = 0; i < 60; ++i)
            metadata["key_" + String(i).padStart(2, "0")] = "value " + i
        select(panel, [Shapes.inboxListRow(Shapes.inboxEntry("in_00112233aabbccdd", "a.png", {metadata: metadata}))],
               {source: "inbox"})
        tryVerify(() => panel.inboxView !== null, 2000)
        const inbox = panel.inboxView
        const inboxFlick = find(inbox, "inboxScroll")
        tryVerify(() => inboxFlick.contentHeight > inboxFlick.height, 2000, "the Inbox view is taller than its view")
        checkScrolls(inboxFlick, find(inbox, "keepButton"), find(inbox, "dismissButton"), "Inbox")
    }

    function test_links_select_the_asset() { // spec: APP-148
        const core = makeCore()
        const host = makePanel(core)
        const result = dockResult({
            status: "stale",
            status_log: [{from: "draft", to: "approved", by: "user", utc: "2026-11-01T09:05:00Z"},
                         {from: "approved", to: "stale", by: "core", utc: "2026-12-02T00:00:00Z",
                          reason: {code: "input_changed", ref: "proj:harbor/img_buoy@2.0.0"}}],
            uses: [{ref: "img_rock@1.0.0", role: "reference", resolved: Shapes.resolvedSealed("sketchbook", "img_rock", "1.0.0")},
                   {ref: "proj:harbor/img_buoy@2.0.0", role: "input", resolved: Shapes.resolvedSealed("harbor", "img_buoy", "2.0.0")},
                   {ref: "img_gone@1.0.0", role: "reference", resolved: null,
                    error: Shapes.errorBody("asset.trashed", "The asset is in the trash.")},
                   {ref: "lib:brush@1.0.0", role: "style", resolved: null}],
            used_by: [{ref: "sketchbook/img_port", kind: "input"}],
            files: [{path: "v1.0.0/a.png", state: "ok"}, {path: "v1.1.0/b.png", state: "missing"}]})
        const panel = showAsset(host, "img_dock", result)
        panel.showTab("links")
        const links = panel.tabPage("links")
        verify(links)
        const uses = visibleAll(links, "useEntry")
        compare(uses.length, 4)
        compare(uses.map(u => u.mark), ["", "stale", "broken", ""])
        // A broken link and a library input are text, not links.
        compare(uses[2].link, null)
        compare(uses[3].link, null)
        verify(uses[2].markText.visible && uses[2].markText.text === "Broken")
        compare(uses[1].markText.text, "Stale")
        // Used by.
        const usedBy = visibleAll(links, "usedByEntry")
        compare(usedBy.length, 1)
        // File states.
        const files = visibleAll(links, "fileEntry")
        compare(files.map(f => f.valueText), ["v1.0.0/a.png: OK", "v1.1.0/b.png: Missing"])
        // Choosing a link asks the browser to show that asset, without taking the keyboard.
        uses[1].link.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        compare(lastShellCall(panel), {id: "browser", method: "showAsset", arg: ws + "harbor/img_buoy", focus: false})
        clickItem(usedBy[0].link)
        compare(lastShellCall(panel), {id: "browser", method: "showAsset", arg: ws + "sketchbook/img_port", focus: false})
        // The browser selects it; the panel follows, and the keyboard is on the tab row.
        uses[0].link.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        compare(lastShellCall(panel).arg, ws + "sketchbook/img_rock")
        select(panel, [row("img_rock")])
        compare(panel.assetRef, ws + "sketchbook/img_rock")
        const tabs = find(panel.assetView, "inspectorTabs")
        verify(tabs.activeFocus, "the keyboard is on the tab row")
        compare(tabs.currentIndex, panel.tabs.findIndex(t => t.key === "links"), "the tab shown stays")
        // The unlisted way: no ref selected, Selection.active set.
        select(panel, [], {active: ws + "sketchbook/img_port"})
        compare(panel.mode, "asset")
        compare(panel.assetRef, ws + "sketchbook/img_port")
    }

    function test_renamed_input_is_followed() { // spec: APP-148
        const core = makeCore()
        const host = makePanel(core)
        const result = dockResult({
            uses: [{ref: "img_old@1.0.0", role: "input",
                    resolved: Shapes.resolvedRedirected("sketchbook", "img_old", "harbor", "img_new", "1.0.0")},
                   {ref: "img_rock@1.0.0", role: "reference"},
                   {ref: "proj:harbor/img_buoy@2.0.0", role: "input",
                    resolved: Shapes.resolvedSealed("harbor", "img_buoy", "2.0.0")}]})
        const panel = showAsset(host, "img_dock", result)
        panel.showTab("links")
        const uses = visibleAll(panel.tabPage("links"), "useEntry")
        compare(uses.length, 3)
        // The name as written, then where the asset is now.
        compare(uses[0].words, "img_old@1.0.0")
        verify(uses[0].nowLine.visible, "the Now: line shows")
        compare(uses[0].nowLine.text, "Now: harbor/img_new")
        compare(uses[0].nowLine.textFormat, Text.PlainText)
        verify(String(uses[0].link.Accessible.name).indexOf("harbor/img_new") >= 0, uses[0].link.Accessible.name)
        clickItem(uses[0].link)
        compare(lastShellCall(panel), {id: "browser", method: "showAsset", arg: ws + "harbor/img_new", focus: false})
        // A row without `resolved`: as before.
        verify(!uses[1].nowLine.visible)
        clickItem(uses[1].link)
        compare(lastShellCall(panel), {id: "browser", method: "showAsset", arg: ws + "sketchbook/img_rock", focus: false})
        // A row that resolves where it was written (not renamed): no "Now:" line.
        verify(!uses[2].nowLine.visible, "no Now: line for an input not renamed")
        clickItem(uses[2].link)
        compare(lastShellCall(panel), {id: "browser", method: "showAsset", arg: ws + "harbor/img_buoy", focus: false})
    }

    function test_inbox_item_view() { // spec: APP-145, CORE-179, ARCH-060; P4c-R29
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const entry = Shapes.inboxEntry("in_00112233aabbccdd", "ComfyUI_00012_.png",
                                        {size: 1258291, detected_utc: "2026-12-15T12:00:00Z", metadata: {prompt: "a cat on a <b>dock</b>", negative: "blurry",
                                                                   model: "sdxl.safetensors", seed: 42, untrusted: true}})
        const r = Shapes.inboxListRow(entry)
        select(panel, [r], {source: "inbox"})
        compare(panel.mode, "inbox")
        tryVerify(() => panel.inboxView !== null, 2000)
        const view = panel.inboxView
        wait(200)
        compare(core.calls.filter(c => c.name === "asset.get").length, 0, "no asset read")
        compare(core.subscribed.filter(t => t.startsWith("asset:")), [])
        compare(find(view, "inboxName").text, "ComfyUI_00012_.png")
        compare(find(view, "inboxSize").valueText, "1.2 MiB")
        compare(find(view, "inboxDetected").label, "Detected")
        verify(find(view, "inboxDetected").valueText.indexOf("2026-12-1") === 0, find(view, "inboxDetected").valueText)
        // The metadata: plain text under a visible "untrusted" label, never a link.
        const label = find(view, "untrustedLabel")
        verify(label.visible)
        verify(label.text.toLowerCase().indexOf("untrusted") >= 0, label.text)
        const prompt = visibleAll(view, "metadataEntry").find(m => m.key === "prompt")
        compare(prompt.valueText, "a cat on a <b>dock</b>")
        compare(prompt.valueItem.textFormat, Text.PlainText)
        compare(prompt.link, null)
        compare(visibleAll(view, "metadataEntry").map(m => m.key), ["prompt", "negative", "model", "seed"])
        // No marks, versions, notes, links or tab row.
        compare(find(view, "ratingStars"), null)
        compare(find(view, "labelDots"), null)
        compare(find(view, "tagField"), null)
        compare(find(view, "inspectorTabs"), null)
        verify(!panel.assetView || !panel.assetView.visible, "no asset view")
        // Keep: the browser's keepInboxItem.
        clickItem(find(view, "keepButton"))
        compare(lastShellCall(panel), {id: "browser", method: "keepInboxItem",
                                       arg: {import_id: "in_00112233aabbccdd"}, focus: true})
        // Dismiss: inbox.dismiss for this one item; a failure shows the core's words.
        clickItem(find(view, "dismissButton"))
        const d = nextCall(core, "inbox.dismiss")
        compare(d.args, {import_ids: ["in_00112233aabbccdd"]})
        answer(core, d, Shapes.refusal("store.io", "The inbox folder is locked."))
        tryVerify(() => find(view, "inboxError").visible, 2000)
        compare(find(view, "inboxError").text, "Couldn't dismiss it: The inbox folder is locked.")
        clickItem(find(view, "dismissButton"))
        const again = nextCall(core, "inbox.dismiss")
        answer(core, again, Shapes.dismissResult(["in_00112233aabbccdd"]))
        tryVerify(() => !find(view, "inboxError").visible, 2000, "the line goes")
        // Dismissed: the view says so, and Keep and Dismiss are off.
        tryVerify(() => find(view, "inboxNote").visible, 2000)
        compare(find(view, "inboxNote").text, "It was dismissed.")
        verify(!find(view, "keepButton").enabled && !find(view, "dismissButton").enabled, "Keep and Dismiss are off")
        compare(walk.report(panel), [])
        // An answer that dismissed nothing says so, and the buttons stay on.
        const other = Shapes.inboxListRow(Shapes.inboxEntry("in_8899aabbccddeeff", "ComfyUI_00013_.png"))
        select(panel, [other], {source: "inbox"})
        tryVerify(() => !find(view, "inboxNote").visible, 2000, "nothing said for the next item")
        verify(find(view, "dismissButton").enabled)
        clickItem(find(view, "dismissButton"))
        const none = nextCall(core, "inbox.dismiss")
        compare(none.args, {import_ids: ["in_8899aabbccddeeff"]})
        answer(core, none, Shapes.dismissResult([]))
        tryVerify(() => find(view, "inboxNote").visible, 2000)
        compare(find(view, "inboxNote").text, "Nothing was dismissed.")
        verify(find(view, "keepButton").enabled && find(view, "dismissButton").enabled, "the buttons stay on")
    }

    function test_inbox_view_shows_the_active_row() { // spec: APP-145, CORE-179; P4c-R29
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const rows = [Shapes.inboxListRow(Shapes.inboxEntry("in_0000000000000001", "first.png")),
                      Shapes.inboxListRow(Shapes.inboxEntry("in_0000000000000002", "second.png")),
                      Shapes.inboxListRow(Shapes.inboxEntry("in_0000000000000003", "third.png"))]
        // Three Inbox rows selected, the second active.
        select(panel, rows, {source: "inbox", active: rows[1].ref})
        compare(panel.mode, "inbox")
        tryVerify(() => panel.inboxView !== null, 2000)
        const view = panel.inboxView
        compare(panel.inboxRow.ref, "in_0000000000000002")
        compare(find(view, "inboxName").text, "second.png")
        clickItem(find(view, "keepButton"))
        compare(lastShellCall(panel), {id: "browser", method: "keepInboxItem",
                                       arg: {import_id: "in_0000000000000002"}, focus: true})
        clickItem(find(view, "dismissButton"))
        compare(nextCall(core, "inbox.dismiss").args, {import_ids: ["in_0000000000000002"]})
    }

    function test_inbox_metadata_keys_in_sentence_case() { // spec: APP-145, ARCH-060; P4c-R29
        const core = makeCore()
        const host = makePanel(core)
        const panel = host.panel
        const entry = Shapes.inboxEntry("in_00112233aabbccdd", "a.png",
                                        {metadata: {color_space: "sRGB", "123": "<i>x</i>", sampler: "euler", untrusted: true}})
        select(panel, [Shapes.inboxListRow(entry)], {source: "inbox"})
        tryVerify(() => panel.inboxView !== null, 2000)
        const entries = visibleAll(panel.inboxView, "metadataEntry")
        const byKey = k => entries.find(m => m.key === k)
        compare(byKey("color_space").label, "Color space")
        compare(byKey("sampler").label, "Sampler")
        compare(byKey("123").label, "123", "a key with no letters as it is")
        compare(byKey("123").valueText, "<i>x</i>")
        compare(byKey("123").valueItem.textFormat, Text.PlainText)
        compare(byKey("123").link, null)
    }

    function test_gone_disables_writes() { // spec: APP-145; Review Focus 4
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const topic = "asset:" + ref("img_dock")
        const name = find(panel.assetView, "headerName")
        compare(name.text, "img_dock")
        checkWritesOn(info(panel))
        // In the trash.
        core.emit(topic, "event", {kind: "trashed", entry_id: "te_0011223344556677"})
        tryVerify(() => panel.detail.gone, 2000)
        const state = find(panel.assetView, "inspectorState")
        verify(state.visible)
        compare(state.text, "This asset is in the trash.")
        compare(name.text, "img_dock", "the header keeps the name")
        compare(findAll(info(panel), "tagChip").map(c => c.tag), ["sea", "dock"], "the tags read stay shown")
        compare(field(panel, "project").valueText, "sketchbook", "the fields read stay shown")
        const chips = checkWritesOff(info(panel), "This asset is in the trash.")
        compare(chips.length, 2)
        verify(!find(panel.assetView, "inspectorTryAgain").visible, "no Try again for a gone asset")
        compare(panel.canWrite, false)
        // edit() itself sends nothing while writes are off.
        verify(!panel.edit("rating", {rating: 2}), "edit() refuses")
        compare(open(core, "asset.mark").length, 0, "edit() sends nothing while gone")
        // No write by the keyboard either; the chip's link still works.
        chips[0].forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Delete)
        wait(50)
        compare(open(core, "asset.mark").length, 0, "Delete removes nothing while gone")
        keyClick(Qt.Key_Return)
        compare(lastShellCall(panel), {id: "browser", method: "setFilter", arg: {field: "tags", value: ["sea"]}, focus: true})
        clickItem(chips[1])
        compare(lastShellCall(panel).arg, {field: "tags", value: ["dock"]})
        // Renamed or moved.
        select(panel, [row("img_pier")])
        let get = nextCall(core, "asset.get")
        answer(core, get, Shapes.tool(Shapes.assetGetResult("sketchbook", "img_pier")))
        tryVerify(() => panel.detail.loaded && !panel.detail.gone, 2000)
        core.emit("asset:" + ref("img_pier"), "event", {kind: "moved", from: "sketchbook/img_pier", to: "harbor/img_pier"})
        tryVerify(() => panel.detail.gone, 2000)
        compare(find(panel.assetView, "inspectorState").text, "This asset was renamed or moved; select it again in the Asset browser.")
        compare(find(panel.assetView, "headerName").text, "img_pier")
        checkWritesOff(info(panel), "This asset was renamed or moved; select it again in the Asset browser.")
        // No longer exists: a read that answers asset.unknown.
        select(panel, [row("img_lost")])
        get = nextCall(core, "asset.get")
        answer(core, get, Shapes.refusal("asset.unknown", "No asset sketchbook/img_lost."))
        tryVerify(() => panel.detail.gone, 2000)
        compare(find(panel.assetView, "inspectorState").text, "This asset can't be found; it may have been renamed or removed.")
        compare(find(panel.assetView, "headerName").text, "img_lost", "the name from the ref")
        checkWritesOff(info(panel), "This asset can't be found; it may have been renamed or removed.")
        compare(walk.report(panel), [])
    }

    function test_failed_read_offers_try_again() { // spec: APP-145, APP-156
        const core = makeCore()
        const host = makePanel(core)
        // A first read that fails: nothing to write to.
        select(host.panel, [row("img_dock")])
        let get = nextCall(core, "asset.get")
        answer(core, get, Shapes.refusal("store.io", "The disk is busy."))
        const panel = host.panel
        tryVerify(() => panel.detail.error !== undefined, 2000)
        const state = find(panel.assetView, "inspectorState")
        compare(state.text, "Couldn't read the asset: The disk is busy.")
        verify(!find(info(panel), "ratingStars").enabled, "no read landed: no writes")
        const retry = find(panel.assetView, "inspectorTryAgain")
        verify(retry.visible)
        clickItem(retry)
        get = nextCall(core, "asset.get")
        answer(core, get, Shapes.tool(dockResult()))
        tryVerify(() => panel.detail.loaded && panel.detail.error === undefined, 2000)
        verify(!find(panel.assetView, "inspectorState").visible || find(panel.assetView, "inspectorState").text === "")
        verify(find(info(panel), "ratingStars").enabled)
        // A later read fails: what is shown stays, and writes stay on.
        core.emit("asset:" + ref("img_dock"), "event", {kind: "manifest"})
        get = nextCall(core, "asset.get")
        answer(core, get, Shapes.refusal("store.io", "The disk is busy."))
        tryVerify(() => panel.detail.error !== undefined, 2000)
        compare(find(panel.assetView, "inspectorState").text, "Couldn't read the asset: The disk is busy.")
        compare(find(panel.assetView, "headerName").text, "img_dock")
        verify(find(info(panel), "ratingStars").enabled, "a read landed before: writes stay")
    }

    function test_hostile_strings() { // spec: APP-156, ARCH-060; Review Focus 3
        const before = TestFiles.networkRequests()
        const core = makeCore()
        const host = makePanel(core)
        const markup = "<b>bold</b><img src=\"http://127.0.0.1:9/x.png\">"
        const rtl = "abc\u202Egnp.exe"
        const ctrl = "bell\u0007tab\tline\nend"
        const long = "y".repeat(10000)
        const hostile = [markup, rtl, ctrl, long]
        const result = dockResult({
            asset_id: markup + rtl, type: rtl, status: ctrl, tags: hostile,
            status_log: [{from: markup, to: rtl, by: ctrl + long, utc: "2026-11-01T09:05:00Z"}],
            uses: [{ref: markup + "@1.0.0", role: rtl, resolved: null}],
            used_by: [{ref: "sketchbook/" + rtl, kind: "input"}],
            files: [{path: long, state: ctrl}]})
        const panel = showAsset(host, "img_dock", result)
        const check = (item, where) => {
            const t = item.text
            verify(t.indexOf("\u202E") < 0 && t.indexOf("\u0007") < 0 && t.indexOf("\n") < 0,
                   where + ": no raw control or override: " + t.slice(0, 80))
            verify(t.length <= 2002, where + ": cut: " + t.length)
            if (item.textFormat !== undefined)
                compare(item.textFormat, Text.PlainText, where + " is plain text")
            const a = item.Accessible ? String(item.Accessible.name || "") : ""
            verify(a.indexOf("\u202E") < 0 && a.indexOf("\u0007") < 0, where + ": accessible name")
        }
        // The header and the Info tab, then the Links tab.
        const infoTexts = texts(panel.assetView)
        panel.showTab("links")
        const allTexts = infoTexts.concat(texts(panel.tabPage("links")))
        verify(allTexts.length > 20, "texts seen: " + allTexts.length)
        for (const t of allTexts)
            check(t, t.objectName || "a text")
        // Each hostile string is shown, not obeyed: the override as a marker, controls taken out.
        verify(allTexts.some(t => t.text.indexOf("⟨U+202E⟩") >= 0), "the override is shown")
        verify(allTexts.some(t => t.text.indexOf("belltabline") >= 0), "controls are taken out, the rest shown")
        verify(allTexts.some(t => t.text.indexOf("<b>bold</b>") >= 0), "markup is shown as written")
        // The header elides; its accessible name holds the whole (cut) text.
        const name = find(panel.assetView, "headerName")
        verify(name.elide !== Text.ElideNone)
        verify(name.Accessible.name.indexOf("<b>bold</b>") >= 0 && name.Accessible.name.indexOf("\u202E") < 0,
               name.Accessible.name)
        // Tags: chips' accessible names too.
        for (const chip of findAll(info(panel), "tagChip")) {
            verify(chip.text.indexOf("\u202E") < 0 && chip.text.length <= 200, "chip: " + chip.text.length)
            verify(String(chip.Accessible.name).indexOf("\u0007") < 0)
        }
        // A core error's words.
        core.emit("asset:" + ref("img_dock"), "event", {kind: "manifest"})
        const get = nextCall(core, "asset.get")
        answer(core, get, Shapes.refusal("store.io", markup + rtl + ctrl + long))
        tryVerify(() => panel.detail.error !== undefined, 2000)
        check(find(panel.assetView, "inspectorState"), "the error line")
        // Several selected: hostile values in the rows.
        select(panel, [row("img_a", {status: rtl, tags: [markup]}), row("img_b", {status: rtl, tags: [markup]})])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        for (const t of texts(panel.severalView))
            check(t, "several: " + (t.objectName || "a text"))
        // An Inbox item: its name and metadata.
        const entry = Shapes.inboxEntry("in_0011223344556677", markup + rtl,
                                        {metadata: {prompt: ctrl + long, model: rtl, untrusted: true}})
        select(panel, [Shapes.inboxListRow(entry)], {source: "inbox"})
        tryVerify(() => panel.inboxView !== null, 2000)
        for (const t of texts(panel.inboxView))
            check(t, "inbox: " + (t.objectName || "a text"))
        wait(300)
        compare(TestFiles.networkRequests(), before, "nothing loaded the <img>")
    }

    // Every control Tab reaches under `root`: a name, a role, the role `roles` names for its
    // objectName; and `order` (items) all in the chain, in that order.
    function checkChain(root, order, where) {
        const roles = {tagChip: Accessible.Button, tagField: Accessible.EditableText, ratingStars: Accessible.Slider,
                       labelDots: Accessible.List, presetSwitch: Accessible.ComboBox, statusLink: Accessible.Link,
                       ratingLink: Accessible.Link, labelLink: Accessible.Link, keepButton: Accessible.Button,
                       dismissButton: Accessible.Button, inspectorTryAgain: Accessible.Button}
        const chain = walk.tabChain(root)
        let seen = 0
        for (const item of chain) {
            if (!walk.interactiveKind(item))
                continue
            ++seen
            const a = LilShim.accessibleOf(item)
            verify(a.name && String(a.name).trim() !== "", where + ": a name for " + walk.describe(item, a))
            verify(a.role !== 0, where + ": a role for " + walk.describe(item, a))
            if (roles[item.objectName] !== undefined)
                compare(a.role, roles[item.objectName], where + ": the role of " + item.objectName)
            item.forceActiveFocus(Qt.TabFocusReason)
            verify(inViewport(item), where + ": in view when focused: " + walk.describe(item, a))
        }
        let last = -1
        for (const item of order) {
            const at = chain.indexOf(item)
            verify(at >= 0, where + ": in the tab chain: " + walk.describe(item, LilShim.accessibleOf(item)))
            verify(at > last, where + ": in order: " + walk.describe(item, LilShim.accessibleOf(item)))
            last = at
        }
        return seen
    }

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const host = makePanel(core)
        // Nothing selected.
        compare(walk.report(host.panel), [])
        // A status log longer than the view: each control focused must come into view.
        const log = []
        for (let i = 0; i < 20; ++i)
            log.push({from: "draft", to: "approved", by: "user", utc: "2026-11-01T09:05:00Z"})
        const panel = showAsset(host, "img_dock", dockResult({uses: [{ref: "img_rock@1.0.0", role: "reference",
                                                                       resolved: Shapes.resolvedSealed("sketchbook", "img_rock", "1.0.0")}],
                                                              used_by: [{ref: "sketchbook/img_port", kind: "input"}],
                                                              status_log: log}))
        compare(walk.report(panel), [])
        // The Info tab: the tab row, then the tags, the stars and their link, the dots and their link,
        // the preset switch, the field links and the status log's links, in that order.
        const page = info(panel)
        const tabs = find(panel.assetView, "inspectorTabs")
        const chips = findAll(page, "tagChip")
        compare(chips.length, 2)
        const infoOrder = [tabs.itemAt(0), tabs.itemAt(1), chips[0], chips[1], find(page, "tagField"),
                           find(page, "ratingStars"), find(page, "ratingLink"), find(page, "labelDots"),
                           find(page, "labelLink"), find(page, "presetSwitch"), field(panel, "project").link,
                           field(panel, "type").link, field(panel, "status").link]
                          .concat(visibleAll(page, "statusLink"))
        verify(checkChain(panel, infoOrder, "Info") >= infoOrder.length)
        compare(field(panel, "project").link.Accessible.role, Accessible.Link)
        for (const preset of ["file", "qa", "usage"]) {
            usePreset(panel, preset)
            compare(walk.report(panel), [], preset)
            checkChain(panel, [find(page, "presetSwitch")], preset)
        }
        // The Links tab: the tab row, then the uses' and used-by's links.
        panel.showTab("links")
        compare(walk.report(panel), [], "Links")
        const links = panel.tabPage("links")
        checkChain(panel, [tabs.itemAt(0), tabs.itemAt(1), visibleAll(links, "useEntry")[0].link,
                           visibleAll(links, "usedByEntry")[0].link], "Links")
        compare(visibleAll(links, "useEntry")[0].link.Accessible.role, Accessible.Link)
        // Disabled controls say why: the asset gone.
        panel.showTab("info")
        core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "te_0011223344556677"})
        tryVerify(() => panel.detail.gone, 2000)
        for (const name of ["tagField", "ratingStars", "labelDots"]) {
            const c = find(page, name)
            verify(!c.enabled && String(c.Accessible.description) !== "", name + " says why it is off")
        }
        for (const chip of findAll(page, "tagChip"))
            verify(String(chip.Accessible.description).indexOf("can't be removed") >= 0, chip.Accessible.description)
        compare(walk.report(panel), [], "gone")
        // Several selected: the tags, the field, the stars, the dots, then the shared links.
        select(panel, [row("img_a", {tags: ["sea"]}), row("img_b", {tags: ["sea"]})])
        tryVerify(() => panel.severalView !== null && panel.shared && panel.shared.count === 2, 2000)
        const view = panel.severalView
        compare(walk.report(panel), [], "several")
        checkChain(view, [findAll(view, "tagChip")[0], find(view, "tagField"), find(view, "ratingStars"),
                          find(view, "labelDots"), find(view, "shared_project").link, find(view, "shared_type").link],
                   "several")
        // The Inbox item: Keep, then Dismiss; once dismissed both off, each still described.
        const entry = Shapes.inboxEntry("in_00112233aabbccdd", "a.png")
        select(panel, [Shapes.inboxListRow(entry)], {source: "inbox"})
        tryVerify(() => panel.inboxView !== null, 2000)
        const inbox = panel.inboxView
        compare(walk.report(panel), [], "inbox")
        checkChain(inbox, [find(inbox, "keepButton"), find(inbox, "dismissButton")], "inbox")
        clickItem(find(inbox, "dismissButton"))
        answer(core, nextCall(core, "inbox.dismiss"), Shapes.dismissResult(["in_00112233aabbccdd"]))
        tryVerify(() => !find(inbox, "dismissButton").enabled, 2000)
        for (const name of ["keepButton", "dismissButton"])
            verify(String(find(inbox, name).Accessible.description) !== "", name + " is described")
        compare(walk.report(panel), [], "inbox dismissed")
    }
}
