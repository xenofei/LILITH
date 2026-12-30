// A link that opens a finding (APP-020), what counts as seen (QA-113), and where the view stays.
import QtQuick
import Lilith.UiKit
import "CoreShapes.js" as Shapes

DiagnosticsCase {
    id: tc
    name: "DiagnosticsLinks"

    // --- A link that opens a finding (`diagnostics/`: a notification's click, or any program's) --

    // The shell's activate, recorded.
    Component {
        id: activateShimComponent
        QtObject {
            property var activations: []
            function activate(window, takeFocus) {
                activations = activations.concat([takeFocus])
            }
        }
    }

    function link(shell, finding, over) {
        shell.handleLaunchJson(JSON.stringify(Object.assign({kind: "diagnostics", finding: finding, intent: "open",
                                                             focus: true, activate: true}, over || {})))
    }

    // Whether the top of `item` is in the figures' view.
    function inView(panel, item) {
        const y = item.mapToItem(panel.scroller, 0, 0).y
        return item.visible && y >= -1 && y < panel.scroller.height
    }

    // The app started by the link: it waits for the layout, then for the core. With Diagnostics
    // closed or floated, a link opens it there and brings its window forward.
    function test_a_link_opens_diagnostics_on_its_finding() { // spec: APP-020, APP-022
        const core = makeCore()
        core.applyState({connection: "connecting"})
        const shim = activateShimComponent.createObject(tc)
        const shell = createTemporaryObject(shellComponent, tc, {core: core, shim: shim})
        shell.visible = true
        verify(!shell.layoutSettled)
        link(shell, "F-0a1b2c", {activate: false})
        verify(!shell.docks.diagnostics || !shell.docks.diagnostics.content
               || shell.docks.diagnostics.content.selectedFinding === "", "it waits for the layout")
        tryVerify(() => shell.layoutSettled, 5000)
        const dock = shell.docks.diagnostics
        const panel = dock.content
        tryCompare(panel, "selectedFinding", "F-0a1b2c", 5000)
        tryVerify(() => panel.isOnScreen, 5000, "Diagnostics is in front")
        const refused = nextCall(core, isTool("diagnostics.finding"))
        answered[refused.id] = true
        core.respond(refused.id, {status: "error", error: Shapes.unreachable("notConnected")})
        core.applyState({connection: "ready"})
        const f = Shapes.finding()
        const read = answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        compare(read.args, {id: f.id})
        tryVerify(() => panel.findingDetail.finding !== null, 5000, "opened once the core is there")
        compare(answer(core, isTool("diagnostics.seen"), ok({})).args, {ids: [f.id]}, "its page shows in the window in front")
        compare(shim.activations, [], "a start of its own comes forward by itself")

        // Closed.
        dock.forceClose()
        tryVerify(() => !dock.isOpen, 5000)
        const other = Shapes.finding({id: "F-0a1b2d", state: "verified_fixed"})
        link(shell, other.id)
        tryVerify(() => dock.isOpen && panel.isOnScreen, 5000, "Diagnostics opens")
        compare(panel.selectedFinding, other.id)
        compare(shim.activations, [true], "the window comes forward")
        compare(answer(core, c => c.name === "diagnostics.finding" && c.args.id === other.id,
                       ok(Shapes.findingDetail(other, []))).args, {id: other.id})
        tryVerify(() => shows(panel.findingDetail, " · Fixed · "), 5000, texts(panel.findingDetail).join(" | "))

        // Floated.
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell && panel.isOnScreen, 5000)
        link(shell, f.id)
        compare(panel.selectedFinding, f.id)
        verify(dock.isFloating && panel.isOnScreen, "where it floats")
        tryVerify(() => panel.Window.window.active && holds(panel, panel.Window.window.activeFocusItem), 5000,
                  "with the keyboard, as the other links")
        dock.isFloating = false
        tryVerify(() => !dock.isFloating && panel.Window.window === shell, 5000)
        shell.destroy()
        wait(100)
    }

    // With no focus asked (`--no-activate`), a link leaves the keyboard in the field typed in.
    function test_a_link_without_focus_leaves_the_keyboard() { // spec: APP-065, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        focusField(t)
        link(t.shell, "F-0a1b2c", {focus: false})
        compare(t.panel.selectedFinding, "F-0a1b2c")
        verifyTypingReaches(t, "x", "the link")
        answer(t.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Shapes.finding(), [])))
        tryVerify(() => t.panel.findingDetail.finding !== null, 5000)
        verifyTypingReaches(t, "y", "the finding read")
        compare(t.shell.shim.activations, [false])
        t.shell.destroy()
        wait(100)
    }

    // A link's finding is seen as any other, once its page shows in the window in front; the link
    // runs, answers and closes nothing: its page is read and marked seen, and the finding stays
    // open and listed.
    function test_a_link_marks_its_finding_seen_and_does_nothing_else() { // spec: QA-113, APP-020
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210"})])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        answer(core, isTool("workspaces.list"), ok({workspaces: [], next_cursor: null}))
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        wait(50)
        compare(callsOf(core, "diagnostics.seen"), [], "the panel and its list mark nothing")
        const before = core.calls.length
        panel.showFinding(f.id)
        answer(core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")])))
        compare(answer(core, isTool("diagnostics.seen"), ok({})).args, {ids: [f.id]})
        const ongoing = Object.assign({}, f, {state: "ongoing"})
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "ongoing", was: "new"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(ongoing, [])))
        answer(core, isTool("diagnostics.findings"), ok({findings: [ongoing]}))
        tryVerify(() => panel.findingDetail.finding.state === "ongoing", 5000)
        compare(core.calls.slice(before).map(c => c.name)
                .filter(n => !/^diagnostics\.(finding|findings|recent|seen)$/.test(n)), [], "it reads, and marks seen")
        compare(callsOf(core, "diagnostics.seen").length, 1)
        verify(panel.findingDetail.findingOpen, "still open")
        verify(findingRows(panel).some(r => r.findingId === f.id), "and listed")
    }

    // A link to the list opens no finding and marks none; one you left open stays open, and is
    // seen when it comes back while its page is up.
    function test_a_link_to_the_list_shows_the_list() { // spec: APP-020, QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210"})])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        panel.showFinding("")
        tryVerify(() => inView(panel, panel.findingsList), 5000)
        compare(callsOf(core, "diagnostics.finding"), [])
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryVerify(() => panel.findingDetail.finding !== null, 5000)
        panel.showFinding("")
        compare(panel.selectedFinding, f.id, "it stays open")
        wait(1100)
        compare(callsOf(core, "diagnostics.seen"), [], "a new one only listed isn't seen")
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "ongoing"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back"}), [])))
        compare(answer(core, isTool("diagnostics.seen"), ok({})).args, {ids: [f.id]})
    }

    // A finding no longer kept, or an id somebody made up: the list, and one plain line without
    // the id. Only its read was sent. The line goes with the next finding opened.
    function test_a_link_to_a_finding_no_longer_kept_says_so() { // spec: APP-020, QA-113, QA-050
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const before = core.calls.length
        panel.showFinding("F-0fffff")
        const unknown = failed({code: "diagnostics.finding_unknown", message: "Diagnostics holds no finding with that id"})
        answer(core, isTool("diagnostics.finding"), unknown)
        const line = "The finding you opened is no longer kept."
        tryVerify(() => shows(panel.findingsList, line), 5000, texts(panel.findingsList).join(" | "))
        verify(!panel.findingDetail.visible, "no empty page")
        tryVerify(() => inView(panel, panel.findingsList), 5000)
        verifyPlainWords(texts(panel.findingsList).concat(texts(panel.statusLine)), ["finding_unknown"])
        compare(core.calls.slice(before).map(c => c.name), ["diagnostics.finding"])
        panel.findingsList.selected(f.id)
        verify(!shows(panel.findingsList, line), "you opened another")
        verify(!shows(panel.findingDetail, "F-0fffff"), texts(panel.findingDetail).join(" | "))

        // An answer that comes late says nothing of the finding open by then.
        const late = nextCall(core, isTool("diagnostics.finding"))
        panel.showFinding("F-0a1b2d")
        answered[late.id] = true
        core.respond(late.id, unknown)
        wait(0)
        compare(panel.selectedFinding, "F-0a1b2d")
        verify(!shows(panel.findingsList, line) && !shows(panel.findingDetail, "F-0fffff"), texts(panel).join(" | "))
    }

    // The line that a finding is no longer kept goes when the panel stops being shown; a link that
    // opens the hidden panel on such a finding still says it.
    function test_the_no_longer_kept_line_goes_with_the_panel() { // spec: APP-020, QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [Shapes.finding({state: "ongoing"})])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const unknown = failed({code: "diagnostics.finding_unknown", message: "Diagnostics holds no finding with that id"})
        const line = "The finding you opened is no longer kept."
        panel.showFinding("F-0fffff")
        answer(core, isTool("diagnostics.finding"), unknown)
        tryVerify(() => shows(panel.findingsList, line), 5000, texts(panel.findingsList).join(" | "))
        panel.visible = false
        tryVerify(() => !panel.shown, 5000, "hidden")
        panel.visible = true
        tryVerify(() => panel.shown, 5000, "shown again")
        verify(!shows(panel.findingsList, line), "it went with the panel")

        panel.visible = false
        tryVerify(() => !panel.shown, 5000, "hidden again")
        panel.visible = true
        panel.showFinding("F-0ffffe")
        answer(core, isTool("diagnostics.finding"), unknown)
        tryVerify(() => panel.shown && shows(panel.findingsList, line), 5000, "a link says it")
    }

    // Marking it seen failed: it is sent again once when the core is back, and after another failure
    // by the next read, never over and over by itself; marked, nothing more is sent.
    function test_a_seen_that_failed_is_sent_again() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        panel.findingsList.selected(f.id)
        const read = nextCall(core, isTool("diagnostics.finding"))
        answered[read.id] = true
        core.respond(read.id, ok(Shapes.findingDetail(f, [])))
        const seen = () => callsOf(core, "diagnostics.seen").length
        core.applyState({connection: "reconnecting"})
        answer(core, isTool("diagnostics.seen"), {status: "error", error: Shapes.unreachable("notConnected")})
        wait(200)
        compare(seen(), 1, "not while the core is away")
        core.applyState({connection: "ready"})
        tryVerify(() => seen() === 2, 5000, "the core is back")
        answer(core, isTool("diagnostics.seen"), failed({code: "state.unavailable", message: "The store is busy."}))
        wait(1100)
        compare(seen(), 2, "not by itself")
        const again = () => {
            core.emit("diagnostics", "event", {kind: "failure", finding: f.id})
            answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        }
        again()
        tryVerify(() => seen() === 3, 5000, "the next read")
        answer(core, isTool("diagnostics.seen"), ok({}))
        wait(1100)
        again()
        core.applyState({connection: "reconnecting"})
        core.applyState({connection: "ready"})
        wait(50)
        compare(seen(), 3, "marked")
    }

    // A link under the open bundle preview: the keyboard ends in the preview, never in the
    // figures it covers, wherever it was.
    function test_a_link_under_the_preview_keeps_the_keyboard_in_it() { // spec: APP-020, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-link"))))
        const preview = t.panel.bundlePreview
        const inPreview = why => tryVerify(() => holds(preview, t.panel.Window.window.activeFocusItem), 5000,
                                           why + ": " + t.panel.Window.window.activeFocusItem)
        tryVerify(() => preview.opened, 5000)
        inPreview("opened")
        for (const id of ["F-0a1b2c", "F-0a1b2c", ""]) {
            link(t.shell, id)
            inPreview("a link to \"" + id + "\"")
        }
        focusField(t)
        link(t.shell, "F-0a1b2d")
        inPreview("from another panel")
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        link(t.shell, "")
        inPreview("from behind a tab")
        t.dock.isFloating = true
        tryVerify(() => t.panel.Window.window && t.panel.Window.window !== t.shell && t.panel.isOnScreen, 5000, "floating")
        t.shell.requestActivate()
        tryVerify(() => t.shell.active, 5000)
        link(t.shell, "F-0a1b2c")
        tryVerify(() => t.panel.Window.window.active, 5000)
        inPreview("floating")
        t.dock.isFloating = false
        tryVerify(() => !t.dock.isFloating && t.panel.Window.window === t.shell, 5000)
        t.shell.destroy()
        wait(100)
    }

    // The same with the window left while typing in another panel, as when a notification is
    // clicked over another program: back in the window, the preview has the keyboard, with
    // Diagnostics beside the field or behind a tab.
    function test_a_link_while_away_gives_the_preview_the_keyboard() { // spec: APP-020, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-link-away"))))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        for (const behind of [false, true]) {
            for (const id of ["F-0a1b2c", ""]) {
                const why = "a link to \"" + id + "\"" + (behind ? ", behind a tab" : "")
                if (behind) {
                    t.shell.docks.hardware.setAsCurrentTab()
                    tryVerify(() => !t.panel.isOnScreen, 5000, why)
                }
                focusField(t)
                const other = leaveWindow(t)
                link(t.shell, id)
                comeBack(t)
                verify(t.panel.isOnScreen, why)
                tryVerify(() => holds(preview, t.shell.activeFocusItem), 5000, why + ": " + t.shell.activeFocusItem)
                other.destroy()
            }
        }
        t.shell.destroy()
        wait(100)
    }

    // With no focus asked, a link under the preview moves none.
    function test_a_link_under_the_preview_takes_no_keyboard() { // spec: APP-065, APP-156
        const t = shellOnDiagnostics()
        t.shell.shim = activateShimComponent.createObject(tc)
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-link-quiet"))))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        preview.discardButton.forceActiveFocus(Qt.TabFocusReason)
        for (const id of ["F-0a1b2c", ""]) {
            link(t.shell, id, {focus: false})
            verify(preview.discardButton.activeFocus, "it stays where it is in the preview: " + t.shell.activeFocusItem)
        }
        focusField(t)
        for (const id of ["F-0a1b2d", ""]) {
            link(t.shell, id, {focus: false})
            verifyTypingReaches(t, "x", "no focus asked")
        }
        t.shell.destroy()
        wait(100)
    }

    // However it was opened, a finding is marked seen only while its page shows in the window in
    // front, and else when it next does: not by a read answered behind a tab, in a minimised or
    // inactive window, under a confirmation or under the bundle's preview.
    function test_a_finding_is_seen_only_in_front() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        findingRows(panel)[0].button.click()
        const call = nextCall(core, isTool("diagnostics.finding"))
        const seen = () => callsOf(core, "diagnostics.seen").length
        panel.visible = false
        answered[call.id] = true
        core.respond(call.id, ok(Shapes.findingDetail(f, [])))
        tryVerify(() => panel.findingDetail.finding !== null, 5000)
        wait(0)
        compare(seen(), 0, "behind a tab")
        panel.visible = true
        tryVerify(() => seen() === 1, 5000, "shown again")

        const cameBack = at => {
            wait(1100)
            core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "dismissed"})
            answer(core, isTool("diagnostics.finding"),
                   ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back", last_at: at}), [])))
            tryVerify(() => panel.findingDetail.finding.last_at === at, 5000)
            wait(0)
        }
        host.visibility = Window.Minimized
        cameBack("2026-12-20T12:00:00.000Z")
        compare(seen(), 1, "minimised")
        host.visibility = Window.Windowed
        host.requestActivate()
        tryVerify(() => seen() === 2, 5000, "the window is back")

        const other = createTemporaryObject(otherWindowComponent, tc)
        other.requestActivate()
        tryVerify(() => host.activeFocusItem === null, 5000)
        cameBack("2026-12-20T12:10:00.000Z")
        compare(seen(), 2, "another window in front")
        host.requestActivate()
        tryVerify(() => seen() === 3, 5000, "this window in front again")

        OpenPrompts.count += 1
        cameBack("2026-12-20T12:20:00.000Z")
        compare(seen(), 3, "a confirmation open")
        OpenPrompts.count -= 1
        tryVerify(() => seen() === 4, 5000, "the confirmation is answered")

        cameBack("2026-12-20T12:30:00.000Z")
        tryVerify(() => seen() === 5, 5000, "it came back while its page was up")

        panel.exportButton.click()
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(TestFiles.newDir("bundle-over-finding"))))
        tryVerify(() => panel.bundlePreview.opened, 5000)
        cameBack("2026-12-20T13:00:00.000Z")
        compare(seen(), 5, "under the preview")
        panel.bundlePreview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => seen() === 6, 5000, "the preview is gone")

        // Back on screen by a link to another finding: that marks nothing.
        wait(1100)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "dismissed"})
        const late = nextCall(core, isTool("diagnostics.finding"))
        panel.visible = false
        answered[late.id] = true
        core.respond(late.id, ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back", last_at: "2026-12-20T14:00:00.000Z"}), [])))
        tryVerify(() => panel.findingDetail.finding.last_at === "2026-12-20T14:00:00.000Z", 5000)
        panel.visible = true
        panel.showFinding("F-0a1b2d")
        wait(50)
        compare(seen(), 6, "a link brought the panel back on another finding")
    }

    // Twenty findings, more than the view holds.
    function manyFindings() {
        return Array.from({length: 20}, (_, i) => Shapes.finding({id: "F-0b00" + (10 + i)}))
    }

    // A page scrolled out of the view, under it or over it, isn't shown: a finding that comes back
    // meanwhile is marked once its page is scrolled to.
    function test_a_finding_scrolled_out_of_view_isnt_seen() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 400
        load(core)
        const all = manyFindings()
        const f = all[0]
        loadDiagnostics(core, all)
        tryVerify(() => panel.findingsList.repeater.count === 20, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        const scroller = panel.scroller
        const seen = () => callsOf(core, "diagnostics.seen").length
        panel.showFinding(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryVerify(() => seen() === 1, 5000, "its page is in view")
        for (const [where, y, at] of [["over the view", () => scroller.contentHeight - scroller.height, "2026-12-20T12:00:00.000Z"],
                                      ["under the view", () => 0, "2026-12-20T12:10:00.000Z"]]) {
            const before = seen()
            scroller.contentY = y()
            verify(!inView(panel, panel.findingDetail), where)
            wait(1100)
            core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "came_back", was: "dismissed"})
            answer(core, isTool("diagnostics.finding"),
                   ok(Shapes.findingDetail(Object.assign({}, f, {state: "came_back", last_at: at}), [])))
            tryVerify(() => panel.findingDetail.finding.last_at === at, 5000)
            wait(50)
            compare(seen(), before, where)
            scroller.contentY = panel.findingDetail.y - 100
            tryVerify(() => seen() === before + 1, 5000, where + ", then scrolled to")
        }
    }

    // Space on row `n`, which gets the keyboard focus first, once the list is laid out: nobody can
    // press a row that isn't drawn yet, and a press goes by where the page is.
    function pressRow(panel, n) {
        const rows = findingRows(panel)
        const row = rows[n]
        tryVerify(() => rows.every((r, i) => r.height > 0 && r.height >= r.button.height
                                             && (i === 0 || r.y >= rows[i - 1].y + rows[i - 1].height))
                        && panel.findingsList.height > rows[rows.length - 1].y + rows[rows.length - 1].height,
                  5000, "the list is laid out")
        row.button.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => row.button.activeFocus, 2000)
        keyClick(Qt.Key_Space)
    }

    // A long list: the page of the row pressed comes into view, as a link's does, and the keyboard
    // goes with it, so the next Tab goes on from the page.
    function test_a_rows_page_comes_into_view() { // spec: QA-113, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 400
        load(core)
        loadDiagnostics(core, manyFindings())
        tryVerify(() => panel.findingsList.repeater.count === 20, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        const detail = panel.findingDetail
        const row = findingRows(panel)[0]
        pressRow(panel, 0)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(row.finding, [])))
        tryVerify(() => detail.y > panel.scroller.height, 5000, "laid out under the list")
        tryVerify(() => inView(panel, detail), 5000)
        const header = find(detail, i => i.objectName === "findingPage").header
        tryVerify(() => header.activeFocus, 5000, "the keyboard: " + host.activeFocusItem)
        verify(inView(panel, header))
        keyClick(Qt.Key_Tab)
        verify(holds(detail, host.activeFocusItem), "Tab goes on in the page: " + host.activeFocusItem)
        verify(inView(panel, host.activeFocusItem))
    }

    // A short list, its page under it in view: rows are pressed one after another, and neither the
    // list nor the keyboard moves.
    function test_a_page_in_view_leaves_the_list_where_it_is() { // spec: QA-113, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 700
        load(core)
        loadDiagnostics(core, manyFindings().slice(0, 3))
        tryVerify(() => panel.findingsList.repeater.count === 3, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        for (const n of [0, 1, 2]) {
            const row = findingRows(panel)[n]
            pressRow(panel, n)
            answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(row.finding, [])))
            tryVerify(() => panel.findingDetail.finding && panel.findingDetail.finding.id === row.findingId, 5000)
            wait(50)
            compare(panel.scroller.contentY, 0, "row " + n)
            verify(inView(panel, panel.findingDetail))
            verify(row.button.activeFocus, "row " + n + ", the keyboard: " + host.activeFocusItem)
        }
    }

    // The panel in the window in front with `count` findings, the first one's row pressed.
    function pressedFirstRow(count) {
        const core = makeCore()
        const panel = makePanel(core)
        const host = panel.Window.window
        host.height = 400
        load(core)
        const all = manyFindings().slice(0, count)
        loadDiagnostics(core, all)
        tryVerify(() => panel.findingsList.repeater.count === count, 5000)
        host.requestActivate()
        tryVerify(() => host.active, 5000)
        const finding = findingRows(panel)[0].finding
        pressRow(panel, 0)
        return {core: core, panel: panel, host: host, all: all, finding: finding}
    }

    // The list read again: its rows are made anew, and the one that had the keyboard gets it back.
    function rereadList(s) {
        const old = findingRows(s.panel)[0].button
        verify(old.activeFocus, "the keyboard is on the row: " + s.host.activeFocusItem)
        const other = s.all.find(f => f.id !== s.finding.id)
        s.core.emit("diagnostics", "event", {kind: "finding_changed", finding: other.id, state: "ongoing", was: "new"})
        answer(s.core, isTool("diagnostics.findings"),
               ok({findings: s.all.map(f => f === other ? Object.assign({}, f, {state: "ongoing"}) : f)}))
        tryVerify(() => {
            const row = findingRows(s.panel).find(r => r && r.findingId === s.finding.id)
            return row && row.button !== old && row.button.activeFocus
        }, 5000, "the new row has the keyboard: " + s.host.activeFocusItem)
    }

    // You read down a page while the list is read again, as it is once the finding is marked seen:
    // the view stays. Tab then moves the focus, and the view with it.
    function test_a_list_read_again_leaves_the_view() { // spec: QA-113, APP-156
        const s = pressedFirstRow(3)
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(s.finding, [])))
        answer(s.core, isTool("diagnostics.seen"), ok({}))
        s.panel.scroller.contentY = 260
        rereadList(s)
        compare(s.panel.scroller.contentY, 260)
        verify(!inView(s.panel, s.host.activeFocusItem))
        keyClick(Qt.Key_Tab)
        verify(holds(s.panel.findingsList, s.host.activeFocusItem), "the next row: " + s.host.activeFocusItem)
        verify(inView(s.panel, s.host.activeFocusItem), "a move of the focus scrolls to it")
    }

    // The list read again before the pressed row's finding is there: its page stays in view, and
    // gets the keyboard as ever.
    function test_a_list_read_again_leaves_the_page_waited_for() { // spec: QA-113, APP-156
        const s = pressedFirstRow(20)
        const detail = s.panel.findingDetail
        tryVerify(() => detail.y > s.panel.scroller.height && inView(s.panel, detail), 5000)
        rereadList(s)
        verify(inView(s.panel, detail))
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(s.finding, [])))
        const header = find(detail, i => i.objectName === "findingPage").header
        tryVerify(() => header.activeFocus, 5000, "the keyboard: " + s.host.activeFocusItem)
    }

    // Another window in front and back again, before the pressed row's finding is there.
    function test_a_window_brought_back_leaves_the_view() { // spec: QA-113, APP-156
        const s = pressedFirstRow(20)
        const detail = s.panel.findingDetail
        tryVerify(() => detail.y > s.panel.scroller.height && inView(s.panel, detail), 5000)
        const other = createTemporaryObject(otherWindowComponent, tc)
        other.requestActivate()
        tryVerify(() => s.host.activeFocusItem === null, 5000)
        s.host.requestActivate()
        tryVerify(() => findingRows(s.panel)[0].button.activeFocus, 5000)
        verify(inView(s.panel, detail))
    }

    // A row pressed with the page's heading in view, whose finding is no longer kept: the line that
    // says so is at the top of the list, and comes into view.
    function test_a_row_no_longer_kept_says_so_in_view() { // spec: QA-113
        const s = pressedFirstRow(20)
        s.host.height = 700
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(s.finding, [])))
        const detail = s.panel.findingDetail
        tryVerify(() => detail.finding !== null && detail.y > s.panel.scroller.height, 5000)
        s.panel.scroller.contentY = detail.y - 300
        const y = s.panel.scroller.contentY
        pressRow(s.panel, 19)
        compare(s.panel.scroller.contentY, y, "the page is in view")
        answer(s.core, isTool("diagnostics.finding"),
               failed({code: "diagnostics.finding_unknown", message: "Diagnostics holds no finding with that id"}))
        const line = find(s.panel.findingsList, i => i.objectName === "goneLine")
        tryVerify(() => line.visible, 5000)
        tryVerify(() => inView(s.panel, line), 5000)
    }

    // The link's finding comes into view as the panel fills, until you scroll: then it stays
    // where you put it.
    function test_a_links_finding_stays_in_view_until_you_scroll() { // spec: APP-020
        const core = makeCore()
        const panel = makePanel(core)
        panel.Window.window.height = 400
        panel.showFinding("F-0a1b2c")
        load(core)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Shapes.finding(), [])))
        loadDiagnostics(core, Shapes.quietFindings())
        tryVerify(() => panel.findingsList.repeater.count === 5, 5000)
        tryVerify(() => inView(panel, panel.findingDetail), 5000, "under the list that came later")
        verify(panel.scroller.contentY > 0)
        panel.scroller.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Home)
        compare(panel.scroller.contentY, 0)
        wait(1100)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: "F-0a1b30", state: "dismissed", was: "came_back"})
        answer(core, isTool("diagnostics.findings"), ok({findings: Shapes.quietFindings().slice(2)}))
        tryVerify(() => panel.findingsList.repeater.count === 3, 5000)
        wait(50)
        compare(panel.scroller.contentY, 0, "where you scrolled to")
    }
}
