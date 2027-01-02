// The Libraries panel (APP-078, Appendix J "Libraries") on FakeCore's scripted answers, shaped as the
// core's resource tools answer (crates/lil-core/src/resources/), and a fake shim: nothing here writes,
// and no test opens Explorer.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "Libraries"
    when: windowShown
    width: 200
    height: 100

    readonly property var harbor: ({id: "ws1", path: "D:/art/harbor"})

    Component {
        id: fakeComponent
        FakeCore {}
    }

    Component {
        id: shimComponent
        QtObject {
            property var paths: []
            property bool works: true
            function showInExplorer(path) {
                paths = paths.concat([path])
                return works
            }
        }
    }

    Component {
        id: panelComponent
        Window {
            id: host
            required property var core
            required property var shim
            property string personalRoot: "C:/lil-test/roaming/LILITH-test/resources"
            readonly property alias panel: libraries
            // Somewhere for the keyboard outside the panel.
            readonly property alias outside: outsideItem
            width: 1280
            height: 800
            visible: true
            color: Theme.bg

            LibrariesPanel {
                id: libraries
                anchors.fill: parent
                core: host.core
                title: "Libraries"
                shim: host.shim
                personalRoot: host.personalRoot
            }

            Item {
                id: outsideItem
                width: 1
                height: 1
            }
        }
    }

    A11yWalk { id: walk }

    property var answered: ({})

    function init() {
        answered = {}
    }

    // --- The core's shapes (lil-core resources: ResourceSummary, Resource, the tools' results) ----

    function row(kind, id, name, scope, updated) {
        return {kind: kind, id: id, name: name, scope: scope, updated: updated || "2026-11-30T09:15:00Z"}
    }

    function listAnswer(rows) {
        return Shapes.tool({resources: rows})
    }

    function resource(r, data) {
        return {schema_version: 1, kind: r.kind, id: r.id, name: r.name, created: "2026-11-01T08:00:00Z",
                updated: r.updated, data: data}
    }

    function getAnswer(r, data) {
        return Shapes.tool({resource: resource(r, data), path: r.kind + "/" + r.id + ".json", scope: r.scope})
    }

    function saveAnswer(r, name, data) {
        const saved = resource(Object.assign({}, r, {name: name, updated: "2026-12-01T10:00:00Z"}), data)
        return Shapes.tool({resource: saved, path: r.kind + "/" + r.id + ".json", replaced_entry_id: "te_00112233aabbccdd"})
    }

    function deleteAnswer(r) {
        return Shapes.tool({entry_id: "te_8899aabbccddeeff", scope: r.scope})
    }

    function failure(code, message, data) {
        return {status: "error", error: {code: code, category: "user_fixable", message: message,
                                         trace_id: "t_0123456789abcdef", retry: "never", data: data}}
    }

    readonly property var swatchWs: row("swatch", "sea", "Sea glass", "workspace")
    readonly property var swatchMine: row("swatch", "sea", "Sea glass (mine)", "personal", "2026-11-28T18:40:00Z")
    readonly property var swatchSand: row("swatch", "sand", "Sand", "workspace")
    readonly property var palette: row("palette", "dusk", "Dusk", "personal")
    readonly property var seaData: ({hex: "#4fa3a5", notes: "from the harbour series", tags: ["cool", "sea"]})

    // --- Helpers --------------------------------------------------------------------------------

    function makeCore(workspace) {
        return fakeComponent.createObject(tc, {workspace: workspace === undefined ? harbor : workspace})
    }

    function makeHost(core, over) {
        const host = createTemporaryObject(panelComponent, tc,
                                           Object.assign({core: core, shim: shimComponent.createObject(tc)}, over || {}))
        verify(host && host.panel, "LibrariesPanel created")
        host.requestActivate()
        tryVerify(() => host.active, 5000, "the panel's window takes the keys")
        return host
    }

    function calls(core, name) {
        return core.calls.filter(c => c.name === name)
    }

    function nextCall(core, name) {
        let call = null
        // A call the panel cancelled (a read for a row it has left) is never answered.
        tryVerify(() => (call = core.calls.find(c => c.name === name && !answered[c.id]
                                                     && core.cancelled.indexOf(c.id) < 0) || null) !== null, 5000,
                  "a " + name + " call")
        return call
    }

    function answer(core, name, outcome) {
        const call = nextCall(core, name)
        answered[call.id] = true
        verify(core.respond(call.id, outcome), "answered " + name)
        return call
    }

    // A shown panel with its list read.
    function shownWith(core, rows, over) {
        const host = makeHost(core, over)
        host.panel.shown = true
        answer(core, "resource.list", listAnswer(rows))
        tryVerify(() => host.panel.fresh, 5000, "the list is in")
        return host
    }

    function kindNames(panel) {
        const names = []
        for (let i = 0; i < panel.kindList.count; i++) {
            const item = panel.kindList.itemAtIndex(i)
            names.push(item ? item.Accessible.name : "")
        }
        return names
    }

    function rowNames(panel) {
        const names = []
        for (let i = 0; i < panel.resourceList.count; i++) {
            const item = panel.resourceList.itemAtIndex(i)
            names.push(item ? item.Accessible.name : "")
        }
        return names
    }

    // Presses `button` from the keyboard: two clicks in a row at one place could count as a double click.
    function press(button) {
        button.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => button.activeFocus, 5000)
        keyClick(Qt.Key_Space)
    }

    // Selects row `index` of the list from the keyboard and answers its resource.get.
    function selectRow(core, host, index, data) {
        const list = host.panel.resourceList
        list.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => list.activeFocus, 5000)
        for (let i = list.currentIndex; i < index; i++)
            keyClick(Qt.Key_Down)
        tryVerify(() => list.currentIndex === index, 5000, "row " + index + " is current")
        const r = host.panel.kindRows[index]
        const call = answer(core, "resource.get", getAnswer(r, data === undefined ? seaData : data))
        compare(call.args, {kind: r.kind, id: r.id, scope: r.scope}, "the read names its scope")
        tryVerify(() => host.panel.detail !== null, 5000, "the resource is read")
        return r
    }

    // --- Tests ----------------------------------------------------------------------------------

    function test_reads_start_when_shown() { // spec: APP-078
        const core = makeCore()
        const host = makeHost(core)
        wait(300)
        compare(core.calls.length, 0, "no call before the panel is shown")
        compare(core.subscriberCount("resources"), 0, "no topic before the panel is shown")
        compare(host.panel.statusLine.text, "")
        host.panel.shown = true
        const call = answer(core, "resource.list", listAnswer([swatchWs]))
        compare(call.args, {}, "every scope the session can see")
        compare(core.subscriberCount("resources"), 1, "it follows the resources topic")
        tryVerify(() => host.panel.resourceList.count === 1, 5000, "the list is loaded")
    }

    // ARCH-025: `resource.list` pages by bytes. The panel reads to the last page, each resource once,
    // before it lists; a later page that fails keeps the resources read and says why.
    function test_the_list_is_read_to_its_last_page() { // spec: ARCH-025, APP-078
        const core = makeCore()
        const host = makeHost(core)
        host.panel.shown = true
        const first = listAnswer([swatchWs, swatchMine])
        first.structured.next_cursor = "2"
        answer(core, "resource.list", first)
        wait(50)
        verify(!host.panel.listRead.loaded, "not before the last page")
        const next = answer(core, "resource.list", listAnswer([swatchMine, palette]))
        compare(next.args, {cursor: "2"})
        tryVerify(() => host.panel.fresh, 5000, "the list is in")
        compare(host.panel.resources.map(r => host.panel.key(r)),
                [swatchWs, swatchMine, palette].map(r => host.panel.key(r)), "each once")

        // Read again, and the next page fails.
        host.panel.listRead.request()
        const again = listAnswer([swatchSand])
        again.structured.next_cursor = "1"
        answer(core, "resource.list", again)
        answer(core, "resource.list", failure("store.io", "The registry couldn't be read."))
        tryVerify(() => !!host.panel.listRead.error, 5000)
        compare(host.panel.resources.map(r => host.panel.key(r)), [host.panel.key(swatchSand)], "the resources read so far")
        verify(host.panel.statusLine.text.indexOf("The resources couldn't be read: ") === 0, host.panel.statusLine.text)
    }

    function test_kinds_with_counts() { // spec: APP-078, APP-079, APP-080
        const core = makeCore()
        const host = shownWith(core, [swatchSand, swatchWs, swatchMine, palette,
                                      row("gradient", "fade", "Fade", "workspace")])
        tryVerify(() => host.panel.kindList.count === 8, 5000, "seven kinds and the one the core added")
        compare(kindNames(host.panel), ["Swatches, 3", "Palettes, 1", "Prompt presets, 0", "Style presets, 0",
                                        "Model profiles, 0", "Prompt briefs, 0", "Workflows, 0", "gradient, 1"])
        compare(host.panel.kindList.currentIndex, 0, "Swatches is chosen")
        compare(host.panel.kindList.Accessible.role, Accessible.List)
    }

    function test_resources_by_kind_and_scope() { // spec: APP-078
        const core = makeCore()
        const host = shownWith(core, [swatchSand, swatchWs, swatchMine, palette])
        const panel = host.panel
        tryVerify(() => panel.resourceList.count === 3, 5000)
        compare(rowNames(panel), ["Sand, Workspace, updated " + Qt.formatDateTime(new Date(swatchSand.updated), "yyyy-MM-dd HH:mm:ss"),
                                  "Sea glass, Workspace, updated " + Qt.formatDateTime(new Date(swatchWs.updated), "yyyy-MM-dd HH:mm:ss"),
                                  "Sea glass (mine), Personal, updated " + Qt.formatDateTime(new Date(swatchMine.updated), "yyyy-MM-dd HH:mm:ss")])
        // The same id in both scopes: each row reads its own.
        selectRow(core, host, 2)
        compare(panel.selected.scope, "personal")
        compare(panel.view.nameText, "Sea glass (mine)")
        // Another kind from the keyboard: its rows, and no selection.
        panel.kindList.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        tryVerify(() => panel.selectedKind === "palette", 5000, "Palettes is chosen")
        tryVerify(() => panel.resourceList.count === 1, 5000)
        compare(rowNames(panel)[0].indexOf("Dusk, Personal"), 0, rowNames(panel)[0])
        compare(panel.selected, null)
        verify(panel.view.noneLine.visible, "a resource to choose: the detail says so")
        compare(panel.resourceList.itemAtIndex(0).children[0].children[1].text, "Personal · updated "
                + Qt.formatDateTime(new Date(palette.updated), "yyyy-MM-dd"), "the row shows the day")
        // A kind with none says so.
        keyClick(Qt.Key_Down)
        tryVerify(() => panel.selectedKind === "prompt_preset", 5000)
        compare(panel.resourceList.count, 0)
        tryVerify(() => panel.resourceList.headerItem && panel.resourceList.headerItem.line.visible, 5000)
        compare(panel.resourceList.headerItem.line.text, "Prompt presets: none yet in the workspace or your personal resources.")
        verify(!panel.view.noneLine.visible, "nothing to choose: the list's words are enough")
    }

    // What comes with LILITH says so, is read like the others, and offers nothing that needs a file.
    function test_what_comes_with_lilith_is_only_read() { // spec: APP-078, CORE-110
        const core = makeCore()
        const shipped = row("swatch", "ink", "Ink", "shipped")
        const host = shownWith(core, [shipped, swatchSand])
        const panel = host.panel
        tryVerify(() => panel.resourceList.count === 2, 5000)
        compare(rowNames(panel)[0].indexOf("Ink, Comes with LILITH, updated "), 0, rowNames(panel)[0])
        selectRow(core, host, 0)
        compare(panel.view.scopeText, "Comes with LILITH")
        verify(panel.view.dataView.text.indexOf("#4fa3a5") >= 0, "its data is shown")
        for (const button of [panel.view.renameButton, panel.view.deleteButton, panel.view.explorerButton])
            verify(!button.visible, button.text + " isn't offered")
        selectRow(core, host, 1)
        for (const button of [panel.view.renameButton, panel.view.deleteButton, panel.view.explorerButton])
            verify(button.visible, button.text + " is back")
    }

    // ARCH-025's backstop: a resource too large to list comes as a stub of its scope, kind and id.
    // Its row names it by its id and says it is too large to list in place of a time it doesn't
    // have; chosen, resource.get reads it whole.
    function test_a_stub_resource_is_listed_by_its_id_and_read_whole() { // spec: ARCH-025, APP-078
        const core = makeCore()
        const stub = {scope: "workspace", kind: "swatch", id: "huge", row_cut: true}
        const host = shownWith(core, [swatchSand, stub])
        const panel = host.panel
        tryVerify(() => panel.resourceList.count === 2, 5000)
        compare(rowNames(panel)[1], "huge, Workspace, too large to list")
        compare(panel.resourceList.itemAtIndex(1).children[0].children[1].text, "Workspace · too large to list")
        selectRow(core, host, 1, {hex: "#123456"})
        compare(panel.selected.id, "huge")
        verify(panel.view.dataView.text.indexOf("#123456") >= 0, panel.view.dataView.text)
    }

    function test_data_is_read_only_formatted_text() { // spec: APP-078
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        selectRow(core, host, 0)
        const data = host.panel.view.dataView
        tryVerify(() => data.visible, 5000)
        compare(data.text, JSON.stringify(seaData, null, 2), "formatted JSON")
        verify(data.text.split("\n").length > 3, "over several lines")
        verify(data.readOnly, "read-only")
        compare(data.textFormat, TextEdit.PlainText)
        data.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_Backspace)
        compare(data.text, JSON.stringify(seaData, null, 2), "typing changes nothing")
    }

    function test_rename_calls_resource_save() { // spec: APP-078, CORE-110
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine])
        const panel = host.panel
        const said = []
        panel.announced.connect(t => said.push(t))
        selectRow(core, host, 0)
        verify(!panel.view.roundedLine.visible, "ordinary numbers are shown as they are")
        verify(panel.view.renameButton.enabled)
        mouseClick(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000, "the name field has the focus")
        compare(panel.view.nameField.text, "Sea glass")
        panel.view.nameField.selectAll()
        keyClick(Qt.Key_Delete)
        for (const ch of "Tidepool")
            keyClick(ch)
        compare(panel.view.nameField.text, "Tidepool")
        keyClick(Qt.Key_Return)
        // It reads the resource as the core has it now, then saves the same id and data.
        const newer = {hex: "#4fa3a6", tags: ["sea"]}
        const get = answer(core, "resource.get", getAnswer(swatchWs, newer))
        compare(get.args, {kind: "swatch", id: "sea", scope: "workspace"})
        const save = answer(core, "resource.save", saveAnswer(swatchWs, "Tidepool", newer))
        compare(save.args, {kind: "swatch", id: "sea", name: "Tidepool", data: newer, scope: "workspace"})
        tryVerify(() => !panel.view.editing, 5000, "the rename ends")
        verify(panel.view.renameButton.activeFocus, "the keyboard goes back to Rename")
        compare(panel.view.nameText, "Tidepool")
        verify(said.indexOf("Renamed to \u201cTidepool\u201d.") >= 0, said.join(" | "))
        compare(calls(core, "resource.save").length, 1)
        compare(calls(core, "resource.delete").length, 0)

        // Escape in the field stops a rename: nothing is sent.
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.view.editing, 5000)
        compare(calls(core, "resource.save").length, 1)

        // A refused save is said, and the field stays.
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_2)
        keyClick(Qt.Key_Return)
        answer(core, "resource.get", getAnswer(swatchWs, newer))
        answer(core, "resource.save", failure("params.invalid", "a resource name has at most 200 characters and no control characters"))
        tryVerify(() => panel.banner.visible, 5000)
        verify(panel.banner.text.indexOf("wasn't renamed: a resource name has at most 200 characters") >= 0, panel.banner.text)
        verify(panel.view.editing, "the field stays for another try")
    }

    function test_delete_goes_through_its_confirmation() { // spec: APP-078, APP-082
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine])
        const panel = host.panel
        selectRow(core, host, 1)
        const dialog = panel.deleteDialog

        // Cancel: no call.
        mouseClick(panel.view.deleteButton)
        tryVerify(() => dialog.opened, 5000, "the confirmation opens")
        verify(panel.cancelDeleteButton.activeFocus, "Cancel has the focus first")
        compare(calls(core, "resource.delete").length, 0, "no call before the answer")
        keyClick(Qt.Key_Space)
        tryVerify(() => !dialog.visible, 5000, "Cancel closes it")
        compare(calls(core, "resource.delete").length, 0, "no call on Cancel")

        // Escape: no call.
        press(panel.view.deleteButton)
        tryVerify(() => dialog.opened, 5000)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible, 5000, "Escape closes it")
        compare(calls(core, "resource.delete").length, 0, "no call on Escape")

        // From the keyboard: Tab to "Move to the trash", Space: one call, with the scope.
        panel.view.deleteButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => dialog.opened, 5000)
        verify(panel.cancelDeleteButton.activeFocus)
        keyClick(Qt.Key_Tab)
        tryVerify(() => panel.confirmDeleteButton.activeFocus, 5000, "Tab reaches Move to the trash")
        keyClick(Qt.Key_Space)
        tryVerify(() => !dialog.visible, 5000)
        const call = answer(core, "resource.delete", deleteAnswer(swatchMine))
        compare(call.args, {kind: "swatch", id: "sea", scope: "personal"})
        compare(calls(core, "resource.delete").length, 1, "one call")
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, "\u201cSea glass (mine)\u201d was moved to the trash. It stays there for 30 days.")
        // The keyboard goes on from the row that went: the next one (here the one left), in the list.
        tryVerify(() => panel.resourceList.activeFocus, 5000, "the list has the focus")
        compare(panel.resourceList.count, 1, "the row is gone at once")
        compare(panel.selected.scope, "workspace", "the row left is selected")
        answer(core, "resource.get", getAnswer(swatchWs, seaData))
        tryVerify(() => panel.detail !== null, 5000)
        // The last one of the kind: the list keeps the focus, with nothing selected.
        press(panel.view.deleteButton)
        tryVerify(() => dialog.opened, 5000)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Space)
        answer(core, "resource.delete", deleteAnswer(swatchWs))
        tryVerify(() => panel.resourceList.count === 0, 5000)
        compare(panel.selected, null, "nothing is selected")
        tryVerify(() => panel.resourceList.activeFocus, 5000, "the list keeps the focus")
    }

    function test_ambiguous_scope_text() { // spec: APP-078
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine])
        const panel = host.panel
        const ambiguous = failure("resource.ambiguous_scope",
                                  "the swatch resource `sea` exists in the workspace and in the personal scope; pass scope",
                                  {kind: "swatch", id: "sea", scopes: ["workspace", "personal"]})
        panel.resourceList.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        answer(core, "resource.get", ambiguous)
        const words = "there is a resource with the id sea in the workspace and in your personal resources, and the core "
                      + "couldn't tell which one was meant. Nothing was changed. Read the list again and choose the one you mean."
        tryVerify(() => panel.view.problemLine.visible, 5000)
        compare(panel.view.problemLine.text, "This resource couldn't be read: " + words)
        verify(panel.view.problemLine.text.indexOf("pass scope") < 0, "not the core's words for a caller")
    }

    function test_no_workspace_shows_personal() { // spec: APP-078
        const core = makeCore(null)
        const host = makeHost(core)
        host.panel.shown = true
        const call = answer(core, "resource.list", listAnswer([swatchMine, palette]))
        compare(call.args, {}, "no scope: the core lists what the session can see")
        tryVerify(() => host.panel.fresh, 5000)
        verify(host.panel.scopeLine.visible, "it says so")
        compare(host.panel.scopeLine.text, "No workspace is open, so these are your personal resources.")
        compare(rowNames(host.panel).length, 1)
        verify(rowNames(host.panel)[0].indexOf("Personal") > 0)
        // A workspace opened: read again, and the line goes.
        core.workspace = harbor
        answer(core, "resource.list", listAnswer([swatchWs, swatchMine, palette]))
        tryVerify(() => host.panel.resourceList.count === 2, 5000)
        verify(!host.panel.scopeLine.visible)
    }

    function test_resources_events_update_the_list() { // spec: APP-078, ARCH-032
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine])
        const panel = host.panel
        selectRow(core, host, 1)
        // Saved elsewhere: the list and the selected resource are read again.
        core.emit("resources", "event", {kind: "saved", resource_kind: "swatch", id: "sea", scope: "personal",
                                         updated: "2026-12-02T08:00:00Z", replaced_entry_id: "te_0011223344556677"})
        const renamed = Object.assign({}, swatchMine, {name: "Sea foam", updated: "2026-12-02T08:00:00Z"})
        answer(core, "resource.get", getAnswer(renamed, seaData))
        answer(core, "resource.list", listAnswer([swatchWs, renamed, swatchSand]))
        tryVerify(() => panel.resourceList.count === 3, 5000, "the new list")
        compare(panel.view.nameText, "Sea foam")
        compare(panel.selected.name, "Sea foam", "the selection stays on the same resource")
        // A save of another resource reads the list, not the selected one.
        const reads = calls(core, "resource.get").length
        core.emit("resources", "event", {kind: "saved", resource_kind: "palette", id: "dusk", scope: "personal",
                                         updated: "2026-12-02T08:01:00Z"})
        answer(core, "resource.list", listAnswer([swatchWs, renamed, swatchSand, palette]))
        tryVerify(() => panel.kinds[1].count === 1, 5000)
        compare(calls(core, "resource.get").length, reads)
        // Deleted elsewhere: it goes from the list and the selection ends.
        core.emit("resources", "event", {kind: "deleted", resource_kind: "swatch", id: "sea", scope: "personal",
                                         entry_id: "te_8899aabbccddeeff"})
        compare(panel.selected, null)
        answer(core, "resource.list", listAnswer([swatchWs, swatchSand, palette]))
        tryVerify(() => panel.resourceList.count === 2, 5000)
        // A resync reads again.
        core.emit("resources", "resync_required", null)
        answer(core, "resource.list", listAnswer([swatchWs]))
        tryVerify(() => panel.resourceList.count === 1, 5000)
    }

    function test_hostile_names() { // spec: APP-078, APP-156
        const core = makeCore()
        const name = "<b>Bold</b> <img src=\"x\"> \u202eevil"
        const hostile = row("swatch", "hostile", name, "workspace")
        const data = {note: "<a href=\"https://example.invalid\">link</a>", flip: "\u202eright to left"}
        const host = shownWith(core, [hostile])
        const panel = host.panel
        const item = panel.resourceList.itemAtIndex(0)
        const shownName = core.shownText(name, 200)
        verify(shownName.indexOf("\u27e8U+202E\u27e9") >= 0, "the bidi mark is shown as a marker: " + shownName)
        verify(item.Accessible.name.indexOf(shownName) === 0, item.Accessible.name)
        selectRow(core, host, 0, data)
        compare(panel.view.nameText, shownName)
        const text = panel.view.dataView.text
        verify(text.indexOf("<a href=\\\"https://example.invalid\\\">link</a>") >= 0, "the markup is text: " + text)
        verify(text.indexOf("\u202e") < 0 && text.indexOf("\u27e8U+202E\u27e9") >= 0, "no bare bidi mark: " + text)
        compare(panel.view.dataView.textFormat, TextEdit.PlainText)
        // Every text item that draws the name or the data is plain text.
        const rich = []
        const visit = it => {
            if (typeof it.text === "string" && "textFormat" in it && it.textFormat !== Text.PlainText
                    && (it.text.indexOf("Bold") >= 0 || it.text.indexOf("example.invalid") >= 0))
                rich.push(it.text)
            for (const child of it.children)
                visit(child)
        }
        visit(panel)
        compare(rich, [])

        // Delete's question, and the banners that carry the name, show it as text.
        const quoted = "\u201c" + core.shownText(name, 120) + "\u201d"
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        compare(panel.deleteQuestion.text, "Move " + quoted + " to the trash?")
        compare(panel.deleteQuestion.textFormat, Text.PlainText)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Space)
        answer(core, "resource.delete", failure("store.io", "the file is held by another program"))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, quoted + " wasn't deleted: the file is held by another program")
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_2)
        keyClick(Qt.Key_Return)
        answer(core, "resource.get", getAnswer(hostile, data))
        answer(core, "resource.save", failure("params.invalid", "a resource name has at most 200 characters and no control characters"))
        tryVerify(() => panel.banner.text.indexOf("wasn't renamed") >= 0, 5000)
        compare(panel.banner.text, quoted + " wasn't renamed: a resource name has at most 200 characters and no control characters")
        verify(panel.banner.text.indexOf("\u202e") < 0, "no bare bidi mark in a banner")
    }

    function test_rename_refuses_rounded_numbers() { // spec: APP-078, CORE-110
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        // A seed past 2^53, deep in the data: JSON parsing has rounded it already.
        const big = {nodes: {"3": {inputs: {seed: 18446744073709551615, steps: 30}}}, scale: 1.5}
        selectRow(core, host, 0, big)
        tryVerify(() => panel.view.roundedLine.visible, 5000, "the view says so")
        compare(panel.view.roundedLine.text, "Some numbers here are too large to show exactly.")
        verify(panel.view.roundedLine.y + panel.view.roundedLine.height <= panel.view.dataView.mapToItem(panel.view, 0, 0).y,
               "above the text")
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_2)
        keyClick(Qt.Key_Return)
        answer(core, "resource.get", getAnswer(swatchWs, {nodes: {"3": {inputs: {seed: -1152921504606846977}}}}))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, "\u201cSea glass\u201d wasn't renamed: this resource holds numbers too large for "
                                   + "LILITH to rename it here safely.")
        wait(200)
        compare(calls(core, "resource.save").length, 0, "nothing is saved")
        verify(panel.view.editing, "the name stays")
        compare(panel.view.nameField.text, "Sea glass2")
    }

    function test_explorer_trusts_no_path() { // spec: APP-078
        const core = makeCore()
        const odd = row("swatch", "sea/../x", "Odd", "workspace")
        const host = shownWith(core, [swatchWs, odd])
        const panel = host.panel
        // A path that climbs out of the folder.
        panel.resourceList.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        answer(core, "resource.get", Shapes.tool({resource: resource(swatchWs, seaData),
                                                  path: "../../../../Windows/evil.json", scope: "workspace"}))
        tryVerify(() => panel.detail !== null, 5000)
        press(panel.view.explorerButton)
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, "Explorer can't show \u201cSea glass\u201d: the core gave a place for its file that "
                                   + "isn't its own, so LILITH doesn't open it.")
        compare(panel.shim.paths, [], "nothing reaches the shim")
        // A row whose id holds a separator, even with the path that matches it.
        panel.banner.close()
        panel.resourceList.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        answer(core, "resource.get", getAnswer(odd, seaData))
        tryVerify(() => panel.detail !== null && panel.selected.id === odd.id, 5000)
        press(panel.view.explorerButton)
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, "Explorer can't show \u201cOdd\u201d: the core gave a place for its file that "
                                   + "isn't its own, so LILITH doesn't open it.")
        compare(panel.shim.paths, [], "nothing reaches the shim")
    }

    function test_workspace_switch_ends_what_is_open() { // spec: APP-078, APP-082
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        selectRow(core, host, 0)
        // Delete's question open: the switch closes it, and nothing is sent.
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        core.workspace = {id: "ws2", path: "D:/art/other"}
        tryVerify(() => !panel.deleteDialog.visible, 5000, "the question is closed")
        compare(calls(core, "resource.delete").length, 0, "nothing was sent")
        compare(panel.selected, null)
        verify(listHasFocus(panel), "the keyboard goes to the list")
        answer(core, "resource.list", listAnswer([swatchWs]))
        tryVerify(() => panel.fresh, 5000)
        // A rename under way: its read comes back after the switch, and nothing is saved.
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_2)
        keyClick(Qt.Key_Return)
        const get = nextCall(core, "resource.get")
        core.workspace = harbor
        verify(!panel.view.editing, "the rename ends")
        answered[get.id] = true
        core.respond(get.id, getAnswer(swatchWs, seaData))
        wait(200)
        compare(calls(core, "resource.save").length, 0, "nothing is saved")
        verify(!panel.busy)
    }

    function listHasFocus(panel) {
        return panel.resourceList.visible ? panel.resourceList.activeFocus : panel.kindList.activeFocus
    }

    function test_workspace_switch_moves_the_keyboard_on() { // spec: APP-078, APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        // The name field had the keyboard: it goes to the list, not to the hidden field.
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        core.workspace = {id: "ws2", path: "D:/art/other"}
        verify(!panel.view.editing, "the rename ends")
        verify(listHasFocus(panel), "the keyboard goes to the list")
        answer(core, "resource.list", listAnswer([swatchWs]))
        tryVerify(() => panel.fresh, 5000)
        // The keyboard was outside the panel: the switch leaves it there.
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        host.outside.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => host.outside.activeFocus, 5000)
        verify(panel.view.editing)
        core.workspace = harbor
        verify(!panel.view.editing, "the rename ends")
        verify(host.outside.activeFocus, "the panel doesn't take the keyboard")
    }

    function test_delete_answered_after_a_switch() { // spec: APP-078, APP-082
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchSand])
        const panel = host.panel
        selectRow(core, host, 0)
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        press(panel.confirmDeleteButton)
        const del = nextCall(core, "resource.delete")
        // The switch comes before the answer; the new workspace has a resource with the same key.
        core.workspace = {id: "ws2", path: "D:/art/other"}
        answer(core, "resource.list", listAnswer([swatchWs, swatchSand]))
        tryVerify(() => panel.fresh, 5000)
        selectRow(core, host, 0)
        host.outside.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => host.outside.activeFocus, 5000)
        answered[del.id] = true
        verify(core.respond(del.id, deleteAnswer(swatchWs)))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, "\u201cSea glass\u201d was moved to the trash. It stays there for 30 days.")
        compare(panel.kindRows.map(r => r.id), ["sea", "sand"], "the new workspace's list stays")
        compare(panel.selected && panel.selected.id, "sea", "its selection stays")
        verify(host.outside.activeFocus, "the keyboard stays where it is")
    }

    // A path is trusted only from plain parts: each of these, as the kind or the id, is refused even
    // with the path that matches it.
    function test_trusted_path_needs_plain_parts_data() {
        const odd = [["a backslash", "sea\\glass"], ["a colon", "C:"], ["a dot", "."], ["two dots", ".."],
                     ["nothing", ""]]
        const rows = []
        for (const [what, part] of odd) {
            rows.push({tag: "an id with " + what, kind: "swatch", id: part})
            rows.push({tag: "a kind with " + what, kind: part, id: "sea"})
        }
        return rows
    }

    function test_trusted_path_needs_plain_parts(data) { // spec: APP-078
        const panel = makeHost(makeCore()).panel
        compare(panel.trustedPath(swatchWs, "swatch/sea.json"), "swatch/sea.json", "a plain row is trusted")
        const r = row(data.kind, data.id, "Odd", "workspace")
        compare(panel.trustedPath(r, data.kind + "/" + data.id + ".json"), "", "refused")
    }

    function test_writes_need_the_core() { // spec: APP-034, APP-078
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        selectRow(core, host, 0)
        verify(panel.view.renameButton.enabled && panel.view.deleteButton.enabled)
        core.applyState({connection: "connecting"})
        tryVerify(() => !panel.view.renameButton.enabled && !panel.view.deleteButton.enabled, 5000,
                  "Rename and Delete wait for the core")
        verify(panel.view.explorerButton.enabled, "Show in Explorer needs no core")
        core.applyState({connection: "ready"})
        answer(core, "resource.get", getAnswer(swatchWs, seaData))
        tryVerify(() => panel.view.renameButton.enabled, 5000)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        panel.view.nameField.text = "Sea glass 2"
        verify(panel.view.saveNameButton.enabled)
        core.applyState({connection: "connecting"})
        tryVerify(() => !panel.view.saveNameButton.enabled, 5000, "Save name waits for the core")
        core.applyState({connection: "ready"})
        press(panel.view.cancelNameButton)
        tryVerify(() => !panel.view.editing, 5000)
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        verify(panel.confirmDeleteButton.enabled)
        core.applyState({connection: "connecting"})
        tryVerify(() => !panel.confirmDeleteButton.enabled, 5000, "Move to the trash waits for the core")
        keyClick(Qt.Key_Escape)
        compare(calls(core, "resource.delete").length, 0)
    }

    function test_show_in_explorer_paths() { // spec: APP-078
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine])
        const panel = host.panel
        selectRow(core, host, 0)
        mouseClick(panel.view.explorerButton)
        compare(panel.shim.paths, ["D:/art/harbor/library/resources/swatch/sea.json"], "the workspace's file")
        verify(!panel.banner.visible, "nothing to say")
        selectRow(core, host, 1)
        press(panel.view.explorerButton)
        compare(panel.shim.paths[1], "C:/lil-test/roaming/LILITH-test/resources/swatch/sea.json", "the personal file")
        // Refused: said in words.
        panel.shim.works = false
        press(panel.view.explorerButton)
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, "Explorer can't show C:/lil-test/roaming/LILITH-test/resources/swatch/sea.json: "
                                   + "the file has moved or been deleted since, or Explorer didn't start.")
        // No folder known: said too, and nothing reaches the shim.
        panel.banner.close()
        panel.shim.works = true
        panel.personalRoot = ""
        const before = panel.shim.paths.length
        press(panel.view.explorerButton)
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.text, "Explorer can't show \u201cSea glass (mine)\u201d: LILITH can't tell where the folder of your personal resources is.")
        compare(panel.shim.paths.length, before)
    }

    function test_explorer_takes_a_resource_file() { // spec: APP-078
        const dir = TestFiles.newDir("explorer-json")
        verify(TestFiles.write(dir + "/sea.json", "{}"))
        verify(TestFiles.write(dir + "/sea.txt", "x"))
        const argument = LilShim.explorerSelectArgument(dir + "/sea.json")
        verify(argument.startsWith('/select,"') && argument.endsWith('sea.json"'), argument)
        // An alternate data stream whose stream name ends .json is not a .json file. (This needs a temp
        // folder on a file system with streams, such as NTFS; FAT and exFAT have none.)
        verify(TestFiles.write(dir + "/host.txt", "x"))
        verify(TestFiles.write(dir + "/host.txt:stream.json", "{}"), "an alternate data stream")
        for (const refused of [dir + "/missing.json", dir + "/sea.txt", "sea.json", dir, dir + "/host.txt:stream.json"])
            compare(LilShim.explorerSelectArgument(refused), "", refused)
    }

    function test_refresh_keeps_a_rename() { // spec: APP-078, ARCH-032
        const core = makeCore()
        const host = shownWith(core, [swatchWs, palette])
        const panel = host.panel
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_X)
        // Another resource saved elsewhere: the list is read again, with new rows for the same ones.
        core.emit("resources", "event", {kind: "saved", resource_kind: "palette", id: "dusk", scope: "personal",
                                         updated: "2026-12-02T08:01:00Z"})
        answer(core, "resource.list", listAnswer([Object.assign({}, swatchWs), Object.assign({}, palette)]))
        tryVerify(() => panel.fresh, 5000)
        wait(100)
        verify(panel.view.editing, "the rename stays open")
        compare(panel.view.nameField.text, "Sea glassx", "with what was typed")
        verify(panel.view.nameField.activeFocus, "and the keyboard")
        // The core away and back: the same.
        core.applyState({connection: "connecting"})
        core.applyState({connection: "ready"})
        answer(core, "resource.list", listAnswer([Object.assign({}, swatchWs), Object.assign({}, palette)]))
        answer(core, "resource.get", getAnswer(swatchWs, seaData))
        tryVerify(() => panel.fresh && panel.detail !== null, 5000)
        verify(panel.view.editing, "the rename stays open after a reconnect")
        compare(panel.view.nameField.text, "Sea glassx")
    }

    function test_no_rename_open_sends_nothing() { // spec: APP-078
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.view.editing, 5000)
        const reads = calls(core, "resource.get").length
        panel.view.nameField.text = "Another name"
        panel.view.submitName()
        wait(200)
        compare(calls(core, "resource.get").length, reads, "no rename is open: nothing is read")
        compare(calls(core, "resource.save").length, 0, "nothing is saved")
    }

    function test_save_answered_after_a_switch() { // spec: APP-078, APP-082
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        const said = []
        panel.announced.connect(t => said.push(t))
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_2)
        keyClick(Qt.Key_Return)
        answer(core, "resource.get", getAnswer(swatchWs, seaData))
        const save = nextCall(core, "resource.save")
        // The switch before the answer; the new workspace has a resource with the same key.
        core.workspace = {id: "ws2", path: "D:/art/other"}
        const otherSea = row("swatch", "sea", "Other sea", "workspace")
        answer(core, "resource.list", listAnswer([otherSea]))
        tryVerify(() => panel.fresh, 5000)
        selectRow(core, host, 0)
        compare(panel.view.nameText, "Other sea")
        host.outside.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => host.outside.activeFocus, 5000)
        const lists = calls(core, "resource.list").length
        answered[save.id] = true
        verify(core.respond(save.id, saveAnswer(swatchWs, "Sea glass2", seaData)))
        wait(1500)
        compare(panel.view.nameText, "Other sea", "the new workspace's resource stays")
        compare(said.filter(t => t.indexOf("Renamed") === 0), [], "nothing is said")
        verify(host.outside.activeFocus, "the keyboard stays where it is")
        compare(calls(core, "resource.list").length, lists, "no list read")
        verify(!panel.busy)
    }

    function test_save_answered_after_moving_on() { // spec: APP-078, APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchSand])
        const panel = host.panel
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_2)
        keyClick(Qt.Key_Return)
        answer(core, "resource.get", getAnswer(swatchWs, seaData))
        const save = nextCall(core, "resource.save")
        // The user goes on to the next row while the save is out.
        panel.resourceList.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.resourceList.activeFocus, 5000)
        keyClick(Qt.Key_Down)
        tryVerify(() => panel.selected && panel.selected.id === "sand", 5000)
        answer(core, "resource.get", getAnswer(swatchSand, seaData))
        answered[save.id] = true
        verify(core.respond(save.id, saveAnswer(swatchWs, "Sea glass2", seaData)))
        tryVerify(() => !panel.busy, 5000)
        wait(200)
        verify(panel.resourceList.activeFocus, "the keyboard stays on the list")
        compare(panel.selected.id, "sand")
    }

    // The save answers while the window has no keyboard focus item (the user is in another
    // application): when the keyboard comes back it is on Rename, not on the hidden name field.
    function test_save_answered_while_the_window_has_no_focus() { // spec: APP-078, APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_2)
        keyClick(Qt.Key_Return)
        answer(core, "resource.get", getAnswer(swatchWs, seaData))
        const save = nextCall(core, "resource.save")
        // What an inactive window looks like to the panel: no active focus item.
        host.contentItem.focus = false
        verify(!host.activeFocusItem, "no item has the keyboard")
        answered[save.id] = true
        verify(core.respond(save.id, saveAnswer(swatchWs, "Sea glass2", seaData)))
        tryVerify(() => !panel.busy && !panel.view.editing, 5000, "the rename ends")
        host.contentItem.focus = true
        tryVerify(() => panel.view.renameButton.activeFocus, 5000, "the keyboard comes back on Rename")
        verify(!panel.view.nameField.activeFocus, "not on the hidden field")
    }

    // The real Core signals `workspaceChanged` with every `ready`. A reconnect to the same
    // workspace ends nothing: the rename, the rows, the selection and Delete's question stay.
    function test_a_reconnect_to_the_same_workspace_keeps_what_is_open() { // spec: APP-078, APP-082
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine])
        const panel = host.panel
        const same = () => ({connection: "ready", workspace: {id: harbor.id, path: harbor.path}})
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_X)
        core.applyState({connection: "connecting"})
        core.applyState(same())
        verify(panel.view.editing, "the rename stays open")
        compare(panel.view.nameField.text, "Sea glassx", "with what was typed")
        compare(panel.resources.length, 2, "the rows stay")
        verify(panel.selected !== null, "the row stays selected")
        answer(core, "resource.list", listAnswer([swatchWs, swatchMine]))
        answer(core, "resource.get", getAnswer(swatchWs, seaData))
        tryVerify(() => panel.fresh && panel.detail !== null, 5000)
        verify(panel.view.editing, "the rename stays open after the reads")
        press(panel.view.cancelNameButton)
        tryVerify(() => !panel.view.editing, 5000)
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        core.applyState({connection: "connecting"})
        core.applyState(same())
        verify(panel.deleteDialog.visible, "Delete's question stays")
        keyClick(Qt.Key_Escape)
        compare(calls(core, "resource.delete").length + calls(core, "resource.save").length, 0)
    }

    function test_switch_drops_the_old_workspace_rows() { // spec: APP-078
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchSand, swatchMine])
        const panel = host.panel
        selectRow(core, host, 0)
        core.workspace = {id: "ws2", path: "D:/art/other"}
        // Before the new workspace's list answers: only personal rows, so nothing of the old one can
        // be chosen or written.
        compare(panel.kindRows.map(r => r.scope + "/" + r.id), ["personal/sea"])
        compare(panel.resources.filter(r => r.scope === "workspace").length, 0)
        compare(panel.resourceList.count, 1)
        compare(panel.selected, null)
        verify(!panel.view.deleteButton.enabled && !panel.view.renameButton.enabled)
        compare(calls(core, "resource.delete").length + calls(core, "resource.save").length, 0)
    }

    function test_switch_takes_the_keyboard_off_what_goes() { // spec: APP-078, APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchWs])
        const panel = host.panel
        selectRow(core, host, 0)
        panel.view.renameButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.view.renameButton.activeFocus, 5000)
        core.workspace = {id: "ws2", path: "D:/art/other"}
        verify(listHasFocus(panel), "the keyboard goes to the list")
    }

    function test_deleted_elsewhere_ends_what_is_open() { // spec: APP-078, APP-082, APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchSand, palette])
        const panel = host.panel
        // The question open about it: it closes, sending nothing, and the keyboard goes to the list.
        selectRow(core, host, 0)
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        core.emit("resources", "event", {kind: "deleted", resource_kind: "swatch", id: "sea", scope: "workspace",
                                         entry_id: "te_8899aabbccddeeff"})
        tryVerify(() => !panel.deleteDialog.visible, 5000, "the question closes")
        compare(calls(core, "resource.delete").length, 0, "nothing was sent")
        verify(listHasFocus(panel), "the keyboard goes to the list")
        answer(core, "resource.list", listAnswer([swatchSand, palette]))
        tryVerify(() => panel.fresh, 5000)
        // A rename open: it ends, and the keyboard goes to the list.
        selectRow(core, host, 0)
        press(panel.view.renameButton)
        tryVerify(() => panel.view.nameField.activeFocus, 5000)
        core.emit("resources", "event", {kind: "deleted", resource_kind: "swatch", id: "sand", scope: "workspace",
                                         entry_id: "te_8899aabbccddee00"})
        verify(!panel.view.editing, "the rename ends")
        verify(listHasFocus(panel), "the keyboard goes to the list")
        answer(core, "resource.list", listAnswer([swatchWs, palette]))
        tryVerify(() => panel.fresh, 5000)
        // Gone in a read of the list, with the keyboard on Delete: to the list too.
        selectRow(core, host, 0)
        panel.view.deleteButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.view.deleteButton.activeFocus, 5000)
        core.emit("resources", "resync_required", null)
        answer(core, "resource.list", listAnswer([palette]))
        tryVerify(() => panel.selected === null, 5000)
        verify(listHasFocus(panel), "the keyboard goes to the list")
    }

    function test_a_read_out_at_a_switch_is_not_applied() { // spec: APP-078, APP-082
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine])
        const panel = host.panel
        // A read of the list starts, and the workspace changes before it answers.
        core.emit("resources", "event", {kind: "saved", resource_kind: "palette", id: "dusk", scope: "personal",
                                         updated: "2026-12-02T08:01:00Z"})
        const old = nextCall(core, "resource.list")
        core.workspace = {id: "ws2", path: "D:/art/other"}
        // It answers with the old workspace's rows: they don't come back, and the list isn't fresh.
        answered[old.id] = true
        verify(core.respond(old.id, listAnswer([swatchWs, swatchMine])))
        wait(100)
        compare(panel.kindRows.map(r => r.scope + "/" + r.id), ["personal/sea"], "the old read's rows stay out")
        verify(!panel.fresh, "still reading for the new workspace")
        panel.resourceList.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.resourceList.activeFocus, 5000)
        keyClick(Qt.Key_End)
        tryVerify(() => panel.selected !== null, 5000)
        compare(panel.selected.scope, "personal", "nothing of the old workspace can be chosen")
        // The new workspace's read is the one applied.
        const otherSea = row("swatch", "sea", "Other sea", "workspace")
        answer(core, "resource.list", listAnswer([otherSea, swatchMine]))
        tryVerify(() => panel.fresh, 5000)
        compare(panel.kindRows.map(r => r.name), ["Other sea", "Sea glass (mine)"])
    }

    function test_keyboard_moves_only_off_what_goes() { // spec: APP-078, APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchSand])
        const panel = host.panel
        // A switch with the keyboard on the kinds list: it stays there.
        selectRow(core, host, 0)
        panel.kindList.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.kindList.activeFocus, 5000)
        core.workspace = {id: "ws2", path: "D:/art/other"}
        verify(panel.kindList.activeFocus, "a switch leaves the kinds list its keyboard")
        answer(core, "resource.list", listAnswer([swatchWs, swatchSand]))
        tryVerify(() => panel.fresh, 5000)
        // The selected resource deleted elsewhere, the keyboard on the kinds list: it stays there.
        selectRow(core, host, 0)
        panel.kindList.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.kindList.activeFocus, 5000)
        core.emit("resources", "event", {kind: "deleted", resource_kind: "swatch", id: "sea", scope: "workspace",
                                         entry_id: "te_8899aabbccddeeff"})
        compare(panel.selected, null)
        verify(panel.kindList.activeFocus, "a deleted resource leaves the kinds list its keyboard")
        answer(core, "resource.list", listAnswer([swatchSand]))
        tryVerify(() => panel.fresh, 5000)
        // The keyboard on Rename, which goes with the resource: to the list.
        selectRow(core, host, 0)
        panel.view.renameButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.view.renameButton.activeFocus, 5000)
        core.emit("resources", "event", {kind: "deleted", resource_kind: "swatch", id: "sand", scope: "workspace",
                                         entry_id: "te_8899aabbccddee00"})
        verify(listHasFocus(panel), "off Rename, to the list")
    }

    function test_home_and_end() { // spec: APP-078, APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchSand, swatchWs, swatchMine, palette])
        const panel = host.panel
        panel.resourceList.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.resourceList.activeFocus, 5000)
        keyClick(Qt.Key_End)
        tryVerify(() => panel.resourceList.currentIndex === 2, 5000, "End: the last row")
        compare(panel.selected.scope, "personal")
        keyClick(Qt.Key_Home)
        tryVerify(() => panel.resourceList.currentIndex === 0, 5000, "Home: the first row")
        compare(panel.selected.id, "sand")
        panel.kindList.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => panel.kindList.activeFocus, 5000)
        keyClick(Qt.Key_End)
        tryVerify(() => panel.selectedKind === "workflow", 5000, "End: the last kind")
        keyClick(Qt.Key_Home)
        tryVerify(() => panel.selectedKind === "swatch", 5000, "Home: the first kind")
    }

    function test_a_blank_name_reads_as_its_id() { // spec: APP-078, APP-156
        const core = makeCore()
        const blank = row("swatch", "blank", "  ", "workspace")
        const host = shownWith(core, [blank])
        const panel = host.panel
        const item = panel.resourceList.itemAtIndex(0)
        verify(item.Accessible.name.indexOf("blank, Workspace, updated ") === 0, item.Accessible.name)
        selectRow(core, host, 0)
        compare(panel.view.nameText, "blank")
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        compare(panel.deleteQuestion.text, "Move \u201cblank\u201d to the trash?")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.deleteDialog.visible, 5000)
    }

    function test_a11y() { // spec: APP-156
        const core = makeCore()
        const host = shownWith(core, [swatchWs, swatchMine, palette])
        const panel = host.panel
        selectRow(core, host, 0)
        compare(walk.report(panel), [])
        verify(walk.interactiveCount(panel) >= 6, "the lists, the buttons and the data: " + walk.interactiveCount(panel))
        mouseClick(panel.view.renameButton)
        tryVerify(() => panel.view.editing, 5000)
        compare(walk.report(panel), [])
        keyClick(Qt.Key_Escape)
        press(panel.view.deleteButton)
        tryVerify(() => panel.deleteDialog.opened, 5000)
        compare(walk.report(panel.deleteDialog.contentItem), [])
        keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.deleteDialog.visible, 5000)
    }
}
