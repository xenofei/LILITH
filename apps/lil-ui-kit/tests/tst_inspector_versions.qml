// The Inspector's Versions tab and its actions area (APP-113, CORE-177, CORE-154, CORE-157,
// CORE-170, APP-039, ARCH-060, CORE-034, APP-068; Appendix H "Moved and copied folders", "Restore as new
// version and version detail", "Trash an asset", "Deprecation", "Attribution", "Trust"; OD-10),
// on FakeCore's answers in the core's own shapes (CoreShapes.js), with a shell that records the
// open requests (ShellScene.shellStub). The panel runs in a window of its own.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ShellScene.js" as Scene

TestCase {
    id: tc
    name: "InspectorVersions"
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
            readonly property alias panel: panel
            readonly property alias outside: outside
            width: 420
            height: 900
            visible: true
            color: Theme.bg

            // A field of the window outside the panel.
            TextInput {
                id: outside
                width: 100
                height: 20
            }

            InspectorPanel {
                id: panel
                anchors.fill: parent
                core: host.core
                title: "Inspector"
            }
        }
    }

    // A confirmation card alone, as the Confirmations panel and the core's dialog show one.
    Component {
        id: cardComponent
        ConfirmationCard {
            width: 600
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

    function makePanel(core) {
        Thumbs.core = core
        const host = createTemporaryObject(hostComponent, tc, {core: core})
        verify(host, "the panel's window")
        host.panel.selection = selectionComponent.createObject(host)
        host.panel.shell = Scene.shellStub()
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the window is active")
        tryVerify(() => host.panel.height > 0, 5000, "the panel is laid out")
        host.panel.shown = true
        return host
    }

    function ref(id) {
        return ws + "sketchbook/" + id
    }

    function row(id) {
        return Shapes.listRow(Shapes.assetSummary("sketchbook", id))
    }

    function select(panel, rows) {
        const s = panel.selection
        s.refs = rows.map(r => r.ref)
        s.rows = rows
        s.active = rows.length > 0 ? rows[0].ref : ""
        s.source = "project:sketchbook"
        s.scope = "grid"
        s.selectionChanged()
    }

    function open(core, name) {
        return core.calls.filter(c => c.name === name && !answered[c.id] && core.cancelled.indexOf(c.id) < 0)
    }

    function answer(core, c, outcome) {
        answered[c.id] = true
        return core.respond(c.id, outcome)
    }

    function nextCall(core, name) {
        let c = null
        tryVerify(() => (c = open(core, name)[0] || null) !== null, 3000, name + " is asked")
        return c
    }

    // The asset `id` shown and read with `result`.
    function showAsset(host, id, result) {
        const panel = host.panel
        select(panel, [row(id)])
        const get = nextCall(host.core, "asset.get")
        compare(get.args.asset_id, id)
        answer(host.core, get, Shapes.tool(result))
        tryVerify(() => panel.detail.loaded && panel.canWrite, 2000, "the read is shown")
        return panel
    }

    // The asset of the list row `r` shown and read with `result`.
    function showRow(host, r, result) {
        const panel = host.panel
        select(panel, [r])
        answer(host.core, nextCall(host.core, "asset.get"), Shapes.tool(result))
        tryVerify(() => panel.detail.loaded && panel.canWrite, 2000, "the read is shown")
        return panel
    }

    // The fact group `name` of a confirmation card: {heading, values, more} as read (marks dropped).
    function factGroup(card, name) {
        const g = find(card, name)
        if (!g)
            return null
        const spoken = t => String(t).replace(/[\u200E\u2068\u2069]/g, "")
        const values = []
        for (let i = 0; i < g.valueItems.count; ++i)
            values.push(spoken(g.valueItems.itemAt(i).text))
        return {heading: spoken(g.headingItem.text), values: values, more: spoken(g.moreItem.text), group: g}
    }

    // The asset read again after an event on its topic, answered with `result`.
    function reread(host, id, result) {
        host.core.emit("asset:" + ref(id), "event", {kind: "manifest"})
        const get = nextCall(host.core, "asset.get")
        answer(host.core, get, Shapes.tool(result))
        tryVerify(() => host.panel.detail.loaded && open(host.core, "asset.get").length === 0, 2000)
        wait(0)
    }

    // img_dock with four versions: 1.1.0 (restored from 1.0.0, picked automatically), 1.0.0
    // (signed off by you), 0.2.0 (legacy) and 0.1.0 (legacy, its files in the cloud only).
    function dockResult(over) {
        const base = Shapes.assetGetResult("sketchbook", "img_dock")
        return Shapes.assetGetResult("sketchbook", "img_dock", Object.assign({
            versions: [Shapes.cloudOnlyVersion("sketchbook", "img_dock", "0.1.0"),
                       Shapes.legacyVersion("sketchbook", "img_dock", "0.2.0")].concat(base.versions)}, over || {}))
    }

    function versionsOf(result, extra) {
        return result.versions.concat(extra)
    }

    function versionsTab(panel) {
        panel.showTab("versions")
        tryVerify(() => panel.tabPage("versions") !== null, 2000, "the Versions tab is made")
        const tab = panel.tabPage("versions")
        tryVerify(() => tab.list.count === panel.detail.versions.rowCount(), 2000)
        return tab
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

    function texts(item, out) {
        const all = out || []
        if (!item || item.visible === false)
            return all
        if (String(item).startsWith("QQuickText(") || String(item).startsWith("QQuickText_QML"))
            all.push(item)
        for (let i = 0; i < item.children.length; ++i)
            texts(item.children[i], all)
        return all
    }

    function rows(tab) {
        tab.list.forceLayout()
        const out = []
        for (let i = 0; i < tab.list.count; ++i) {
            const item = tab.list.itemAtIndex(i)
            if (item)
                out.push(item)
        }
        return out
    }

    function clickItem(item) {
        verify(item, "an item to click")
        waitForRendering(item)
        mouseClick(item)
    }

    function lastShellCall(panel) {
        const calls = panel.shell.calls
        return calls.length > 0 ? JSON.parse(JSON.stringify(calls[calls.length - 1])) : null
    }

    function actions(panel) {
        verify(panel.actions, "the actions area is made")
        return panel.actions
    }

    function line(panel) {
        return find(actions(panel), "actionLine")
    }

    // The restore dialog opened from the tab's button for the current row, by the keyboard.
    function openRestore(tab) {
        tab.restoreButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => tab.restoreDialog.opened, 2000, "the dialog opens")
        return tab.restoreDialog
    }

    // ---- tests --------------------------------------------------------------------------------

    function test_versions_list() { // spec: APP-113, CORE-177, CORE-033
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        compare(panel.tabs.map(t => t.title), ["Info", "Versions", "Notes", "Links"])
        const tab = versionsTab(panel)
        compare(tab.objectName, "versionsTab")
        const r = rows(tab)
        compare(r.map(x => x.version), ["1.1.0", "1.0.0", "0.2.0", "0.1.0"], "newest first")
        // 1.1.0: its date, who signed it off, the version it was restored from and the mark.
        compare(r[0].titleText, "Version 1.1.0")
        compare(r[0].lines, ["2026-11-15", "Signed off by automatic pick", "Restored from version 1.0.0"])
        verify(r[0].approved, "1.1.0 is the approved version")
        compare(r[0].markText, "Approved")
        compare(LilShim.accessibleOf(r[0]).role, Accessible.ListItem)
        compare(r[0].Accessible.name, "Version 1.1.0, 2026-11-15, Signed off by automatic pick, "
                                      + "Restored from version 1.0.0, Approved")
        compare(r[1].lines, ["2026-11-01", "Signed off by you"])
        verify(!r[1].approved)
        compare(r[2].lines, ["No sign-off record."])
        compare(r[3].lines, ["No sign-off record.", "Its files are in the cloud only."])
        compare(r[3].Accessible.name, "Version 0.1.0, No sign-off record, Its files are in the cloud only")
        for (const t of texts(tab))
            compare(t.textFormat, Text.PlainText, "plain text: " + t.text)
        // The signers in words; an unknown one as it is.
        const signers = {user: "you", assistant: "the assistant", "claude-code": "Claude Code", cli: "the command line",
                         auto: "automatic pick", robot_7: "robot_7"}
        for (const by in signers) {
            const result = dockResult()
            result.candidate_runs[0].signed_off.by = by
            reread(host, "img_dock", result)
            tryCompare(rows(tab)[1], "lines", ["2026-11-01", "Signed off by " + signers[by]])
        }
        // No version.
        reread(host, "img_dock", dockResult({versions: [], approved_version: null}))
        tryCompare(tab.list, "count", 0)
        verify(find(tab, "versionsEmpty").visible)
        compare(find(tab, "versionsEmpty").text, "No sealed versions yet.")
    }

    function test_current_row() { // spec: APP-113, APP-156
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        compare(tab.currentVersion, "1.1.0", "the first row at first")
        tab.list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        compare(tab.currentVersion, "1.0.0")
        keyClick(Qt.Key_End)
        compare(tab.currentVersion, "0.1.0")
        keyClick(Qt.Key_Up)
        compare(tab.currentVersion, "0.2.0")
        keyClick(Qt.Key_Home)
        compare(tab.currentVersion, "1.1.0")
        clickItem(rows(tab)[1])
        compare(tab.currentVersion, "1.0.0", "a click makes a row current")
        compare(tab.list.currentIndex, 1)
        compare(rows(tab).map(r => !!r.Accessible.selected), [false, true, false, false], "the current row is selected")
        // A re-read that adds a version keeps the current row by its version.
        const more = dockResult()
        more.versions = more.versions.concat([{version: "1.2.0", ref: ref("img_dock") + "@1.2.0#sha256=" + "c".repeat(64),
                                              legacy: false}])
        reread(host, "img_dock", more)
        compare(rows(tab).map(x => x.version)[0], "1.2.0")
        compare(tab.currentVersion, "1.0.0", "kept across the re-read")
        compare(tab.list.currentIndex, 2)
        // A re-read that no longer lists it: the first row.
        const fewer = dockResult()
        fewer.versions = fewer.versions.filter(v => v.version !== "1.0.0")
        reread(host, "img_dock", fewer)
        compare(tab.currentVersion, "1.1.0", "falls back to the first row")
        compare(tab.list.currentIndex, 0)
        // Page Down still scrolls the tab: the list doesn't take it.
        const many = dockResult()
        for (let i = 0; i < 40; ++i)
            many.versions = many.versions.concat([Shapes.legacyVersion("sketchbook", "img_dock", "0.0." + (i + 1))])
        reread(host, "img_dock", many)
        // The tab lays out the new rows in its next polish pass; until then it can't scroll.
        tryVerify(() => tab.contentHeight > tab.height, 2000, "the rows are laid out")
        tab.list.forceActiveFocus(Qt.TabFocusReason)
        tab.contentY = 0
        keyClick(Qt.Key_PageDown)
        verify(tab.contentY > 0, "Page Down scrolls the tab")
        keyClick(Qt.Key_End)
        tryVerify(() => {
            const item = tab.list.currentItem
            const top = item.mapToItem(tab.contentItem, 0, 0).y
            return top >= tab.contentY && top + item.height <= tab.contentY + tab.height + 1
        }, 2000, "the current row is scrolled into view")
    }

    function test_buttons_for_sealed_legacy_and_cloud_only() { // spec: APP-113, CORE-177
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        const note = find(tab, "versionNote")
        // Sealed.
        verify(tab.compareButton.enabled && tab.restoreButton.enabled, "a sealed version offers both")
        verify(!note.visible)
        // Legacy.
        tab.setCurrent(2)
        compare(tab.currentVersion, "0.2.0")
        verify(tab.compareButton.enabled && tab.restoreButton.enabled, "a legacy version offers both")
        // Cloud-only.
        tab.setCurrent(3)
        compare(tab.currentVersion, "0.1.0")
        verify(!tab.compareButton.enabled && !tab.restoreButton.enabled, "a cloud-only version offers neither")
        verify(note.visible)
        compare(note.text, "Make its files available offline to compare or restore it.")
        // No other version to compare with: one sealed and one cloud-only.
        reread(host, "img_dock", dockResult({versions: [Shapes.cloudOnlyVersion("sketchbook", "img_dock", "0.1.0"),
                                                        Shapes.legacyVersion("sketchbook", "img_dock", "0.2.0")],
                                             approved_version: null}))
        tab.setCurrent(0)
        compare(tab.currentVersion, "0.2.0")
        verify(!tab.compareButton.enabled, "nothing to compare with")
        verify(tab.restoreButton.enabled)
        compare(note.text, "There is no other version to compare with.")
        // Restore is a write: off without the core.
        reread(host, "img_dock", dockResult())
        core.applyState({connection: "reconnecting"})
        tryVerify(() => !tab.restoreButton.enabled, 2000)
        verify(tab.restoreButton.requiresCore)
        verify(String(tab.restoreButton.Accessible.description) !== "", "it says why")
        verify(tab.compareButton.enabled, "Compare isn't a write")
        core.applyState({connection: "ready", workspace: {id: "0123456789abcdef", path: "D:/art/harbor"}})
    }

    function test_compare_with_opens_compare() { // spec: APP-113, APP-141
        const core = makeCore()
        const host = makePanel(core)
        // The browser names the approved version in its refs: the compare names the asset alone.
        const r = row("img_dock")
        r.ref = ref("img_dock") + "@1.1.0"
        const panel = showRow(host, r, dockResult())
        compare(panel.assetRef, ref("img_dock") + "@1.1.0")
        const tab = versionsTab(panel)
        tab.compareButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => tab.compareMenu.opened, 2000, "the menu opens")
        // The other versions that aren't cloud-only, newest first.
        const items = []
        for (let i = 0; i < tab.compareMenu.count; ++i)
            items.push(tab.compareMenu.itemAt(i))
        compare(items.map(i => i.text), ["Version 1.0.0", "Version 0.2.0"])
        // Escape closes it, the keyboard back on the button.
        keyClick(Qt.Key_Escape)
        tryVerify(() => !tab.compareMenu.visible, 2000)
        tryVerify(() => tab.compareButton.activeFocus, 2000, "the focus is back on the button")
        compare(panel.shell.calls.length, 0, "nothing opened")
        // From the keyboard: Down to the second, Return.
        keyClick(Qt.Key_Return)
        tryVerify(() => tab.compareMenu.opened, 2000)
        for (let i = 0; i < 3 && tab.compareMenu.currentIndex < 1; ++i)
            keyClick(Qt.Key_Down)
        compare(tab.compareMenu.currentIndex, 1)
        keyClick(Qt.Key_Return)
        tryVerify(() => panel.shell.calls.length === 1, 2000)
        compare(lastShellCall(panel), {id: "review", method: "compareVersions",
                                       arg: {ref: ws + "sketchbook/img_dock", versions: ["1.1.0", "0.2.0"]}, focus: true})
        // From another current row.
        tab.setCurrent(1)
        clickItem(tab.compareButton)
        tryVerify(() => tab.compareMenu.opened, 2000)
        compare(tab.compareMenu.itemAt(0).text, "Version 1.1.0")
        tab.compareMenu.itemAt(0).triggered()
        compare(lastShellCall(panel).arg, {ref: ws + "sketchbook/img_dock", versions: ["1.0.0", "1.1.0"]})
        // A re-read while the menu is open that adds a version and no longer lists the row it was
        // opened on: the menu's own row is the one compared.
        tab.setCurrent(1)
        clickItem(tab.compareButton)
        tryVerify(() => tab.compareMenu.opened, 2000)
        const other = dockResult()
        other.versions = other.versions.filter(v => v.version !== "1.0.0")
            .concat([{version: "1.2.0", ref: ref("img_dock") + "@1.2.0#sha256=" + "c".repeat(64), legacy: false}])
        reread(host, "img_dock", other)
        verify(tab.compareMenu.visible, "the menu stays open")
        compare(tab.currentVersion, "1.2.0", "the current row moved")
        compare(tab.compareMenu.itemAt(0).text, "Version 1.1.0")
        tab.compareMenu.itemAt(0).triggered()
        compare(lastShellCall(panel).arg, {ref: ws + "sketchbook/img_dock", versions: ["1.0.0", "1.1.0"]})
    }

    function test_a_reread_under_the_open_dialog() { // spec: CORE-177, APP-113
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.choice("major"))
        compare(dialog.choiceText("minor"), "Minor, 1.2.0")
        // Another version is signed off meanwhile, and the row the dialog was opened on is no
        // longer listed: the dialog keeps its version and bump, and its preview follows the read.
        const other = dockResult({approved_version: "2.0.0",
                                  next_versions: {major: "3.0.0", minor: "2.1.0", patch: "2.0.1"}})
        other.versions = other.versions.filter(v => v.version !== "1.0.0")
            .concat([{version: "2.0.0", ref: ref("img_dock") + "@2.0.0#sha256=" + "c".repeat(64), legacy: false}])
        reread(host, "img_dock", other)
        verify(dialog.visible, "the dialog stays open")
        compare(tab.currentVersion, "2.0.0", "the current row moved")
        compare(dialog.version, "1.0.0")
        compare(dialog.bump, "major", "the chosen bump stays chosen")
        compare(dialog.choiceText("minor"), "Minor, 2.1.0")
        compare(dialog.choiceText("major"), "Major, 3.0.0")
        clickItem(dialog.restoreButton)
        const c = nextCall(core, "asset.restore_version")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock", version: "1.0.0", bump: "major"})
        answer(core, c, Shapes.restoreResult("sketchbook", "img_dock", "3.0.0", "1.0.0"))
        tryVerify(() => !dialog.visible, 2000)
    }

    function test_gone_or_another_asset_closes_the_dialog_and_the_menu() { // spec: APP-145; Review Focus 4
        const core = makeCore()
        const host = makePanel(core)
        let panel = showAsset(host, "img_dock", dockResult())
        let tab = versionsTab(panel)
        tab.setCurrent(1)
        let dialog = openRestore(tab)
        core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "te_0011223344556677"})
        tryVerify(() => panel.detail.gone, 2000)
        tryVerify(() => !dialog.visible, 2000, "the dialog closes")
        let f = panel.Window.activeFocusItem
        verify(f && isInside(f, panel) && f.enabled !== false, "the keyboard is on a control of the panel that is on: " + f)
        compare(open(core, "asset.restore_version").length, 0, "nothing is sent")
        // The helper itself sends nothing for a gone asset.
        compare(panel.actions.run("asset.deprecate", {deprecated: true}, {}), false)
        compare(open(core, "asset.deprecate").length, 0)
        // The Compare menu.
        panel = showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        tab = versionsTab(panel)
        clickItem(tab.compareButton)
        tryVerify(() => tab.compareMenu.opened, 2000)
        core.emit("asset:" + ref("img_pier"), "event", {kind: "trashed", entry_id: "te_0011223344556678"})
        tryVerify(() => panel.detail.gone, 2000)
        tryVerify(() => !tab.compareMenu.visible, 2000, "the menu closes")
        const calls = panel.shell.calls.length
        tab.compareWith("1.1.0")
        compare(panel.shell.calls.length, calls, "nothing opens for a gone asset")
        f = panel.Window.activeFocusItem
        verify(f && isInside(f, panel) && f.enabled !== false, "the keyboard stays in the panel")
        // Another asset shown with either open: both close.
        panel = showAsset(host, "img_dock", dockResult())
        tab = versionsTab(panel)
        dialog = openRestore(tab)
        select(panel, [row("img_port")])
        tryVerify(() => !dialog.visible, 2000, "the dialog closes for another asset")
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
        tryVerify(() => panel.canWrite, 2000)
        clickItem(tab.compareButton)
        tryVerify(() => tab.compareMenu.opened, 2000)
        select(panel, [row("img_dock")])
        tryVerify(() => !tab.compareMenu.visible, 2000, "the menu closes for another asset")
        f = panel.Window.activeFocusItem
        verify(f && isInside(f, panel) && f.enabled !== false, "the keyboard stays in the panel")
    }

    function isInside(item, root) {
        for (let p = item; p; p = p.parent) {
            if (p === root)
                return true
        }
        return false
    }

    function test_focus_after_an_answer() { // spec: APP-156
        const core = makeCore()
        const host = makePanel(core)
        const edits = [Shapes.humanEdit("source/a.psd", {date: "2026-11-01"}),
                       Shapes.humanEdit("source/b.psd", {date: "2026-11-02"})]
        const panel = showAsset(host, "img_dock", dockResult({human_edits: edits,
                                                              repair: Shapes.repairMoved("harbor/img_old", "sketchbook/img_dock"),
                                                              needs_repair: true}))
        const a = actions(panel)
        // Deprecate from the keyboard: back on the button with the answer.
        const deprecate = find(a, "deprecateButton")
        deprecate.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const c = nextCall(core, "asset.deprecate")
        verify(!deprecate.enabled)
        answer(core, c, Shapes.deprecated("deprecated"))
        tryVerify(() => deprecate.activeFocus, 2000, "back on Deprecate")
        // Accept move: the button goes with the re-read; the next control of the area takes it.
        const repair = find(a, "repairButton")
        repair.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        answer(core, nextCall(core, "asset.accept_move"), Shapes.acceptMoveResult("sketchbook", "img_dock", "harbor/img_old"))
        tryVerify(() => repair.activeFocus, 2000, "back on Accept move")
        reread(host, "img_dock", dockResult({human_edits: edits}))
        verify(!repair.visible)
        tryVerify(() => deprecate.activeFocus, 2000, "on the next button of the area")
        // This was an AI edit: the newest entry's button, then the re-read takes it away.
        const tab = versionsTab(panel)
        let buttons = visibleAll(tab, "handEdit").map(e => e.aiButton)
        compare(buttons.map(b => b.visible), [true, true])
        buttons[0].forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const ai = nextCall(core, "app/asset.ai_edit")
        compare(ai.args.path, "source/b.psd")
        answer(core, ai, Shapes.aiEditResult(edits[1]))
        tryVerify(() => buttons[0].activeFocus, 2000, "back on the button")
        const relabelled = [edits[0], Object.assign({}, edits[1], {actor: {kind: "claude_code"}, relabelled: {utc: "x"}})]
        reread(host, "img_dock", dockResult({human_edits: relabelled}))
        tryVerify(() => !buttons[0].visible, 2000)
        tryVerify(() => buttons[1].activeFocus, 2000, "on the section's next button")
        // The last one: the list takes it.
        keyClick(Qt.Key_Return)
        answer(core, nextCall(core, "app/asset.ai_edit"), Shapes.aiEditResult(edits[0]))
        tryVerify(() => buttons[1].activeFocus, 2000)
        reread(host, "img_dock", dockResult({human_edits: [Object.assign({}, edits[0], {actor: {kind: "claude_code"},
                                                                                         relabelled: {utc: "y"}}),
                                                           relabelled[1]]}))
        tryVerify(() => tab.list.activeFocus, 2000, "the version list")
    }

    // The panel shown again after it was hidden: the read it makes then answered.
    function showPanel(host, result) {
        host.panel.visible = true
        answer(host.core, nextCall(host.core, "asset.get"), Shapes.tool(result || dockResult()))
        tryVerify(() => host.panel.canWrite && open(host.core, "asset.get").length === 0, 2000, "the read is shown")
        wait(50)
    }

    function test_the_keyboard_left_where_the_user_put_it() { // spec: APP-156
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        const deprecate = find(actions(panel), "deprecateButton")
        const tabRow = find(panel.assetView, "inspectorTabs")
        // The keyboard on the tab row, the panel hidden, a field outside takes the keyboard, the
        // panel shown again: it stays in the field.
        panel.focusTabs()
        tryVerify(() => isInside(host.activeFocusItem, tabRow), 2000, "on the tab row")
        panel.visible = false
        host.outside.forceActiveFocus()
        keyClick(Qt.Key_E)
        showPanel(host)
        verify(host.outside.activeFocus, "the keyboard stays in the field: " + host.activeFocusItem)
        keyClick(Qt.Key_F)
        compare(host.outside.text, "ef")
        // The same with an action out, answered once the panel is back.
        host.outside.text = ""
        deprecate.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        let c = nextCall(core, "asset.deprecate")
        panel.visible = false
        host.outside.forceActiveFocus()
        showPanel(host)
        verify(host.outside.activeFocus, "in the field with the panel back: " + host.activeFocusItem)
        answer(core, c, Shapes.deprecated("deprecated"))
        tryVerify(() => deprecate.enabled, 2000)
        wait(50)
        verify(host.outside.activeFocus, "in the field after the answer: " + host.activeFocusItem)
        // An answer while the panel is hidden, the field taking the keyboard after it or before:
        // the keyboard stays in the field, the panel shown again or not.
        deprecate.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        c = nextCall(core, "asset.deprecate")
        panel.visible = false
        answer(core, c, Shapes.deprecated("deprecated"))
        tryVerify(() => deprecate.enabled, 2000)
        wait(50)
        host.outside.forceActiveFocus()
        showPanel(host)
        verify(host.outside.activeFocus, "in the field: " + host.activeFocusItem)
        deprecate.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        c = nextCall(core, "asset.deprecate")
        panel.visible = false
        host.outside.forceActiveFocus()
        answer(core, c, Shapes.deprecated("deprecated"))
        tryVerify(() => deprecate.enabled, 2000)
        wait(50)
        verify(host.outside.activeFocus, "the answer while hidden leaves the field: " + host.activeFocusItem)
        showPanel(host)
        verify(host.outside.activeFocus, "in the field: " + host.activeFocusItem)
        keyClick(Qt.Key_G)
        compare(host.outside.text, "g")
        // Moved by the user to another control of the Inspector while a call is out: left there.
        deprecate.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        c = nextCall(core, "asset.deprecate")
        tab.list.forceActiveFocus(Qt.TabFocusReason)
        answer(core, c, Shapes.deprecated("deprecated"))
        tryVerify(() => deprecate.enabled, 2000)
        wait(50)
        verify(tab.list.activeFocus, "left on the version list: " + host.activeFocusItem)
        // The plain case: back on the button.
        deprecate.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        answer(core, nextCall(core, "asset.deprecate"), Shapes.deprecated("deprecated"))
        tryVerify(() => deprecate.activeFocus, 2000, "back on Deprecate")
    }

    function test_an_answer_while_the_asset_is_gone() { // spec: APP-145; Review Focus 4
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        const deprecate = find(a, "deprecateButton")
        const refusal = Shapes.refusal("status.invalid_transition", "That status change isn't allowed.")
        const trash = n => {
            core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "te_001122334455667" + n})
            tryVerify(() => panel.detail.gone, 2000, "the asset is gone")
        }
        const back = () => {
            reread(host, "img_dock", dockResult())
            tryVerify(() => !panel.detail.gone && panel.canWrite && a.visible, 2000, "the asset is back")
        }
        // The line is cleared when the asset goes, and doesn't come back with it.
        clickItem(deprecate)
        answer(core, nextCall(core, "asset.deprecate"), Shapes.deprecated("deprecated"))
        tryCompare(line(panel), "text", "Deprecated.")
        trash(1)
        compare(line(panel).text, "", "cleared when the asset goes")
        back()
        compare(line(panel).text, "", "no old line with the asset back")
        // A failure that comes while the asset is gone: the panel's line, the asset named; it is
        // read on the Info tab.
        const tab = versionsTab(panel)
        clickItem(deprecate)
        const c = nextCall(core, "asset.deprecate")
        trash(2)
        answer(core, c, refusal)
        tryCompare(panel, "editError", "img_dock: That status change isn't allowed.")
        compare(line(panel).text, "")
        panel.showTab("info")
        tryVerify(() => visibleAll(panel.assetView, "editError").length === 1, 2000, "the Info tab's line is shown")
        compare(visibleAll(panel.assetView, "editError")[0].text, "img_dock: That status change isn't allowed.")
        // A restore out when the asset goes: the dialog closes, and its failure goes there too.
        back()
        panel.editError = ""
        panel.showTab("versions")
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        const r = nextCall(core, "asset.restore_version")
        trash(3)
        tryVerify(() => !dialog.visible, 2000)
        answer(core, r, Shapes.restoreVersionExists("img_dock", "1.2.0"))
        tryVerify(() => panel.editError.indexOf("img_dock: Version 1.0.0 wasn't restored: Version 1.2.0") === 0, 2000, panel.editError)
        compare(line(panel).text, "")
        // A success while the asset is gone says nothing, then or with the asset back.
        back()
        panel.editError = ""
        clickItem(deprecate)
        const d = nextCall(core, "asset.deprecate")
        trash(4)
        answer(core, d, Shapes.deprecated("deprecated"))
        tryVerify(() => deprecate.enabled || !a.busy, 2000)
        wait(50)
        compare(line(panel).text, "")
        compare(panel.editError, "")
        back()
        compare(line(panel).text, "", "nothing with the asset back")
    }

    // The shell stand-in hides the Inspector when it brings Jobs or Confirmations forward, as the
    // Default layout's tab group does.
    function tabGroup(host) {
        const shell = host.panel.shell
        const record = shell.openPanelOn
        shell.openPanelOn = (id, method, arg, focus) => {
            record(id, method, arg, focus)
            if (id === "confirmations" || id === "jobs")
                host.panel.visible = false
        }
    }

    function test_answers_while_the_inspector_is_behind() { // spec: APP-145, CORE-177, CORE-157
        const core = makeCore()
        const host = makePanel(core)
        tabGroup(host)
        const full = dockResult({human_edits: [Shapes.humanEdit("source/a.psd")],
                                 trust: {"a.png": Shapes.trustRecord("untrusted")},
                                 repair: Shapes.repairMoved("harbor/img_old", "sketchbook/img_dock"),
                                 needs_repair: true})
        const panel = showAsset(host, "img_dock", full)
        const a = actions(panel)
        const tab = versionsTab(panel)
        // A restore answered while the Inspector is behind: the dialog closes, the line says it,
        // and the new version becomes current once a read lists it.
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        const r = nextCall(core, "asset.restore_version")
        panel.visible = false
        answer(core, r, Shapes.restoreResult("sketchbook", "img_dock", "2.0.0", "1.0.0"))
        tryVerify(() => !dialog.visible, 2000, "the dialog closes")
        compare(line(panel).text, "Restored version 1.0.0 as version 2.0.0.")
        const listed = JSON.parse(JSON.stringify(full))
        listed.versions = listed.versions.concat([{version: "2.0.0", legacy: false,
                                                   ref: ref("img_dock") + "@2.0.0#sha256=" + "e".repeat(64)}])
        showPanel(host, listed)
        compare(tab.currentVersion, "2.0.0", "the new version is current")
        verify(!dialog.visible, "no second Restore to press")
        compare(core.calls.filter(x => x.name === "asset.restore_version").length, 1, "one restore sent")
        // Move to trash: Confirmations comes forward over the Inspector; denied, then expired.
        const trash = find(a, "trashButton")
        mouseClick(trash)
        let t = nextCall(core, "asset.trash")
        answer(core, t, Shapes.pendingConfirmation("cf_00112233aabbccdd", "rt_1"))
        tryCompare(line(panel), "text", "Waiting for your confirmation.")
        verify(!panel.visible, "the Inspector is behind")
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_00112233aabbccdd", state: "denied"}})
        tryCompare(line(panel), "text", "Not moved to the trash.")
        verify(trash.enabled, "the buttons are on again")
        compare(panel.editError, "")
        showPanel(host, full)
        compare(line(panel).text, "Not moved to the trash.")
        verify(line(panel).visible)
        mouseClick(trash)
        t = nextCall(core, "asset.trash")
        answer(core, t, Shapes.pendingConfirmation("cf_00112233aabbccde", "rt_2"))
        tryVerify(() => !panel.visible, 2000)
        core.emit("confirmations", "event", {kind: "expired", confirmation: {id: "cf_00112233aabbccde", state: "expired"}})
        tryCompare(line(panel), "text", "The confirmation ran out: nothing was moved.")
        verify(trash.enabled)
        compare(panel.editError, "")
        showPanel(host, full)
        // Each other action answered while behind: said on the actions line. (Clicked without
        // waiting for a frame: nothing changes on screen after the panel is back.)
        const behind = (button, name, result, words) => {
            mouseClick(find(a, button))
            const c = nextCall(core, name)
            panel.visible = false
            answer(core, c, result)
            tryCompare(line(panel), "text", words)
            compare(panel.editError, "")
            showPanel(host, full)
            compare(line(panel).text, words)
        }
        behind("deprecateButton", "asset.deprecate", Shapes.deprecated("deprecated"), "Deprecated.")
        behind("trustButton", "app/asset.trust", Shapes.trustResult(["a.png"]), "Marked 1 file as trusted.")
        behind("repairButton", "asset.accept_move", Shapes.acceptMoveResult("sketchbook", "img_dock", "harbor/img_old"),
               "Move accepted.")
        panel.showTab("versions")
        const ai = visibleAll(tab, "handEdit")[0].aiButton
        mouseClick(ai)
        const c = nextCall(core, "app/asset.ai_edit")
        panel.visible = false
        answer(core, c, Shapes.aiEditResult(Shapes.humanEdit("source/a.psd")))
        tryCompare(line(panel), "text", "Recorded as an AI edit.")
        compare(panel.editError, "")
    }

    function test_failures_for_an_asset_no_longer_held_while_behind() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        let panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        const refusal = Shapes.refusal("status.invalid_transition", "That status change isn't allowed.")
        // Sent for img_dock; the Inspector then holds img_pier, behind another tab, when the
        // failure comes: on the actions line with img_dock's id, read when it comes forward.
        mouseClick(find(a, "deprecateButton"))
        let c = nextCall(core, "asset.deprecate")
        panel = showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        panel.visible = false
        answer(core, c, refusal)
        tryCompare(line(panel), "text", "img_dock: That status change isn't allowed.")
        compare(panel.editError, "")
        showPanel(host, Shapes.assetGetResult("sketchbook", "img_pier"))
        compare(line(panel).text, "img_dock: That status change isn't allowed.")
        verify(line(panel).visible && line(panel).warning)
        // Holding nothing (no asset mode), behind: the panel's `editError`, as in front.
        mouseClick(find(a, "deprecateButton"))
        c = nextCall(core, "asset.deprecate")
        select(panel, [])
        compare(panel.mode, "none")
        panel.visible = false
        answer(core, c, refusal)
        tryCompare(panel, "editError", "img_pier: That status change isn't allowed.")
        compare(line(panel).text, "")
        panel.visible = true
        compare(visibleAll(panel, "editError").map(t => t.text), ["img_pier: That status change isn't allowed."])
    }

    function test_identical_hand_edits_keep_their_own_rows() { // spec: APP-113, CORE-034; OD-10
        const core = makeCore()
        const host = makePanel(core)
        const twin = () => Shapes.humanEdit("source/same.psd", {sha256: "7".repeat(64), date: "2026-11-21"})
        const panel = showAsset(host, "img_dock", dockResult({human_edits: [twin(), twin()]}))
        const tab = versionsTab(panel)
        let shown = visibleAll(tab, "handEdit")
        compare(shown.length, 2)
        const newer = shown[0]
        const older = shown[1]
        verify(newer.key !== older.key, "each has a key of its own")
        older.aiButton.forceActiveFocus(Qt.TabFocusReason)
        // A third identical entry arrives, the newest: each row keeps its delegate, one place down.
        reread(host, "img_dock", dockResult({human_edits: [twin(), twin(), twin()]}))
        shown = visibleAll(tab, "handEdit")
        compare(shown.length, 3)
        verify(shown[1] === newer, "the newer twin keeps its delegate")
        verify(shown[2] === older, "the older twin keeps its delegate")
        verify(older.aiButton.activeFocus, "the keyboard stays on its button: " + host.activeFocusItem)
        // Its button sends once, with its values.
        keyClick(Qt.Key_Space)
        const c = nextCall(core, "app/asset.ai_edit")
        compare(c.args.path, "source/same.psd")
        compare(c.args.sha256, "7".repeat(64))
        answer(core, c, Shapes.aiEditResult(twin()))
        tryVerify(() => !actions(panel).busy, 2000)
        wait(50)
        compare(core.calls.filter(x => x.name === "app/asset.ai_edit").length, 1, "sent once")
    }

    function test_coming_back_to_a_trash_that_waits() { // spec: CORE-157, APP-145
        const core = makeCore()
        const host = makePanel(core)
        let panel = showAsset(host, "img_dock", dockResult())
        clickItem(find(actions(panel), "trashButton"))
        answer(core, nextCall(core, "asset.trash"), Shapes.pendingConfirmation("cf_00112233aabbccdd", "rt_1"))
        tryCompare(line(panel), "text", "Waiting for your confirmation.")
        panel = showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        compare(line(panel).text, "", "not for another asset")
        panel = showAsset(host, "img_dock", dockResult())
        compare(line(panel).text, "Waiting for your confirmation.", "said again for the asset it waits for")
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_00112233aabbccdd", state: "denied"}})
        tryCompare(line(panel), "text", "Not moved to the trash.")
    }

    // `n` hand edits, the i-th with its own path and sha256.
    function editsOf(n) {
        const out = []
        for (let i = 0; i < n; ++i)
            out.push(Shapes.humanEdit("source/f" + i + ".png", {sha256: String(i).padStart(64, "0")}))
        return out
    }

    function scrollTo(tab, item) {
        const top = item.mapToItem(tab.contentItem, 0, 0).y
        tab.contentY = Math.max(0, Math.min(tab.contentHeight - tab.height, top - 10))
    }

    function test_hand_edits_keep_their_entries() { // spec: APP-113, CORE-034, APP-156; OD-10
        const core = makeCore()
        const host = makePanel(core)
        let edits = editsOf(52)
        const panel = showAsset(host, "img_dock", dockResult({human_edits: edits}))
        const tab = versionsTab(panel)
        // Over 50: a new entry under the keyboard; Space sends the focused entry's own values.
        let shown = visibleAll(tab, "handEdit")
        compare(shown[3].pathText, "source/f48.png")
        const b = shown[3].aiButton
        b.forceActiveFocus(Qt.TabFocusReason)
        edits = edits.concat([Shapes.humanEdit("source/new.png", {sha256: "9".repeat(64)})])
        reread(host, "img_dock", dockResult({human_edits: edits}))
        shown = visibleAll(tab, "handEdit")
        compare(shown.length, 50)
        compare(shown[0].pathText, "source/new.png")
        verify(b.activeFocus, "the keyboard stays on the button: " + host.activeFocusItem)
        verify(shown[4].aiButton === b, "the button stays with its entry")
        compare(shown[4].pathText, "source/f48.png")
        keyClick(Qt.Key_Space)
        let c = nextCall(core, "app/asset.ai_edit")
        compare(c.args.path, "source/f48.png")
        compare(c.args.sha256, "48".padStart(64, "0"))
        answer(core, c, Shapes.aiEditResult(edits[48]))
        tryVerify(() => !actions(panel).busy, 2000)
        // A new entry between a mouse press and its release: the pressed entry's values.
        shown = visibleAll(tab, "handEdit")
        const pressed = shown[1]
        compare(pressed.pathText, "source/f51.png")
        scrollTo(tab, pressed.aiButton)
        waitForRendering(pressed.aiButton)
        mousePress(pressed.aiButton)
        edits = edits.concat([Shapes.humanEdit("source/newer.png", {sha256: "8".repeat(64)})])
        reread(host, "img_dock", dockResult({human_edits: edits}))
        verify(visibleAll(tab, "handEdit")[2] === pressed, "the pressed entry keeps its place in the list")
        mouseRelease(pressed.aiButton)
        c = nextCall(core, "app/asset.ai_edit")
        compare(c.args.path, "source/f51.png")
        compare(c.args.sha256, "51".padStart(64, "0"))
        answer(core, c, Shapes.aiEditResult(edits[51]))
        tryVerify(() => !actions(panel).busy, 2000)
        // An entry no longer listed at the click: nothing is sent, and the line says so.
        const old = visibleAll(tab, "handEdit")[49]
        const key = old.key
        const edit = JSON.parse(JSON.stringify(old.edit))
        reread(host, "img_dock", dockResult({human_edits: edits.slice(10)}))
        verify(visibleAll(tab, "handEdit").every(e => e.key !== key), "it went from the list")
        const before = core.calls.length
        tab.markAiEdit(key, edit)
        compare(core.calls.length, before, "nothing is sent")
        compare(line(panel).text, "That hand edit isn't listed any more.")
        // Under 50: a new entry keeps the keyboard on the button.
        edits = editsOf(4)
        reread(host, "img_dock", dockResult({human_edits: edits}))
        shown = visibleAll(tab, "handEdit")
        const held = shown[1].aiButton
        held.forceActiveFocus(Qt.TabFocusReason)
        reread(host, "img_dock", dockResult({human_edits: edits.concat([Shapes.humanEdit("source/new.png",
                                                                                          {sha256: "9".repeat(64)})])}))
        wait(50)
        shown = visibleAll(tab, "handEdit")
        compare(shown.length, 5)
        verify(held.activeFocus, "the keyboard stays on the button: " + host.activeFocusItem)
        verify(shown[2].aiButton === held, "the same button")
        compare(shown[2].pathText, "source/f2.png")
    }

    function test_a_reread_that_takes_the_held_button_gives_the_list() { // spec: APP-156
        const core = makeCore()
        const host = makePanel(core)
        const edits = editsOf(3)
        const panel = showAsset(host, "img_dock", dockResult({human_edits: edits}))
        const tab = versionsTab(panel)
        const entry = visibleAll(tab, "handEdit")[1]
        const path = entry.pathText
        const held = entry.aiButton
        held.forceActiveFocus(Qt.TabFocusReason)
        verify(held.activeFocus)
        // The re-read takes that entry away, its button with it (out of the tree).
        reread(host, "img_dock", dockResult({human_edits: edits.filter(e => e.path !== path)}))
        compare(visibleAll(tab, "handEdit").length, 2)
        verify(visibleAll(tab, "handEdit").every(e => e.pathText !== path))
        tryVerify(() => tab.list.activeFocus, 2000,
                  "the version list (the tab's focusAfter), not the tab row: " + host.activeFocusItem)
    }

    function test_restore_follows_can_write_and_one_send_at_a_time() { // spec: CORE-177, APP-145
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        // The panel can't write (shown again, its read not in yet): Restore is off and says why.
        panel.visible = false
        panel.visible = true
        tryVerify(() => !panel.canWrite, 2000, "no write before the read lands")
        verify(dialog.visible)
        verify(panel.writeBlock !== "", panel.writeBlock)
        verify(!dialog.restoreButton.enabled, "Restore is off")
        compare(dialog.restoreButton.Accessible.description, panel.writeBlock)
        compare(dialog.errorItem.text, panel.writeBlock)
        verify(dialog.errorItem.visible)
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
        tryVerify(() => panel.canWrite && dialog.restoreButton.enabled, 2000, "on again")
        compare(dialog.errorItem.text, "")
        // Two sends in the same turn, the area's and the tab's: the second sends nothing and the
        // dialog says why.
        actions(panel).toggleDeprecated()
        tab.restore("1.0.0", "minor")
        compare(core.calls.filter(x => x.name === "asset.deprecate").length, 1)
        compare(core.calls.filter(x => x.name === "asset.restore_version").length, 0, "one action at a time")
        compare(dialog.error, "Waiting for the answer to the last action.")
        answer(core, nextCall(core, "asset.deprecate"), Shapes.deprecated("deprecated"))
        tryVerify(() => dialog.restoreButton.enabled, 2000)
        // A restore failure for an asset no longer shown names the version asked.
        clickItem(dialog.restoreButton)
        const r = nextCall(core, "asset.restore_version")
        showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        tryVerify(() => !dialog.visible, 2000)
        answer(core, r, Shapes.restoreVersionExists("img_dock", "1.2.0"))
        tryCompare(line(panel), "text", "img_dock: Version 1.0.0 wasn't restored: Version 1.2.0 of `img_dock` has a "
                                        + "folder already; confirm another bump. The folder: `v1.2.0/`")
    }

    Component {
        id: otherWindowComponent
        // A window of its own (no transient parent), so taking the focus makes the panel's inactive.
        Window {
            transientParent: null
            width: 120
            height: 80
            visible: true
        }
    }

    function test_no_keyboard_given_while_the_window_is_not_active() { // spec: APP-156
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult({repair: Shapes.repairMoved("harbor/img_old", "sketchbook/img_dock"),
                                                              needs_repair: true}))
        const a = actions(panel)
        const repair = find(a, "repairButton")
        const deprecate = find(a, "deprecateButton")
        // Accept move from the keyboard; a re-read takes the button away while the call is out, so
        // at the answer the keyboard would go to the next button, Deprecate.
        repair.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const c = nextCall(core, "asset.accept_move")
        reread(host, "img_dock", dockResult())
        verify(!repair.visible)
        // Stands in for a snapshot taken as the window lost the focus (no focus item then), the
        // one case where the focus item alone doesn't tell.
        a._movedTo = null
        const other = createTemporaryObject(otherWindowComponent, tc)
        other.requestActivate()
        tryVerify(() => other.active && !host.active && host.activeFocusItem === null, 5000, "another window is active")
        answer(core, c, Shapes.acceptMoveResult("sketchbook", "img_dock", "harbor/img_old"))
        tryVerify(() => !a.busy, 2000)
        wait(50)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        wait(50)
        verify(!deprecate.activeFocus, "nothing was given while the window wasn't active: " + host.activeFocusItem)
    }

    function test_restore_text_says_open_takes_stay_open() { // spec: CORE-177; OD-18
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        compare(dialog.version, "1.0.0")
        compare(dialog.title, "Restore version 1.0.0 as a new version")
        compare(dialog.text, "A copy of version 1.0.0 is sealed as a new version. No version is changed or removed. "
                             + "Open takes stay open.")
        verify(dialog.text.endsWith("Open takes stay open."))
        compare(dialog.textItem.textFormat, Text.PlainText)
        // The bump: minor at first; each choice shows the version it gives (an approved version).
        compare(dialog.bump, "minor")
        compare(dialog.choiceText("major"), "Major, 2.0.0")
        compare(dialog.choiceText("minor"), "Minor, 1.2.0")
        compare(dialog.choiceText("patch"), "Patch, 1.1.1")
        compare(LilShim.accessibleOf(dialog.choice("minor")).role, Accessible.RadioButton)
        verify(dialog.choice("minor").Accessible.checked)
        compare(walk.report(dialog.contentItem), [])
        // Escape closes it, the keyboard back on the button.
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
        tryVerify(() => tab.restoreButton.activeFocus, 2000, "the focus is back on the button")
        // With no approved version, a choice shows its name alone.
        reread(host, "img_dock", dockResult({approved_version: null}))
        const again = openRestore(tab)
        compare(again.choiceText("minor"), "Minor")
        compare(again.choiceText("major"), "Major")
        clickItem(again.cancelButton)
        tryVerify(() => !again.visible, 2000)
        tryVerify(() => tab.restoreButton.activeFocus, 2000, "Cancel gives the focus back too")
        compare(open(core, "asset.restore_version").length, 0, "nothing sent")
    }

    function test_restore_sends_bump_and_selects_the_new_version() { // spec: CORE-177, APP-113
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        // The dialog sits in the panel's window.
        compare(dialog.parent, panel.Window.window.contentItem)
        clickItem(dialog.choice("major"))
        compare(dialog.bump, "major")
        clickItem(dialog.restoreButton)
        const c = nextCall(core, "asset.restore_version")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock", version: "1.0.0", bump: "major"})
        // While it is out the dialog's controls are off, and a second click sends nothing.
        verify(!dialog.restoreButton.enabled && !dialog.choice("minor").enabled && !dialog.cancelButton.enabled)
        mouseClick(dialog.restoreButton)
        compare(core.calls.filter(x => x.name === "asset.restore_version").length, 1)
        answer(core, c, Shapes.restoreResult("sketchbook", "img_dock", "2.0.0", "1.0.0", ["The thumbnail cache wasn't updated."]))
        tryVerify(() => !dialog.visible, 2000, "success closes the dialog")
        compare(line(panel).text, "Restored version 1.0.0 as version 2.0.0. The thumbnail cache wasn't updated.")
        compare(line(panel).textFormat, Text.PlainText)
        // The re-read lists 2.0.0: it becomes the current row.
        const result = dockResult({approved_version: "2.0.0"})
        result.versions = result.versions.concat([{version: "2.0.0", ref: ref("img_dock") + "@2.0.0#sha256=" + "e".repeat(64),
                                                  legacy: false}])
        reread(host, "img_dock", result)
        compare(tab.currentVersion, "2.0.0", "the new version is current")
        compare(tab.list.currentIndex, 0)
        // A re-read before the answer: the answer selects it at once.
        tab.setCurrent(1)
        const d2 = openRestore(tab)
        clickItem(d2.restoreButton)
        const c2 = nextCall(core, "asset.restore_version")
        compare(c2.args.bump, "minor", "minor at each open")
        compare(c2.args.version, "1.1.0")
        const later = dockResult({approved_version: "2.1.0"})
        later.versions = result.versions.concat([{version: "2.1.0", ref: ref("img_dock") + "@2.1.0#sha256=" + "e".repeat(64),
                                                 legacy: false}])
        reread(host, "img_dock", later)
        answer(core, c2, Shapes.restoreResult("sketchbook", "img_dock", "2.1.0", "1.1.0"))
        tryCompare(tab, "currentVersion", "2.1.0")
        compare(line(panel).text, "Restored version 1.1.0 as version 2.1.0.")
    }

    function test_errors_in_use_not_needed_version_exists() { // spec: CORE-157, CORE-154, CORE-177
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult({repair: Shapes.repairMoved("harbor/img_old", "sketchbook/img_dock"),
                                                              needs_repair: true}))
        const a = actions(panel)
        // asset.in_use: the core's words.
        clickItem(find(a, "trashButton"))
        answer(core, nextCall(core, "asset.trash"), Shapes.inUse())
        tryCompare(line(panel), "text", "This asset is in use by a job, a sign-off or an open document. Try again when that is done.")
        verify(line(panel).warning, "in the warning colour")
        verify(Qt.colorEqual(line(panel).color, Theme.warning))
        // repair.not_needed: the core's words, and the asset is read again.
        clickItem(find(a, "repairButton"))
        answer(core, nextCall(core, "asset.accept_move"), Shapes.repairNotNeeded())
        tryVerify(() => line(panel).text.indexOf("This asset doesn't need that repair.") === 0, 2000)
        const get = nextCall(core, "asset.get")
        answer(core, get, Shapes.tool(dockResult()))
        tryVerify(() => !find(a, "repairBlock").visible, 2000, "the stale block goes")
        // version.exists: the dialog stays open with the core's words, and another bump is sent.
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        answer(core, nextCall(core, "asset.restore_version"), Shapes.restoreVersionExists("img_dock", "1.2.0"))
        tryVerify(() => dialog.error !== "", 2000)
        verify(dialog.visible, "the dialog stays open")
        compare(dialog.error, "Version 1.2.0 of `img_dock` has a folder already; confirm another bump. The folder: `v1.2.0/`")
        compare(dialog.errorItem.textFormat, Text.PlainText)
        compare(line(panel).text, "", "said in the dialog, not the line")
        verify(dialog.restoreButton.enabled, "the controls are back")
        clickItem(dialog.choice("patch"))
        clickItem(dialog.restoreButton)
        const c = nextCall(core, "asset.restore_version")
        compare(c.args.bump, "patch")
        // store.hash_conflict and manifest.needs_repair: the same.
        answer(core, c, Shapes.hashConflict("sketchbook", "img_dock", "1.0.0"))
        tryVerify(() => dialog.error.indexOf("was changed outside LILITH") >= 0, 2000)
        clickItem(dialog.restoreButton)
        answer(core, nextCall(core, "asset.restore_version"), Shapes.needsRepair("sketchbook", "img_dock", "1.0.0"))
        tryVerify(() => dialog.error.indexOf("needs repair") >= 0, 2000)
        verify(dialog.visible)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
    }

    // PDF-R23: the dialog closed while its restore is out lets go of the wait (the Inspector's
    // writes come back, the asset is read again); the restore goes on, and its late answer is said.
    function test_late_restore_answers() { // spec: CORE-177, APP-034
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        // Closed before the answer: said in the line, the version named.
        tab.setCurrent(1)
        let dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        let c = nextCall(core, "asset.restore_version")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
        verify(!actions(panel).busy, "closing the dialog lets go of the wait")
        compare(core.cancelled.indexOf(c.id), -1, "the restore goes on in the core")
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
        answer(core, c, Shapes.restoreVersionExists("img_dock", "1.2.0"))
        tryCompare(line(panel), "text", "Version 1.0.0 wasn't restored: Version 1.2.0 of `img_dock` has a folder already; "
                                        + "confirm another bump. The folder: `v1.2.0/`")
        compare(dialog.error, "")
        // "Restore as new version" is on again once the dialog closed.
        dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        c = nextCall(core, "asset.restore_version")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
        tab.setCurrent(2)
        verify(tab.restoreButton.enabled, "on: the Inspector doesn't wait for the restore")
        // A late success after the dialog closed: said on the line, the asset read again.
        answer(core, c, Shapes.restoreResult("sketchbook", "img_dock", "1.2.0", "1.0.0"))
        tryCompare(line(panel), "text", "The restore you stopped waiting for finished: version 1.0.0 is restored as "
                                        + "version 1.2.0. The restore made it the approved version.")
        verify(!dialog.visible)
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
    }

    // PDF-R23: a restore with no answer after the slow-call wait says so in the dialog. "Stop
    // waiting" closes it and gives the Inspector's and Notes' writes back. An edit made then is
    // sent (the core holds it behind the restore, on the asset's version lock), and the restore's
    // late answer is said with the asset read again, the edit still out.
    function test_a_slow_restore_can_be_stopped_and_an_edit_made_meanwhile() { // spec: CORE-177, APP-034
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        a.slowWaitMs = 2000
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        // Before anything runs the event loop: the timer can't have fired.
        verify(!dialog.slowLine.visible, "no line before the slow-call wait")
        const c = nextCall(core, "asset.restore_version")
        tryVerify(() => dialog.slowLine.visible, 5000)
        compare(dialog.slowLine.text, "This is taking longer than usual.")
        compare(dialog.slowLine.button.text, "Stop waiting")
        verify(dialog.slowLine.button.enabled, "the way out is on while everything else waits")
        compare(a.blockText, "Waiting for the answer to the last action.")

        clickItem(dialog.slowLine.button)
        tryVerify(() => !dialog.visible, 2000, "Stop waiting closes the dialog")
        verify(!a.busy && !a.slow)
        compare(a.blockText, "", "the Inspector's and Notes' writes are back")
        compare(core.cancelled.indexOf(c.id), -1, "the restore goes on in the core")
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
        const deprecate = find(a, "deprecateButton")
        tryVerify(() => deprecate.enabled, 2000)

        // An edit made meanwhile; the restore finishes first.
        clickItem(deprecate)
        const d = nextCall(core, "asset.deprecate")
        answer(core, c, Shapes.restoreResult("sketchbook", "img_dock", "1.2.0", "1.0.0"))
        tryCompare(line(panel), "text", "The restore you stopped waiting for finished: version 1.0.0 is restored as "
                                        + "version 1.2.0. The restore made it the approved version.")
        verify(a.busy, "the edit is still out")
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
        answer(core, d, Shapes.deprecated("deprecated"))
        tryCompare(line(panel), "text", "Deprecated.")
        verify(!a.busy)
        compare(core.calls.filter(x => x.name === "asset.restore_version").length, 1, "one restore sent")
    }

    // Every open asset.get answered with `result` until `done()`; the panel's own read and the
    // read-back ask alike.
    function answerGets(core, result, done, why) {
        tryVerify(() => {
            for (const g of open(core, "asset.get"))
                answer(core, g, Shapes.tool(result))
            return done()
        }, 5000, why)
    }

    // A restore of version 1.0.0 sent, then let go of by "Stop waiting" (Escape), on a core that is
    // then lost: its connection fails the restore with `core.unreachable`. The host.
    function lostRestore(core) {
        // A new core numbers its requests from 1 again.
        answered = {}
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        const c = nextCall(core, "asset.restore_version")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
        answer(core, nextCall(core, "asset.get"), Shapes.tool(dockResult()))
        core.applyState({connection: "reconnecting"})
        answer(core, c, {status: "error", error: Shapes.unreachable("closed")})
        tryCompare(line(panel), "text", "Version 1.0.0: the connection was lost before the answer came, so it may or may "
                                        + "not be restored. The asset's versions will show it.")
        verify(line(panel).warning)
        compare(open(core, "asset.get").length, 0, "nothing is read while the core is away")
        return host
    }

    // img_dock after the restore of 1.0.0 landed as 1.2.0 (approved). 1.1.0 was restored from
    // 1.0.0 before the send: not this restore's.
    function restoredResult() {
        const base = dockResult()
        const run = Shapes.candidateRun("r_20261220_0900", "selected", "2026-12-20T09:00:00Z",
                                        [Shapes.runFile("r_20261220_0900", "a.png")],
                                        {target_version: "1.2.0", selected: ["a.png"], restored_from: "1.0.0",
                                         signed_off: {by: "user", date: "2026-12-20", version: "1.2.0"}})
        return dockResult({versions: versionsOf(base, [{version: "1.2.0", ref: ref("img_dock") + "@1.2.0#sha256=" + "e".repeat(64),
                                                        legacy: false}]),
                           candidate_runs: base.candidate_runs.concat([run]), approved_version: "1.2.0", version: "1.2.0"})
    }

    // PDF-R23: a stopped restore whose connection was lost says it may or may
    // not be restored, and where to look; once the core is ready again the asset is read once and
    // the line says what came of it. A restarted core ended the restore: it landed, or it didn't.
    function test_a_lost_restore_is_read_back_once_the_core_is_back() { // spec: CORE-177, APP-034
        // It landed: restored as 1.2.0, now the approved version.
        let core = makeCore()
        let panel = lostRestore(core).panel
        core.applyState({connection: "ready", coreInstance: "c_0000000000000002"})
        answerGets(core, restoredResult(), () => line(panel).text.indexOf("is restored") >= 0, "read back")
        compare(line(panel).text, "Version 1.0.0 is restored as version 1.2.0. It is the approved version.")
        verify(!line(panel).warning)

        // It didn't: the restart ended it.
        core = makeCore()
        panel = lostRestore(core).panel
        core.applyState({connection: "ready", coreInstance: "c_0000000000000002"})
        answerGets(core, dockResult(), () => line(panel).text.indexOf("wasn't") >= 0, "read back")
        compare(line(panel).text, "Version 1.0.0 wasn't restored.")
        verify(line(panel).warning)
        compare(actions(panel)._readBacks.length, 0, "read back once: nothing waits for the core any more")
    }

    // The same core may still be at it: a read that finds no new version says so, and that isn't
    // the last word: the asset's topic is followed until the restore ends. Its `restored` event
    // reads it again (landed); a core that restarted since is read again at its ready (it didn't).
    // A read that finds it at once says it landed.
    function test_a_lost_restore_on_the_same_core_may_still_be_running() { // spec: CORE-177, APP-034
        const yet = "Version 1.0.0 isn't restored yet, and the core may still be working on it. "
                    + "The asset's versions will show it."
        const topic = "asset:" + ref("img_dock")
        // Landed later: the `restored` event settles it.
        let core = makeCore()
        let panel = lostRestore(core).panel
        compare(core.subscriberCount(topic), 2, "the read-back follows the asset's topic as AssetDetail does")
        core.applyState({connection: "ready"})
        answerGets(core, dockResult(), () => line(panel).text.indexOf("yet") >= 0, "read back")
        compare(line(panel).text, yet)
        verify(line(panel).warning)
        compare(actions(panel)._readBacks.length, 1, "kept open")
        core.emit(topic, "event", {kind: "restored", version: "1.2.0", restored_from: "1.0.0"})
        answerGets(core, restoredResult(), () => line(panel).text.indexOf("is restored") >= 0, "settled by the event")
        compare(line(panel).text, "Version 1.0.0 is restored as version 1.2.0. It is the approved version.")
        verify(!line(panel).warning)
        compare(actions(panel)._readBacks.length, 0, "settled: dropped")
        compare(core.subscriberCount(topic), 1, "and its topic let go of")

        // Never landed: the core restarted, and its ready reads it again.
        core = makeCore()
        panel = lostRestore(core).panel
        core.applyState({connection: "ready"})
        answerGets(core, dockResult(), () => line(panel).text.indexOf("yet") >= 0, "read back")
        compare(line(panel).text, yet)
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready", coreInstance: "c_0000000000000002"})
        answerGets(core, dockResult(), () => line(panel).text.indexOf("wasn't") >= 0, "read back at the restart")
        compare(line(panel).text, "Version 1.0.0 wasn't restored.")
        verify(line(panel).warning)
        compare(actions(panel)._readBacks.length, 0, "settled: dropped")
        compare(core.subscriberCount(topic), 1, "and its topic let go of")

        // Found at once.
        core = makeCore()
        panel = lostRestore(core).panel
        core.applyState({connection: "ready"})
        answerGets(core, restoredResult(), () => line(panel).text.indexOf("is restored") >= 0, "read back")
        compare(line(panel).text, "Version 1.0.0 is restored as version 1.2.0. It is the approved version.")
        compare(core.subscriberCount(topic), 1)

        // Failed on the same core: its `restore_failed` event settles it at
        // once, in plain words for its code; another version's says nothing of this one.
        core = makeCore()
        panel = lostRestore(core).panel
        core.applyState({connection: "ready"})
        answerGets(core, dockResult(), () => line(panel).text.indexOf("yet") >= 0, "read back")
        core.emit(topic, "event", {kind: "restore_failed", version: "1.1.0", error: {code: "version.exists"}})
        answerGets(core, dockResult(), () => true, "the panel's own read")
        wait(50)
        compare(line(panel).text, yet, "another version's failure")
        compare(actions(panel)._readBacks.length, 1)
        core.emit(topic, "event", {kind: "restore_failed", version: "1.0.0", error: {code: "store.hash_conflict"}})
        tryCompare(line(panel), "text", "Version 1.0.0 wasn't restored: its files were changed outside LILITH.")
        verify(line(panel).warning)
        compare(actions(panel)._readBacks.length, 0, "settled: dropped")
        compare(core.subscriberCount(topic), 1, "and its topic let go of")
        answerGets(core, dockResult(), () => true, "the panel's own read")
    }

    // The connection lost while the restore dialog still waits. The dialog
    // closes, the line says it may or may not be restored, and the read-back replaces it.
    function test_a_restore_that_loses_its_connection_with_its_dialog_open_is_read_back() { // spec: CORE-177, APP-034
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        const c = nextCall(core, "asset.restore_version")
        core.applyState({connection: "reconnecting"})
        answer(core, c, {status: "error", error: Shapes.unreachable("closed")})
        tryVerify(() => !dialog.visible, 2000, "the dialog closes")
        compare(dialog.error, "")
        compare(line(panel).text, "Version 1.0.0: the connection was lost before the answer came, so it may or may "
                                  + "not be restored. The asset's versions will show it.")
        verify(line(panel).warning)
        verify(!actions(panel).busy)
        compare(open(core, "asset.get").length, 0, "nothing is read while the core is away")
        core.applyState({connection: "ready", coreInstance: "c_0000000000000002"})
        answerGets(core, restoredResult(), () => line(panel).text.indexOf("is restored") >= 0, "read back")
        compare(line(panel).text, "Version 1.0.0 is restored as version 1.2.0. It is the approved version.")
        compare(actions(panel)._readBacks.length, 0)
    }

    function test_repair_by_kind() { // spec: CORE-154; Appendix H "Moved and copied folders"
        const core = makeCore()
        const host = makePanel(core)
        let panel = showAsset(host, "img_dock", dockResult({repair: Shapes.repairMoved("harbor/img_old", "sketchbook/img_dock"),
                                                            needs_repair: true}))
        const a = actions(panel)
        const block = find(a, "repairBlock")
        const text = find(a, "repairText")
        const button = find(a, "repairButton")
        verify(block.visible)
        compare(text.text, "This asset's folder was moved from harbor/img_old to sketchbook/img_dock.")
        compare(text.textFormat, Text.PlainText)
        verify(button.visible)
        compare(button.text, "Accept move")
        clickItem(button)
        const move = nextCall(core, "asset.accept_move")
        compare(move.args, {project: "sketchbook", asset_id: "img_dock"})
        answer(core, move, Shapes.acceptMoveResult("sketchbook", "img_dock", "harbor/img_old"))
        tryCompare(line(panel), "text", "Move accepted.")
        verify(!line(panel).warning)
        // A copy.
        reread(host, "img_dock", dockResult({repair: Shapes.repairCopy("sketchbook/img_pier"), needs_repair: true}))
        compare(text.text, "This asset's folder is a copy of sketchbook/img_pier.")
        compare(button.text, "Make independent copy")
        clickItem(button)
        const indep = nextCall(core, "asset.make_independent")
        compare(indep.args, {project: "sketchbook", asset_id: "img_dock"})
        answer(core, indep, Shapes.madeIndependent())
        tryCompare(line(panel), "text", "Made independent.")
        // Two with one identity.
        reread(host, "img_dock", dockResult({repair: Shapes.repairDuplicate("sketchbook/img_pier"), needs_repair: true}))
        compare(text.text, "This asset has the same identity as sketchbook/img_pier.")
        compare(button.text, "Make independent copy")
        verify(button.visible)
        // Invalid: by hand, no button.
        reread(host, "img_dock", dockResult({repair: Shapes.repairInvalid(), needs_repair: true}))
        compare(text.text, "This asset's manifest needs repair by hand. LILITH never rewrites it.")
        verify(!button.visible, "no button for invalid")
        // Another kind.
        reread(host, "img_dock", dockResult({repair: {kind: "unheard_of"}, needs_repair: true}))
        compare(text.text, "This asset needs repair.")
        verify(!button.visible)
        // None.
        reread(host, "img_dock", dockResult())
        verify(!block.visible)
    }

    function test_trash_confirmation_shows_facts() { // spec: CORE-157, APP-115; Appendix H "Trash an asset", "Confirmations"
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        const trash = find(a, "trashButton")
        compare(trash.text, "Move to trash")
        clickItem(trash)
        const c = nextCall(core, "asset.trash")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock"})
        core.respond(c.id, Shapes.pendingConfirmation("cf_00112233aabbccdd", "rt_1"))
        // The core's confirmation opens by its id; the call waits for it.
        tryCompare(line(panel), "text", "Waiting for your confirmation.")
        compare(lastShellCall(panel), {id: "confirmations", method: "showConfirmation", arg: "cf_00112233aabbccdd", focus: true})
        verify(!trash.enabled && !find(a, "deprecateButton").enabled, "the buttons wait for the answer")
        // Approved: the call is sent again with its token; the asset goes by its own event.
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_00112233aabbccdd", state: "approved"}})
        compare(core.resends.length, 1)
        compare(core.resends[0].retryToken, "rt_1")
        core.respond(c.id, Shapes.trashed("te_0011223344556677", []))
        answered[c.id] = true
        tryCompare(line(panel), "text", "")
        core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "te_0011223344556677"})
        tryVerify(() => panel.detail.gone, 2000)
        compare(find(panel.assetView, "inspectorState").text, "This asset is in the trash.")
        // Denied and expired, in words.
        showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        clickItem(trash)
        let t = nextCall(core, "asset.trash")
        core.respond(t.id, Shapes.pendingConfirmation("cf_00112233aabbccde", "rt_2"))
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_00112233aabbccde", state: "denied"}})
        tryCompare(line(panel), "text", "Not moved to the trash.")
        answered[t.id] = true
        verify(trash.enabled, "the buttons are back")
        clickItem(trash)
        t = nextCall(core, "asset.trash")
        core.respond(t.id, Shapes.pendingConfirmation("cf_00112233aabbccdf", "rt_3"))
        core.emit("confirmations", "event", {kind: "expired", confirmation: {id: "cf_00112233aabbccdf", state: "expired"}})
        tryCompare(line(panel), "text", "The confirmation ran out: nothing was moved.")
        // The confirmation's own component shows the facts: the dependents and the versions.
        const view = Shapes.confirmation("cf_00112233aabbccdd", "asset.trash", "2026-12-05T10:00:00Z", {
            caller_kind: "ui:image", arguments: {project: "sketchbook", asset_id: "img_dock"},
            facts: Shapes.trashFacts(["sketchbook/img_pier", "sketchbook/img_port", "harbor/scene_quay"], 53,
                                     ["1.0.0", "1.1.0"], ["projects/sketchbook/assets/img_dock/v1.0.0/a.png"], 2)})
        const card = createTemporaryObject(cardComponent, tc, {core: core, confirmationId: view.id, view: view})
        compare(card.factRows.map(f => f.key), ["dependents", "versions", "locked"])
        const deps = factGroup(card, "factDependents")
        compare(deps.heading, "Used by 53 assets:")
        compare(deps.values, ["sketchbook/img_pier", "sketchbook/img_port", "harbor/scene_quay"])
        compare(deps.more, "and 50 more")
        const versions = factGroup(card, "factVersions")
        compare(versions.heading, "Sealed versions:")
        compare(versions.values, ["1.0.0", "1.1.0"])
        compare(versions.more, "")
        const locked = factGroup(card, "factLocked")
        compare(locked.heading, "This asset holds 2 locked files:")
        verify(Qt.colorEqual(locked.group.headingItem.color, Theme.warning), "the locked files warn")
        compare(locked.values, ["projects/sketchbook/assets/img_dock/v1.0.0/a.png"])
        compare(locked.more, "and 1 more")
        compare(versions.group.valueItems.itemAt(0).textFormat, Text.PlainText)
    }

    function test_deprecate_and_undo() { // spec: CORE-170; Appendix H "Deprecation"
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        const button = find(a, "deprecateButton")
        compare(button.text, "Deprecate")
        clickItem(button)
        const c = nextCall(core, "asset.deprecate")
        compare(c.args, {project: "sketchbook", asset_id: "img_dock", deprecated: true})
        answer(core, c, Shapes.deprecated("deprecated"))
        tryCompare(line(panel), "text", "Deprecated.")
        reread(host, "img_dock", dockResult({status: "deprecated"}))
        compare(find(panel.assetView, "headerStatus").text.indexOf("Deprecated") >= 0, true, "the header changes")
        compare(button.text, "Undo deprecate")
        clickItem(button)
        const u = nextCall(core, "asset.deprecate")
        compare(u.args, {project: "sketchbook", asset_id: "img_dock", deprecated: false})
        answer(core, u, Shapes.deprecated("approved"))
        tryCompare(line(panel), "text", "No longer deprecated.")
        reread(host, "img_dock", dockResult())
        compare(button.text, "Deprecate")
    }

    function test_trust_and_ai_edit_call_the_app_methods() { // spec: APP-039, ARCH-060, CORE-034; OD-10
        const core = makeCore()
        const host = makePanel(core)
        const edits = [Shapes.humanEdit("source/old.psd", {date: "2026-11-01"}),
                       Shapes.humanEdit("source/claimed.psd", {date: "2026-11-02", actor: {kind: "claude_code"},
                                                               relabelled: {utc: "x-not-a-time"}}),
                       Shapes.humanEdit("source/mine.psd", {date: "2026-11-03", actor: {kind: "owner"}}),
                       Shapes.humanEdit("source/agent.psd", {actor: {kind: "claude_code"}}),
                       Shapes.humanEdit("source/tether.psd", {date: "2026-11-05", actor: {kind: "tether"}})]
        const trust = {"a.png": Shapes.trustRecord("untrusted"), "b.png": Shapes.trustRecord("untrusted"),
                       "c.png": Shapes.trustRecord("trusted"), "d.png": Shapes.trustRecord("untrusted"),
                       "e.png": Shapes.trustRecord("untrusted"), "f.png": Shapes.trustRecord("untrusted")}
        const panel = showAsset(host, "img_dock", dockResult({human_edits: edits, trust: trust}))
        const a = actions(panel)
        // Mark as trusted: the untrusted files, the first three, then how many more.
        const block = find(a, "trustBlock")
        verify(block.visible)
        compare(find(a, "trustHeading").text, "5 files are untrusted")
        compare(visibleAll(a, "trustPath").map(t => t.text), ["a.png", "b.png", "d.png"])
        compare(find(a, "trustMore").text, "and 2 more")
        const trustButton = find(a, "trustButton")
        compare(trustButton.text, "Mark as trusted")
        clickItem(trustButton)
        const tc1 = nextCall(core, "app/asset.trust")
        compare(tc1.kind, "appCall")
        compare(tc1.args, {project: "sketchbook", asset_id: "img_dock"})
        answer(core, tc1, Shapes.trustResult(["a.png", "b.png", "d.png", "e.png", "f.png"]))
        tryCompare(line(panel), "text", "Marked 5 files as trusted.")
        reread(host, "img_dock", dockResult({human_edits: edits, trust: {"a.png": Shapes.trustRecord("untrusted")}}))
        compare(find(a, "trustHeading").text, "1 file is untrusted")
        verify(!find(a, "trustMore").visible)
        clickItem(trustButton)
        answer(core, nextCall(core, "app/asset.trust"), Shapes.trustResult([]))
        tryCompare(line(panel), "text", "Nothing needed marking.")
        clickItem(trustButton)
        answer(core, nextCall(core, "app/asset.trust"), Shapes.trustResult(["a.png"]))
        tryCompare(line(panel), "text", "Marked 1 file as trusted.")
        reread(host, "img_dock", dockResult({human_edits: edits, trust: {"c.png": Shapes.trustRecord("trusted"),
                                                                         "x.png": {sources: []}}}))
        verify(block.visible, "a record without a state reads as untrusted")
        compare(find(a, "trustHeading").text, "1 file is untrusted")
        compare(visibleAll(a, "trustPath").map(t => t.text), ["x.png"])
        reread(host, "img_dock", dockResult({human_edits: edits}))
        verify(!block.visible, "no block with nothing untrusted")
        // A null record is skipped, as the core skips it; a missing or bad state is untrusted.
        reread(host, "img_dock", dockResult({human_edits: edits,
                                             trust: {"n.png": null, "x.png": {sources: []},
                                                     "z.png": Object.assign(Shapes.trustRecord("untrusted"), {state: "odd"})}}))
        compare(find(a, "trustHeading").text, "2 files are untrusted")
        compare(visibleAll(a, "trustPath").map(t => t.text), ["x.png", "z.png"])
        reread(host, "img_dock", dockResult({human_edits: edits}))
        // The hand edits, newest first, who and when.
        const tab = versionsTab(panel)
        const entries = visibleAll(tab, "handEdit")
        compare(entries.map(e => e.pathText), ["source/tether.psd", "source/agent.psd", "source/mine.psd",
                                               "source/claimed.psd", "source/old.psd"])
        compare(entries.map(e => e.whoText), ["Edit by the assistant, 2026-11-05", "AI edit, 2026-11-20", "Edit by you, 2026-11-03",
                                              "AI edit, relabelled x-not-a-time, 2026-11-02", "Hand edit, 2026-11-01"])
        // "This was an AI edit" only on an entry with no actor and not relabelled.
        compare(entries.map(e => !!e.aiButton && e.aiButton.visible), [false, false, false, false, true])
        const ai = entries[4].aiButton
        compare(ai.text, "This was an AI edit")
        verify(String(ai.Accessible.description).indexOf("can't be undone") >= 0, ai.Accessible.description)
        clickItem(ai)
        const ac = nextCall(core, "app/asset.ai_edit")
        compare(ac.kind, "appCall")
        compare(ac.args, {project: "sketchbook", asset_id: "img_dock", path: "source/old.psd", sha256: "f".repeat(64)})
        answer(core, ac, Shapes.aiEditResult(edits[0]))
        tryCompare(line(panel), "text", "Recorded as an AI edit.")
        const relabelled = edits.slice()
        relabelled[0] = Object.assign({}, edits[0], {actor: {kind: "claude_code"}, relabelled: {utc: "y-not-a-time"}})
        reread(host, "img_dock", dockResult({human_edits: relabelled}))
        const after = visibleAll(tab, "handEdit")
        compare(after[4].whoText, "AI edit, relabelled y-not-a-time, 2026-11-01")
        verify(!after[4].aiButton.visible, "the button goes")
        // Relabelled with no actor: no button either.
        reread(host, "img_dock", dockResult({human_edits: [Shapes.humanEdit("source/r.psd", {relabelled: {utc: "z"}})]}))
        compare(visibleAll(tab, "handEdit").length, 1)
        verify(!visibleAll(tab, "handEdit")[0].aiButton.visible, "a relabelled entry offers no button")
        // Who, in the signer rows' words; anything else as plain text.
        reread(host, "img_dock", dockResult({human_edits: [
            Shapes.humanEdit("source/p.psd", {date: "2026-11-06", actor: {kind: "assistant"}}),
            Shapes.humanEdit("source/q.psd", {date: "2026-11-07", actor: {kind: "cli"}}),
            Shapes.humanEdit("source/r.psd", {date: "2026-11-08", actor: {kind: "robot"}})]}))
        compare(visibleAll(tab, "handEdit").map(e => e.whoText),
                ["Edit by robot, 2026-11-08", "Edit by the command line, 2026-11-07", "Edit by the assistant, 2026-11-06"])
        // None: one line. Over 50: the newest 50 and how many more.
        reread(host, "img_dock", dockResult())
        compare(visibleAll(tab, "handEdit").length, 0)
        compare(find(tab, "handEditsEmpty").text, "No hand edits recorded.")
        verify(find(tab, "handEditsEmpty").visible)
        const many = []
        for (let i = 0; i < 53; ++i)
            many.push(Shapes.humanEdit("source/f" + i + ".png"))
        reread(host, "img_dock", dockResult({human_edits: many}))
        const shown = visibleAll(tab, "handEdit")
        compare(shown.length, 50)
        compare(shown[0].pathText, "source/f52.png")
        compare(find(tab, "handEditsMore").text, "and 3 more")
        verify(find(tab, "handEditsMore").visible)
    }

    function test_core_unreachable() { // spec: APP-029
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        clickItem(find(actions(panel), "deprecateButton"))
        answer(core, nextCall(core, "asset.deprecate"), {status: "error", error: Shapes.unreachable("closed")})
        tryCompare(line(panel), "text", "The connection was lost before the answer came: it may have gone through.")
        verify(line(panel).warning)
        // Nothing was sent: said plainly, from the error's data.
        clickItem(find(actions(panel), "deprecateButton"))
        answer(core, nextCall(core, "asset.deprecate"), {status: "error", error: Shapes.unreachable("notConnected")})
        tryCompare(line(panel), "text", "The core isn't connected, so it wasn't sent and nothing changed.")
        verify(line(panel).warning)
        clickItem(find(actions(panel), "deprecateButton"))
        answer(core, nextCall(core, "asset.deprecate"), {status: "error", error: Shapes.unreachable("workspaceChanged")})
        tryCompare(line(panel), "text", "The workspace changed before it was sent, so it wasn't sent and nothing changed.")
        // A restore that wasn't sent says so in its dialog, and nothing is read back.
        const tab = versionsTab(panel)
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        clickItem(dialog.restoreButton)
        answer(core, nextCall(core, "asset.restore_version"), {status: "error", error: Shapes.unreachable("notConnected")})
        tryCompare(dialog, "error", "The core isn't connected, so it wasn't sent and nothing changed.")
        verify(dialog.visible)
        compare(actions(panel)._readBacks.length, 0)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
    }

    function test_failure_after_the_shown_asset_changed() { // spec: APP-145
        const core = makeCore()
        const host = makePanel(core)
        let panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        const tab = versionsTab(panel)
        // An answer sets the line; another asset clears it.
        clickItem(find(a, "deprecateButton"))
        answer(core, nextCall(core, "asset.deprecate"), Shapes.deprecated("deprecated"))
        tryCompare(line(panel), "text", "Deprecated.")
        panel = showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        compare(line(panel).text, "", "the line is cleared for another asset")
        panel = showAsset(host, "img_dock", dockResult())
        clickItem(find(a, "deprecateButton"))
        const c = nextCall(core, "asset.deprecate")
        clickItem(find(a, "trashButton"))
        compare(open(core, "asset.trash").length, 0, "one action at a time: the second sends nothing")
        verify(!find(a, "trashButton").enabled && !find(a, "deprecateButton").enabled, "every action button is off")
        verify(!tab.restoreButton.enabled, "Restore as new version too")
        verify(String(tab.restoreButton.Accessible.description).indexOf("Waiting for the answer") >= 0,
               tab.restoreButton.Accessible.description)
        panel = showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        compare(panel.tabPage("versions"), tab)
        verify(tab.visible, "the Versions tab is shown")
        answer(core, c, Shapes.refusal("status.invalid_transition", "That status change isn't allowed."))
        // Said on the actions line, under every tab, with the asset it was for.
        tryCompare(line(panel), "text", "img_dock: That status change isn't allowed.")
        verify(line(panel).visible && line(panel).warning)
        compare(panel.editError, "")
        verify(find(a, "deprecateButton").enabled, "the buttons are back")
        // With the actions area not shown (nothing selected), the panel's line says it.
        clickItem(find(a, "deprecateButton"))
        const e = nextCall(core, "asset.deprecate")
        select(panel, [])
        compare(panel.mode, "none")
        answer(core, e, Shapes.refusal("status.invalid_transition", "That status change isn't allowed."))
        tryCompare(panel, "editError", "img_pier: That status change isn't allowed.")
        panel = showAsset(host, "img_pier", Shapes.assetGetResult("sketchbook", "img_pier"))
        // A success after the change says nothing.
        clickItem(find(a, "deprecateButton"))
        const d = nextCall(core, "asset.deprecate")
        showAsset(host, "img_dock", dockResult())
        panel.editError = ""
        answer(core, d, Shapes.deprecated("deprecated"))
        wait(50)
        compare(line(panel).text, "")
        compare(panel.editError, "")
    }

    function test_gone_offers_nothing() { // spec: APP-145; Review Focus 4
        const core = makeCore()
        const host = makePanel(core)
        const edits = [Shapes.humanEdit("source/old.psd")]
        const panel = showAsset(host, "img_dock", dockResult({human_edits: edits,
                                                              trust: {"a.png": Shapes.trustRecord("untrusted")},
                                                              repair: Shapes.repairCopy("sketchbook/img_pier"),
                                                              needs_repair: true}))
        const tab = versionsTab(panel)
        const a = actions(panel)
        verify(a.visible && find(a, "trashButton").visible)
        core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "te_0011223344556677"})
        tryVerify(() => panel.detail.gone, 2000)
        verify(!a.visible, "the actions area shows nothing")
        compare(a.height, 0)
        // The tab keeps its last rows, with nothing that writes or opens.
        compare(rows(tab).map(x => x.version), ["1.1.0", "1.0.0", "0.2.0", "0.1.0"])
        verify(!tab.compareButton.enabled && !tab.restoreButton.enabled, "both buttons off")
        const entries = visibleAll(tab, "handEdit")
        compare(entries.length, 1)
        verify(!entries[0].aiButton.enabled, "This was an AI edit is off")
        verify(String(entries[0].aiButton.Accessible.description).indexOf("This asset is in the trash.") >= 0)
        tab.setCurrent(1)
        compare(tab.currentVersion, "1.0.0", "the rows can still be gone through")
        compare(walk.report(panel), [])
    }

    function test_hostile_strings() { // spec: APP-156, ARCH-060; Review Focus 3
        const before = TestFiles.networkRequests()
        const core = makeCore()
        const host = makePanel(core)
        const markup = "<b>bold</b><img src=\"http://127.0.0.1:9/x.png\">"
        const rtl = "abc\u202Egnp.exe"
        const long = "y".repeat(2000)
        const result = dockResult({human_edits: [Shapes.humanEdit(markup + rtl + long)],
                                   repair: Shapes.repairCopy(markup + rtl + long), needs_repair: true,
                                   trust: {[markup + rtl]: Shapes.trustRecord("untrusted")}})
        result.candidate_runs[0].signed_off.by = markup + rtl + long
        const panel = showAsset(host, "img_dock", result)
        const tab = versionsTab(panel)
        const a = actions(panel)
        // A refusal's words.
        clickItem(find(a, "deprecateButton"))
        answer(core, nextCall(core, "asset.deprecate"), Shapes.refusal("status.invalid_transition", markup + rtl + long))
        tryVerify(() => line(panel).text !== "", 2000)
        const check = (item, where) => {
            const t = String(item.text)
            verify(t.indexOf("\u202E") < 0, where + ": no raw override: " + t.slice(0, 80))
            verify(t.length <= 2100, where + ": cut: " + t.length)
            compare(item.textFormat, Text.PlainText, where + " is plain text")
            verify(item.elide !== Text.ElideNone || item.wrapMode !== Text.NoWrap, where + " elides or wraps")
            const n = String(item.Accessible.name || "")
            verify(n.indexOf("\u202E") < 0, where + ": accessible name")
        }
        const all = texts(tab).concat(texts(a))
        verify(all.length > 15, "texts seen: " + all.length)
        for (const t of all)
            check(t, t.objectName || "a text")
        verify(all.some(t => t.text.indexOf("⟨U+202E⟩") >= 0), "the override is shown as a marker")
        verify(all.some(t => t.text.indexOf("<b>bold</b>") >= 0), "markup is shown as written")
        compare(find(a, "repairText").elide !== Text.ElideNone || find(a, "repairText").maximumLineCount < 10, true)
        // The rows' accessible names too.
        for (const r of rows(tab))
            verify(String(r.Accessible.name).indexOf("\u202E") < 0)
        wait(300)
        compare(TestFiles.networkRequests(), before, "nothing loaded the <img>")
    }

    // Copy and Copy reference (APP-068): first in the row of buttons; they write nothing,
    // so a call out doesn't turn them off; Copy copies the approved version, and says why it is off
    // when there is none.
    function test_copy_buttons() { // spec: APP-068
        const core = makeCore()
        const host = makePanel(core)
        Exports.dir = TestFiles.newDir("exports")
        const panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        const copy = find(a, "copyButton")
        const copyRef = find(a, "copyReferenceButton")
        const deprecate = find(a, "deprecateButton")
        verify(copy && copyRef, "the two buttons")
        compare(copy.parent, deprecate.parent, "in the row of buttons")
        verify(copy.x < copyRef.x && copyRef.x < deprecate.x, "first in it")
        verify(copy.enabled && copyRef.enabled)
        compare(copy.Accessible.description, "")

        // A write out: the write buttons wait, the copy buttons don't.
        deprecate.clicked()
        const c = nextCall(core, "asset.deprecate")
        verify(!deprecate.enabled)
        verify(copy.enabled && copyRef.enabled, "not gated by a write out")

        // (The Versions tab reads versions with asset.get_version too: the copy's is the one after.)
        const before = core.calls.length
        copy.clicked()
        let read = null
        tryVerify(() => (read = core.calls.slice(before).find(c => c.name === "asset.get_version") || null) !== null, 2000)
        compare(read.args, {project: "sketchbook", asset_id: "img_dock", version: "1.1.0"}, "the approved version")
        verify(!copy.enabled, "off while the copy is out")
        answer(core, read, Shapes.refusal("asset.unknown", "`img_dock` has no version 1.1.0; asset.get lists its versions."))
        tryVerify(() => copy.enabled, 2000)
        compare(line(panel).text, Core.shownText("`img_dock` has no version 1.1.0; asset.get lists its versions.", 300))
        answer(core, c, Shapes.deprecated("deprecated"))

        copyRef.clicked()
        compare(line(panel).text, "Copied the reference.")
        compare(Clipboard.formats(), ["text/plain"])

        // Nothing signed off: Copy is off, and says why; Copy reference still works.
        reread(host, "img_dock", dockResult({approved_version: null, status: "draft"}))
        verify(!copy.enabled)
        compare(copy.Accessible.description, "Nothing is signed off yet.")
        verify(copyRef.enabled)
        Exports.dir = ""
    }

    // "Copying…" is taken back only while the line still shows it: a message said meanwhile stays.
    function test_copying_is_taken_back_only_while_it_shows() { // spec: APP-068
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult())
        const a = actions(panel)
        let copyOut = null
        for (let i = 0; i < a.data.length; ++i)
            if (a.data[i] && typeof a.data[i].unsaid === "function")
                copyOut = a.data[i]
        verify(copyOut, "the area's CopyOut")
        copyOut.said("Copying…", false)
        compare(line(panel).text, "Copying…")
        copyOut.unsaid("Copying…")
        compare(line(panel).text, "", "taken back while it shows")
        copyOut.said("Copying…", false)
        a.say("Another message.", false)
        copyOut.unsaid("Copying…")
        compare(line(panel).text, "Another message.", "a message said meanwhile stays")
    }

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const host = makePanel(core)
        const panel = showAsset(host, "img_dock", dockResult({
            human_edits: [Shapes.humanEdit("source/old.psd"), Shapes.humanEdit("source/mine.psd", {actor: {kind: "owner"}})],
            trust: {"a.png": Shapes.trustRecord("untrusted")},
            repair: Shapes.repairMoved("harbor/img_old", "sketchbook/img_dock"), needs_repair: true}))
        const tab = versionsTab(panel)
        const a = actions(panel)
        for (const name of ["repairButton", "trustButton", "deprecateButton", "trashButton"]) {
            const b = find(a, name)
            verify(b.visible, name)
            compare(LilShim.accessibleOf(b).role, Accessible.Button, name)
            verify(b.activeFocusOnTab || (b.focusPolicy & Qt.TabFocus), name + " takes the keyboard")
        }
        compare(walk.report(panel), [])
        // The list is one tab stop with rows; the buttons and the hand edit's button follow.
        const chain = walk.tabChain(panel)
        verify(chain.indexOf(tab.list) >= 0, "the list is a tab stop")
        compare(LilShim.accessibleOf(tab.list).role, Accessible.List)
        compare(LilShim.accessibleOf(tab.list).name, "Versions")
        for (const r of rows(tab))
            verify(chain.indexOf(r) < 0, "a row isn't a tab stop")
        const ai = visibleAll(tab, "handEdit").map(e => e.aiButton).filter(b => b && b.visible)
        compare(ai.length, 1)
        const order = [tab.list, tab.compareButton, tab.restoreButton, ai[0]]
        let last = -1
        for (const item of order) {
            const at = chain.indexOf(item)
            verify(at > last, "in order: " + walk.describe(item, LilShim.accessibleOf(item)))
            last = at
        }
        // The open dialog.
        tab.setCurrent(1)
        const dialog = openRestore(tab)
        compare(walk.report(dialog.contentItem), [])
        compare(LilShim.accessibleOf(dialog.contentItem.parent).name, "Restore version 1.0.0 as a new version")
        verify(dialog.choice("minor").activeFocus || dialog.contentItem.activeFocus || dialog.restoreButton.activeFocus,
               "the keyboard is in the dialog")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 2000)
        // Writes off: every button says why.
        core.applyState({connection: "reconnecting"})
        for (const name of ["repairButton", "trustButton", "deprecateButton", "trashButton"]) {
            const b = find(a, name)
            tryVerify(() => !b.enabled, 2000, name + " is off")
            verify(String(b.Accessible.description) !== "", name + " says why")
        }
        verify(!ai[0].enabled && String(ai[0].Accessible.description) !== "")
        compare(walk.report(panel), [], "writes off")
    }
}
