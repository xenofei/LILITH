// Diagnostics' findings, their pages and fixes, its health card and the suggested setup (QA-111 to
// QA-117), and the owner's words everywhere in the panel.
import QtQuick
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes
import "ConfirmShapes.js" as Confirm
import "../qml/panels/diagnostics/DiagnosticsText.js" as Words

DiagnosticsCase {
    id: tc
    name: "DiagnosticsFindings"

    // --- The quiet panel: status line, findings, fixes, pages, suggested setup -----------------

    // The finding's page's texts but its id line, the one place an id is shown: that line is there
    // once and says exactly the finding's id.
    function detailTexts(panel) {
        const line = "Finding ID: " + panel.findingDetail.findingId
        const all = texts(panel.findingDetail)
        compare(all.filter(t => t === line).length, 1, "the id line: " + all.join(" | "))
        return all.filter(t => t !== line)
    }

    // The panel's texts that are Diagnostics' own: the status line, the findings, the opened
    // finding, the suggested setup and the health card.
    function ownTexts(panel) {
        return [].concat(texts(panel.statusLine), texts(panel.findingsList), detailTexts(panel),
                         texts(panel.suggestedSetup), texts(panel.healthCard))
    }

    function test_the_status_line_says_one_of_three_things() { // spec: QA-116, QA-117
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        compare(panel.statusLine.line, "Diagnostics hasn't answered yet")
        loadDiagnostics(core, [])
        tryCompare(panel.statusLine, "line", "All checks pass", 5000)
        verify(shows(panel.statusLine, "All checks pass"))
        const reread = findings => {
            core.emit("diagnostics", "event", {kind: "finding_changed", finding: "F-0a1b2c", state: "new", was: null})
            answer(core, isTool("diagnostics.findings"), ok({findings: findings}))
        }
        // One needs you; a verifying one, a quiet one and one its open cause caused don't count.
        const cause = Shapes.finding()
        reread([cause,
                Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210", state: "verifying"}),
                Shapes.finding({id: "F-0a1b2e", code: "confirm.denied", place: "process:lil-core", needs_you: false}),
                Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans", caused_by: cause.id})])
        tryCompare(panel.statusLine, "line", "1 thing needs you", 5000)
        // Snoozed and came back count.
        wait(1100)
        reread([cause, Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210", state: "snoozed",
                                       snoozed_until: "2026-12-21T10:00:00.000Z"}),
                Shapes.finding({id: "F-0a1b30", code: "comfyui.out_of_memory", place: "engine:comfyui", state: "came_back"})])
        tryCompare(panel.statusLine, "line", "3 things need you", 5000)
        // Diagnostics' own store keeps this run in memory.
        core.emit("diagnostics", "event", Object.assign({kind: "health"}, Shapes.diagnosticsHealth({store: "memory_only"})))
        tryCompare(panel.statusLine, "line", "Diagnostics itself has a problem", 5000)
        verify(panel.healthCard.warning, "the health card follows the event")
        for (const t of texts(panel.statusLine))
            verify(!/score|%|\d+ ?\/ ?\d+/i.test(t), "no score: " + t)
    }

    function test_the_findings_are_grouped_needs_you_first() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const cause = Shapes.finding({place: "workspace:fedcba9876543210"})
        const findings = [
            Shapes.finding({id: "F-0a1b2e", code: "confirm.denied", place: "process:lil-core", needs_you: false}),
            Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans", caused_by: cause.id}),
            cause,
            Shapes.finding({id: "F-0a1b2d", place: "workspace:0123456789abcdef", state: "ongoing", occurrences: 3}),
            Shapes.finding({id: "F-0a1b31", state: "verified_fixed"})
        ]
        loadDiagnostics(core, findings)
        tryVerify(() => panel.findingsList.repeater.count === 4, 5000, "the open ones")
        const order = findingRows(panel).map(r => r.findingId)
        compare(order, ["F-0a1b2d", "F-0a1b2c", "F-0a1b2f", "F-0a1b2e"],
                "those that need you first, by code and place, a caused one after its cause")
        const headings = findingRows(panel).filter(r => r.startsGroup).map(r => r.finding.code)
        compare(headings, ["store.orphan", "confirm.denied"], "a heading per code of the roots")
        verify(shows(panel.findingsList, Words.findingTitle(core, "store.orphan")))
        // A caused finding sits under its cause and says its own title on its row: the workspace's
        // orphans read apart from the orphan that causes them.
        verify(shows(findingRows(panel)[2], "Orphans in the workspace: files no asset uses."),
               texts(findingRows(panel)[2]).join(" | "))
        verify(shows(panel.findingsList, "3 times, last"))
        // It counts with its cause, so it points to it and doesn't say it needs you; a reader
        // hears the cause's title.
        const caused = findingRows(panel)[2]
        const causeTitle = Words.findingTitle(core, "store.orphan").replace(/[.!?]$/, "")
        verify(shows(caused, "Comes with the finding above. Once, last"), texts(caused).join(" | "))
        verify(!shows(caused, "Comes from:"), "the cause's title isn't drawn again")
        compare(caused.button.Accessible.description, "Comes from: " + causeTitle)
        verify(!shows(caused, "Needs you"), texts(caused).join(" | "))
        verify(shows(findingRows(panel)[1], "Needs you"), "its cause needs you")
        verifyPlainWords(texts(panel.findingsList), ["store.orphan", "confirm.denied", "check.workspace.orphans"])
        for (const row of findingRows(panel))
            verifyPlainWords([LilShim.accessibleOf(row.button).name], ["store.orphan", "confirm.denied", "check.workspace.orphans"])
    }

    // The findings LILITH doesn't check any more are the last group, under a heading and a line of
    // its own: listed as any other, without "Needs you" and out of the count, which is the core's own
    // of the same list (diagnostics_notify.rs, the_core_and_the_panel_count_the_same_list). A
    // page says why, offers Dismiss alone and no fix; checked again, it is as before.
    function test_what_isnt_checked_any_more_is_the_last_group() { // spec: QA-113, QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const path = Qt.resolvedUrl("../../../crates/lil-core/tests/fixtures/findings_counted.json").toString()
        const counted = JSON.parse(TestFiles.read(path.replace("file:///", "")))
        loadDiagnostics(core, counted.findings)
        answer(core, isTool("workspaces.list"), ok({workspaces: Shapes.workspacesWithAnOldOne(), next_cursor: null}))
        tryVerify(() => panel.findingsList.repeater.count === counted.findings.length, 5000)
        compare(panel.statusLine.line, counted.needs_you + " things need you")
        const rows = findingRows(panel)
        const away = counted.findings.filter(f => f.not_checked)
        verify(away.length > 1 && away.length < rows.length)
        const first = rows.length - away.length
        compare(rows.slice(first).map(r => r.finding.not_checked), away.map(() => true), "last")
        const heading = r => find(r, i => i.objectName === "notCheckedHeading")
        compare(rows.map((r, i) => heading(r).visible ? i : -1).filter(i => i >= 0), [first], "one heading")
        compare(heading(rows[first]).text, "Not checked any more")
        verify(shows(rows[first], Words.notCheckedLine))
        verify(shows(rows[0], "Needs you"), "the others are as before")
        for (const r of rows.slice(first)) {
            verify(r.startsGroup && shows(r, Words.findingTitle(core, r.finding.code)), "its own title")
            verify(!shows(r, "Needs you") && LilShim.accessibleOf(r.button).name.endsWith("not checked any more"),
                   LilShim.accessibleOf(r.button).name)
        }

        const f = away.find(f => f.code === "store.orphan")
        const detail = panel.findingDetail
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryVerify(() => shows(detail, Words.notCheckedText(f)), 5000, texts(detail).join(" | "))
        verify(Words.notCheckedText(f).indexOf("this workspace isn't open and isn't the default") > 0)
        verify(Words.notCheckedText(Shapes.notCheckedFindings()[1]).indexOf("doesn't use this drive any more") > 0)
        // The way back stands right under "What to do", and nothing else speaks of buttons.
        const page = find(detail, i => i.objectName === "findingPage")
        const note = find(page, i => i.objectName === "todoNote")
        const todo = find(page, i => i.objectName === "todo")
        compare(note.text, "The buttons this page names come back once LILITH checks there again: make this workspace the default first.")
        verify(note.visible && note.parent === todo.parent)
        tryVerify(() => note.y > todo.y, 5000)
        verify(!shows(detail, "No button fixes this: do what the page says under What to do."))
        const offered = ["fedcba9876543210"]
        compare(Words.notCheckedTodo(core, Shapes.finding({code: "manifest.needs_repair", place: f.place, not_checked: true}),
                                     offered), "To have LILITH check this again, make this workspace the default.")
        compare(Words.notCheckedTodo(core, Shapes.notCheckedFindings()[1], offered), "", "a full drive's page names no button")
        compare(Words.notCheckedTodo(core, f, []), "", "not listed, or the list isn't read")
        const removed = Shapes.notCheckedFindings()[2]
        verify(Words.notCheckedText(removed).indexOf("this backup drive was removed") > 0)
        verify(Words.notCheckedTodo(core, removed, []).indexOf("there is nothing to do: dismiss this") > 0)
        compare(Words.placeText(core, removed.place, {}), "a backup drive")
        compare(Words.placeText(core, "check:backup.restic", {}), "a setup check")
        const actions = [0, 1, 2, 3, 4].map(i => detail.actionRepeater.itemAt(i)).filter(b => b.visible)
        compare(actions.map(b => b.text), ["Dismiss"])
        verifyPlainWords(ownTexts(panel), counted.findings.map(f => f.code))

        // With its folder gone the app can't make it the default, so the page doesn't say to.
        wait(1100)
        core.emit("diagnostics", "event", Object.assign({kind: "health"}, Shapes.diagnosticsHealth()))
        const gone = Shapes.workspacesWithAnOldOne().map(w => Object.assign({}, w, {missing: !w.default}))
        answer(core, isTool("workspaces.list"), ok({workspaces: gone, next_cursor: null}))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        answer(core, isTool("diagnostics.findings"), ok({findings: counted.findings}))
        tryVerify(() => !note.visible, 5000)
        verify(shows(detail, Words.notCheckedText(f)))

        wait(1100)
        const back = Object.assign({}, f, {not_checked: undefined})
        // The core has no event for the move: its `health` brings both reads.
        core.emit("diagnostics", "event", Object.assign({kind: "health"}, Shapes.diagnosticsHealth()))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(back, [])))
        answer(core, isTool("diagnostics.findings"), ok({findings: counted.findings.map(o => o.id === f.id ? back : o)}))
        tryCompare(panel.statusLine, "line", (counted.needs_you + 1) + " things need you", 5000)
        tryVerify(() => !shows(detail, Words.notCheckedText(f)) && button(detail, "Mark as fixed") !== null, 5000)
        verify(!note.visible)
    }

    // Faults of different operations of the core's own code read apart: by what the core was doing
    // where that has words, else by the operation's id in small print; a reader hears both.
    function test_two_core_faults_read_apart() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const places = ["process:lil-core:server.shutdown", "process:lil-core:tools.dispatch",
                        "process:lil-core:transport.connection", "workspace:0123456789abcdef:index.actor"]
        const findings = places.map((p, i) => Shapes.finding({id: "F-0a1b2" + i, code: "core.bug", place: p, needs_you: true}))
        loadDiagnostics(core, findings)
        tryVerify(() => panel.findingsList.repeater.count === 4, 5000)
        const rows = findingRows(panel)
        verify(shows(rows[0], "The core, while shutting down") || shows(rows[0], "the core, while shutting down"),
               texts(rows[0]).join(" | "))
        verify(!find(rows[0], i => i.objectName === "operationLine").visible)
        const small = find(rows[1], i => i.objectName === "operationLine")
        compare(small.text, "Operation: tools.dispatch")
        verify(small.visible && small.font.pixelSize < Theme.fontSize)
        verify(shows(rows[3], "while using the index"), texts(rows[3]).join(" | "))
        const said = rows.map(r => LilShim.accessibleOf(r.button).name)
        compare(new Set(said).size, 4, said.join(" | "))
        verify(said[1].indexOf("Operation: tools.dispatch") > 0, said[1])
        // The page tells them apart as the list does.
        panel.findingsList.selected(findings[1].id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(findings[1], [])))
        tryVerify(() => shows(panel.findingDetail, "Operation: tools.dispatch"), 5000, texts(panel.findingDetail).join(" | "))
    }

    // What a finding's page says of its claim and of what can test it: `over` its fields, `line` the
    // claim's, `marks` whether "Mark as fixed" is offered.
    function test_a_page_says_what_its_good_runs_prove_data() { // spec: QA-114
        const verifying = (code, place, claim) => ({code: code, place: place, state: "verifying",
                                                    claim: Object.assign({by: "you", at: "2026-12-20T10:00:00.000Z"}, claim)})
        const render = "process:lil-core:thumbs.render"
        const next = " good sessions. A session counts the next time you open LILITH."
        return [
            {tag: "other files only", over: Object.assign(verifying("core.bug", render, {good_runs: 5}), {state: "verified_fixed"}),
             line: "It worked 5 times since, but not yet with the file that failed.", marks: false},
            {tag: "the file too", over: verifying("core.bug", render, {good_runs: 1, failed_ran: true}),
             line: "It worked once since.", marks: false},
            {tag: "no run yet", over: verifying("core.bug", render, {}), line: "", marks: false},
            {tag: "frozen", over: verifying("ui.frozen", "process:lil-image", {}), line: "0 of 5" + next, marks: false},
            {tag: "warning", over: verifying("ui.qt_warning", "qml:apps/lil-ui-kit/qml/Main.qml:3 (qml)", {good_runs: 4}),
             line: "4 of 5" + next, marks: false},
            {tag: "silent core", over: verifying("core.not_answering", "process:lil-image", {good_runs: 1}),
             line: "1 of 5" + next, marks: false},
            {tag: "other runs", over: verifying("store.file_unusable", "file:suite.toml", {good_runs: 3}), line: "", marks: false},
            {tag: "not claimed", over: {code: "ui.qt_warning", place: "qml:apps/lil-ui-kit/qml/Main.qml:3 (qml)", state: "new"},
             line: "", marks: true},
            {tag: "no file", over: {code: "ui.qt_warning", place: "qt:lil.shim", state: "new"}, line: "", untestable: true, marks: false},
            // Claimed by a commit or an agent: nothing on its page or its row says it is checked.
            {tag: "no file, claimed", over: verifying("ui.qt_warning", "qt:lil.shim", {}), line: "", untestable: true, marks: false}
        ]
    }

    function test_a_page_says_what_its_good_runs_prove(row) { // spec: QA-114, QA-118
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding(row.over)
        loadDiagnostics(core, [f])
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        const detail = panel.findingDetail
        tryVerify(() => detail.finding !== null, 5000)
        const line = find(detail, i => i.objectName === "claimLine" && i.visible)
        compare(line ? line.text : "", row.line)
        const untested = find(detail, i => i.objectName === "onlyDismissedLine" && i.visible)
        compare(untested !== null, row.untestable === true)
        const checked = Words.stateText(core, Shapes.finding({state: "verifying"}))
        compare(shows(detail, checked), f.state === "verifying" && !row.untestable, texts(detail).join(" | "))
        compare(shows(panel.findingsList, checked), f.state === "verifying" && !row.untestable)
        if (untested && f.claim)
            verify(untested.text.startsWith("It was marked as fixed, but"), untested.text)
        const open = f.state !== "verified_fixed"
        compare(find(detail, i => i.objectName === "markFixed").visible, row.marks)
        compare(find(detail, i => i.objectName === "dismiss").visible, open)
    }

    // The workspace's orphans standing alone (no orphan finding above them): the same short title
    // heads their group and their page, and the page's "What happened" keeps its whole sentence.
    function test_the_workspace_orphans_title_reads_alone() { // spec: QA-111, QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const title = "Orphans in the workspace: files no asset uses."
        const f = Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans",
                                  state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const row = findingRows(panel)[0]
        verify(row.startsGroup, "a group of its own")
        verify(shows(row, title), texts(row).join(" | "))
        verify(shows(row, "Needs you"), "it needs you, with no cause above it")
        compare(Words.findingTitle(core, f.code), title)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryCompare(panel.findingDetail, "title", title, 5000)
        const page = core.explanationPage("check.workspace.orphans")
        verify(page.happened.indexOf(title) < 0, "the page keeps its own sentence")
        tryVerify(() => shows(panel.findingDetail, "What happened: " + page.happened), 5000,
                  texts(panel.findingDetail).join(" | "))
    }

    // Two projects' files of one name are one finding: its page says which project each time was,
    // from the occurrence's data, and names them all together, also those too old to be listed.
    function test_a_findings_page_names_the_projects_it_happened_in() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({code: "store.file_unusable", place: "file:project.yaml", state: "ongoing", occurrences: 7})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const at = (n, data) => ({finding: f.id, at: "2026-12-20T10:0" + n + ":00.000Z", seq: n, repeats: 1,
                                  message: "It doesn't parse.", data: data})
        const occurrences = [at(1, {project: "harbor", path: "<path>"})]
        for (let n = 2; n < 8; ++n)
            occurrences.push(at(n, {project: "sketchbook", asset_id: "crane"}))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [], {occurrences: occurrences})))
        const detail = panel.findingDetail
        tryVerify(() => shows(detail, "It happened in more than one place: Asset sketchbook/crane, Project harbor"), 5000,
                  texts(detail).join(" | "))
        verify(shows(detail, ": Asset sketchbook/crane: It doesn't parse."), texts(detail).join(" | "))
        compare(Words.aboutText(core, {job_id: "j_1", project: 7}), "")
        compare(Words.aboutLine(core, occurrences.slice(1)), "", "one asset is on each line already")
        const many = ["a", "b", "c", "d", "e", "f", "g"].map(p => at(1, {project: p}))
        compare(Words.aboutLine(core, many), "It happened in more than one place: Project a, Project b, Project c, "
                + "Project d, Project e and at least 2 more")
    }

    function test_a_fix_button_runs_the_cores_fix_and_offers_undo() { // spec: QA-114, QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const putBack = Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")
        const trash = Shapes.fixOffer("orphan_trash", "Move the orphan to the trash", true, "undoable")
        const read = answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [putBack, trash])))
        compare(read.args, {id: f.id})
        tryCompare(panel.findingDetail.fixRepeater, "count", 2, 5000)
        compare(panel.findingDetail.fixRepeater.itemAt(0).text, "Put the orphan back")
        compare(panel.findingDetail.fixRepeater.itemAt(1).text, "Move the orphan to the trash")
        // Opening a new finding marks it seen.
        const seen = nextCall(core, isTool("diagnostics.seen"))
        compare(seen.args, {ids: [f.id]})
        // A fix that changes nothing first runs at once.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        const fix = answer(core, isTool("diagnostics.fix"), ok(Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done")))
        compare(fix.args, {finding: f.id, fix: "orphan_put_back"})
        tryVerify(() => shows(panel.findingDetail, "Done: Put the orphan back."), 5000, texts(panel.findingDetail).join(" | "))
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "verifying"}), [putBack, trash],
            {fix_runs: [Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done")]})))
        tryCompare(panel.findingDetail.undoRepeater, "count", 1, 5000)
        const undo = panel.findingDetail.undoRepeater.itemAt(0)
        compare(undo.text, "Undo: Put the orphan back")
        undo.click()
        const undone = answer(core, isTool("diagnostics.undo"), ok(Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "undone")))
        compare(undone.args, {fix_run: "fr_0123456789abcdef"})
        tryVerify(() => shows(panel.findingDetail, "Undone: Put the orphan back."), 5000)
        // A fix that asks first waits for your answer.
        panel.findingDetail.fixRepeater.itemAt(1).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_1", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        tryVerify(() => shows(panel.findingDetail, "Waiting for your answer in Confirmations: 'Move the orphan to the trash' runs only if you approve it."), 5000,
                  texts(panel.findingDetail).join(" | "))
        verifyPlainWords(detailTexts(panel), ["store.orphan"])
    }

    function clipboardText() {
        const a = new Uint8Array(Clipboard.clipboardBytes("text/plain"))
        let s = ""
        for (let i = 0; i < a.length; ++i)
            s += String.fromCharCode(a[i])
        return s
    }

    // The finding's id is one small line at the bottom of its page, open or closed, and Copy puts
    // the id alone on the clipboard (the offscreen platform's own, never this PC's).
    function test_a_findings_id_can_be_copied_from_its_page() { // spec: QA-113, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        const detail = panel.findingDetail
        verify(!detail.idLine.visible, "no finding opened")
        panel.findingsList.selected(f.id)
        verify(!detail.idLine.visible, "its page isn't read yet")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        for (const state of ["ongoing", "verified_fixed"]) {
            if (state !== "ongoing") {
                wait(1100)
                core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: state, was: "ongoing"})
                answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: state}), [])))
            }
            tryVerify(() => detail.finding && detail.finding.state === state, 5000)
            tryVerify(() => detail.idLine.visible, 5000, state)
            compare(detail.idLine.text, "Finding ID: F-0a1b2c")
            const last = texts(detail).slice(-2)
            compare(last, ["Finding ID: F-0a1b2c", "Copy"], state + ": at the bottom")
            compare(LilShim.accessibleOf(detail.copyIdButton).name, "Copy the finding ID")
            Clipboard.copyText("something else")
            detail.copyIdButton.forceActiveFocus(Qt.TabFocusReason)
            verify(detail.copyIdButton.activeFocus, "the keyboard reaches it")
            keyClick(Qt.Key_Space)
            compare(clipboardText(), "F-0a1b2c", state)
            verify(shows(detail, "Copied the finding ID."), texts(detail).join(" | "))
            detail.said("")
        }
    }

    function test_fix_buttons_are_only_the_cores() { // spec: QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        // A late heartbeat at an app's place: the core offers no fix, so there is no Restart.
        const late = Shapes.finding({code: "diagnostics.heartbeat_missed", place: "process:lil-image", state: "ongoing"})
        loadDiagnostics(core, [late])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(late.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(late, [])))
        tryVerify(() => shows(panel.findingDetail, "No button fixes this: do what the page says under What to do."), 5000)
        compare(panel.findingDetail.fixRepeater.count, 0)
        verify(button(panel, "Restart the core") === null)
        compare(callsOf(core, "diagnostics.seen"), [], "an ongoing finding is seen already")
    }

    function test_a_finding_shows_its_codes_page_and_a_failed_fix_its_errors() { // spec: QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"diagnostics.recent": ok({errors: [{code: "comfyui.out_of_memory", count: 1, first_at: "2026-12-20T09:00:00Z",
                                                        last_at: "2026-12-20T09:00:00Z", last_message: "Out of memory."}]})})
        const f = Shapes.finding({code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(f, [Shapes.fixOffer("run_check_again", "Run the check again", false, "nothing")],
                                       {known_issue: {id: "KI-1", title: "Git is too old.", fix: "Update Git for Windows.", state: "confirmed"},
                                        what_changed: {against: {kind: "core_start", key: "s", ended: "2026-12-19T10:00:00.000Z"},
                                                       fields: [{field: "git", change: "changed", was: "2.47.0", now: "2.40.0"}]}})))
        const page = core.explanationPage("check.git_floor")
        verify(page && page.happened !== "", "the page the suite ships")
        const section = find(panel.findingDetail, i => i.objectName === "findingPage")
        verify(section.visible && section.expanded, "shown, unfolded")
        // The card's title is the page's first sentence; "What happened" says only the rest.
        const title = Words.findingTitle(core, "check.git_floor")
        tryCompare(panel.findingDetail, "title", title, 5000)
        const rest = page.happened.slice(title.length).trim()
        tryVerify(() => shows(panel.findingDetail, "Why it matters: " + page.matters), 5000, texts(panel.findingDetail).join(" | "))
        if (rest !== "")
            verify(shows(panel.findingDetail, "What happened: " + rest))
        else
            verify(!shows(panel.findingDetail, "What happened:"), "nothing said twice")
        verify(shows(panel.findingDetail, "What to do: " + page.todo))
        verify(shows(panel.findingDetail, "Known issue (confirmed, not fixed yet): Git is too old. Update Git for Windows."))
        verify(shows(panel.findingDetail, "Git changed: 2.47.0 → 2.40.0"))
        // A fix that fails shows its error's page the same way.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), failed({code: "diagnostics.fix_failed", message: "The check couldn't run."}))
        const errorPage = find(panel.findingDetail.fixError, i => i.objectName === "errorPage")
        tryVerify(() => errorPage.visible, 5000)
        verify(shows(panel.findingDetail, "\"Run the check again\" didn't run: The check couldn't run."))
        errorPage.header.click()
        tryVerify(() => shows(panel.findingDetail, "What happened: " + core.explanationPage("diagnostics.fix_failed").happened), 5000)
        // A recent error opens its code's page too.
        const errorRowPage = find(panel.errors, i => i.objectName === "errorPage" && i.visible)
        verify(errorRowPage, "a recent error's page")
        verify(!errorRowPage.expanded)
        errorRowPage.header.click()
        tryVerify(() => shows(panel.errors, "What happened: " + core.explanationPage("comfyui.out_of_memory").happened), 5000)
    }

    // PDF-R22, PDF-R23: "Run the check again" goes out as `diagnostics.fix` with the fix id
    // `run_check_again`, the key the app's runtime keeps out of the oldest call's 15 s (with
    // `diagnostics.check_run`: runtime/tests.rs `a_check_is_long_and_a_quick_fix_is_aged`). With no
    // answer after the slow-call wait the card says so, and "Stop waiting" drops the call, gives
    // the buttons back and reads the finding again. A quick fix is timed as any call: it gets no
    // line, however long it waits.
    function test_a_slow_check_run_says_so_and_a_quick_fix_is_timed() { // spec: APP-034, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const detail = panel.findingDetail
        detail.slowWaitMs = 300
        const f = Shapes.finding({code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const fixes = [Shapes.fixOffer("run_check_again", "Run the check again", false, "nothing"),
                       Shapes.fixOffer("show_job", "Show the job", false, "nothing")]
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes)))
        tryVerify(() => detail.fixRepeater.count === 2, 5000)

        // The quick fix: no line, a full second past the slow-call wait.
        detail.fixRepeater.itemAt(1).click()
        const quick = nextCall(core, isTool("diagnostics.fix"))
        compare(quick.args.fix, "show_job")
        wait(detail.slowWaitMs + 1000)
        verify(!detail.slow && !detail.slowLine.visible, "a quick fix is timed, not slow")
        answered[quick.id] = true
        verify(core.respond(quick.id, ok({result: "done"})))
        tryVerify(() => !detail.running, 2000)
        // Its outcome reads the finding again.
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes)))

        // The check run: keyed by its fix id.
        detail.fixRepeater.itemAt(0).click()
        // Before anything runs the event loop: the timer can't have fired.
        verify(!detail.slowLine.visible, "no line before the slow-call wait")
        const check = nextCall(core, c => c.name === "diagnostics.fix" && c.args.fix === "run_check_again")
        compare(check.args, {finding: f.id, fix: "run_check_again"})
        verify(!detail.fixRepeater.itemAt(1).enabled, "the buttons wait for its answer")
        tryVerify(() => detail.slowLine.visible, detail.slowWaitMs + 2000)
        compare(detail.slowLine.text, "This is taking longer than usual.")
        compare(detail.slowLine.button.text, "Stop waiting")
        verify(shows(detail, "This is taking longer than usual."), texts(detail).join(" | "))
        const reads = callsOf(core, "diagnostics.finding").length

        // A click lands where the line is laid out: the line shows as `slow` turns true, and the
        // window places it at its next polish, so a click sent before that misses the button.
        verify(waitForPolish(detail.Window.window), "laid out")
        mouseClick(detail.slowLine.button)
        verify(core.cancelled.indexOf(check.id) >= 0, "the check's call is dropped here")
        answered[check.id] = true
        verify(!detail.running && detail.fixRepeater.itemAt(0).enabled, "the buttons are back")
        verify(!detail.slowLine.visible)
        tryVerify(() => callsOf(core, "diagnostics.finding").length > reads, 3000, "the finding is read again")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes)))

        // An answer in time: no line.
        detail.slowWaitMs = 5000
        detail.fixRepeater.itemAt(0).click()
        answer(core, c => c.name === "diagnostics.fix" && c.args.fix === "run_check_again", ok({result: "done"}))
        tryVerify(() => shows(detail, "Done: Run the check again."), 2000, texts(detail).join(" | "))
        verify(!detail.slowLine.visible)
    }

    // A check left running on finding A, then B opened and A again: the old call is its own.
    // Its slow wait shows no line on A, the buttons work, and its late answer changes nothing:
    // it neither ends a newer check started on A nor says its outcome. The newer check's line
    // and its "Stop waiting" are that check's.
    function test_a_check_left_running_belongs_to_its_own_call() { // spec: APP-034, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const detail = panel.findingDetail
        const a = Shapes.finding({code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        const b = Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui", state: "ongoing"})
        loadDiagnostics(core, [a, b])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        const fixes = [Shapes.fixOffer("run_check_again", "Run the check again", false, "nothing")]
        const checks = () => core.calls.filter(c => c.name === "diagnostics.fix" && c.args.fix === "run_check_again")

        panel.findingsList.selected(a.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(a, fixes)))
        tryVerify(() => detail.fixRepeater.count === 1, 5000)
        detail.slowWaitMs = 4000
        detail.fixRepeater.itemAt(0).click()
        tryVerify(() => checks().length === 1, 2000)
        const first = checks()[0]

        // B, then A again, well inside the first check's slow wait.
        panel.findingsList.selected(b.id)
        answer(core, c => c.name === "diagnostics.finding" && c.args.id === b.id, ok(Shapes.findingDetail(b, [])))
        panel.findingsList.selected(a.id)
        answer(core, c => c.name === "diagnostics.finding" && c.args.id === a.id, ok(Shapes.findingDetail(a, fixes)))
        tryVerify(() => detail.answer !== null && detail.fixRepeater.count === 1, 5000)
        verify(!detail.running && detail.fixRepeater.itemAt(0).enabled, "the buttons work")
        // Past the first check's slow wait: no line for a call this page no longer waits for.
        wait(4000 + 1000)
        verify(!detail.slow && !detail.slowLine.visible, "no slow line for the old call")
        compare(core.cancelled.indexOf(first.id), -1, "the old check goes on in the core")

        // A newer check on A.
        detail.slowWaitMs = 300
        detail.fixRepeater.itemAt(0).click()
        tryVerify(() => checks().length === 2, 2000)
        const second = checks()[1]
        verify(detail.running)
        // The old call's late answer: nothing changes.
        answered[first.id] = true
        verify(core.respond(first.id, ok({result: "done"})))
        wait(200)
        verify(detail.running, "the newer check still waits")
        verify(!shows(detail, "Done: Run the check again."), texts(detail).join(" | "))
        // The newer check's own line, and its Stop waiting drops it.
        tryVerify(() => detail.slowLine.visible, 300 + 2000)
        verify(waitForPolish(detail.Window.window), "laid out")
        mouseClick(detail.slowLine.button)
        verify(core.cancelled.indexOf(second.id) >= 0, "Stop waiting drops the newer check")
        verify(!detail.running && !detail.slowLine.visible)
    }

    function test_no_score_anywhere() { // spec: QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui"})])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        for (const t of ownTexts(panel))
            verify(!/score|rating|health of \d|\d+ ?%|\d+ ?\/ ?(10|100)\b/i.test(t), "no score: " + t)
    }

    function test_findings_by_keyboard_with_their_names() { // spec: APP-156, QA-113
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core)
        const f = Shapes.finding()
        const info = Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})
        loadDiagnostics(core, [f, Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui"})], null, [info])
        tryVerify(() => panel.findingsList.repeater.count === 2 && panel.suggestedSetup.visible, 5000)
        panel.Window.window.requestActivate()
        tryVerify(() => panel.Window.window.active, 5000)
        const row = findingRows(panel).find(r => r.findingId === f.id)
        row.button.forceActiveFocus(Qt.TabFocusReason)
        verify(row.button.activeFocus)
        keyClick(Qt.Key_Return)
        compare(panel.selectedFinding, f.id, "Enter opens it")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        // A re-read keeps the keyboard on its row.
        core.emit("diagnostics", "event", {kind: "failure", code: "store.orphan", place: f.place, finding: f.id, message: "Again."})
        answer(core, isTool("diagnostics.findings"), ok({findings: [Object.assign({}, f, {occurrences: 2}),
                                                                     Shapes.finding({id: "F-0a1b2d", code: "comfyui.out_of_memory", place: "engine:comfyui"})]}))
        tryVerify(() => shows(panel.findingsList, "2 times"), 5000)
        tryVerify(() => findingRows(panel).find(r => r.findingId === f.id).button.activeFocus, 5000, "the focus stays on its row")
        const name = LilShim.accessibleOf(findingRows(panel).find(r => r.findingId === f.id).button).name
        verify(name.indexOf("needs you") >= 0 && name.indexOf("at a workspace") >= 0, name)
        wait(100)
        compare(walk.report(panel), [])
    }

    function test_suggested_setup_asks_first_and_hides_when_ok() { // spec: QA-112
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [], null, [Shapes.checkInfo({state: "ok"})])
        tryVerify(() => panel.checksRead.loaded, 5000)
        verify(!panel.suggestedSetup.visible, "hidden while the check is ok")
        core.emit("diagnostics", "event", {kind: "check_ran", check: "claude.rules", state: "info"})
        answer(core, isTool("diagnostics.checks"), ok({checks: [Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})]}))
        tryVerify(() => panel.suggestedSetup.visible, 5000)
        verify(shows(panel.suggestedSetup, Shapes.claudeRulesSuggestion().text))
        compare(panel.findingsList.repeater.count, 0, "no finding is opened")
        compare(panel.statusLine.line, "All checks pass")
        const add = button(panel.suggestedSetup, "Add the Claude Code rules")
        verify(add, "its one button")
        add.click()
        const call = answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_2", retry_token: "rt",
                                                                                        expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        compare(call.args, {check: "claude.rules", fix: "claude_rules"})
        tryVerify(() => shows(panel.suggestedSetup, "Waiting for your answer in Confirmations: the confirmation lists what 'Add the Claude Code rules' adds, and nothing is added unless you approve it."), 5000)
        verifyPlainWords(texts(panel.suggestedSetup), ["check.claude.rules"])
        // An expired confirmation: the line goes, and the suggestion stays.
        core.emit("confirmations", "event", {kind: "expired", confirmation: {id: "cf_2", state: "expired"}})
        tryVerify(() => !shows(panel.suggestedSetup, "Waiting for your answer"), 5000, texts(panel.suggestedSetup).join(" | "))
        verify(panel.suggestedSetup.visible)
        // Approved, the check runs again: ok, and the section goes.
        wait(1100)
        core.emit("diagnostics", "event", {kind: "check_ran", check: "claude.rules", state: "ok"})
        answer(core, isTool("diagnostics.checks"), ok({checks: [Shapes.checkInfo({state: "ok"})]}))
        tryVerify(() => !panel.suggestedSetup.visible, 5000)
    }

    function test_another_finding_opened_has_its_buttons_on() { // spec: QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        const g = Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210", state: "ongoing"})
        loadDiagnostics(core, [f, g])
        tryVerify(() => panel.findingsList.repeater.count === 2, 5000)
        const putBack = Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [putBack])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        panel.findingDetail.fixRepeater.itemAt(0).click()
        const out = nextCall(core, isTool("diagnostics.fix"))
        verify(!panel.findingDetail.fixRepeater.itemAt(0).enabled, "off while its fix runs")
        // Another finding opened while that fix is still out.
        panel.findingsList.selected(g.id)
        answer(core, c => c.name === "diagnostics.finding" && c.args.id === g.id, ok(Shapes.findingDetail(g, [putBack])))
        tryVerify(() => panel.findingDetail.finding && panel.findingDetail.finding.id === g.id, 5000)
        tryVerify(() => panel.findingDetail.fixRepeater.count === 1 && panel.findingDetail.fixRepeater.itemAt(0).enabled, 5000,
                  "its buttons are on")
        // The first finding's fix ends: nothing of it shows on this one.
        answered[out.id] = true
        verify(core.respond(out.id, ok(Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done"))))
        wait(100)
        verify(!shows(panel.findingDetail, "Done: Put the orphan back."), texts(panel.findingDetail).join(" | "))
        verify(panel.findingDetail.fixRepeater.itemAt(0).enabled)
    }

    // --- Errors with their pages, plain words, answers that end -------------------------------

    // QA-111: a read the panel shows failing shows its error's page, folded: the status line's
    // findings read and a card's read alike.
    function test_a_read_error_shows_its_page() { // spec: QA-111, QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"telemetry.snapshot": failed({code: "state.unavailable", message: "The state database is busy."})})
        answer(core, isTool("diagnostics.findings"), failed({code: "state.unavailable", message: "The state database is busy."}))
        answer(core, isTool("diagnostics.health"), ok(Shapes.diagnosticsHealth()))
        answer(core, isTool("diagnostics.checks"), ok({checks: [Shapes.checkInfo()]}))
        const page = core.explanationPage("state.unavailable")
        verify(page && page.happened !== "", "the page the suite ships")
        const line = panel.statusLine.errorLine
        tryVerify(() => line.visible && line.text === "The state database is busy.", 5000, line.text)
        verify(line.page.visible && !line.page.expanded, "its page, folded")
        line.page.header.click()
        tryVerify(() => shows(panel.statusLine, "What happened: " + page.happened), 5000, texts(panel.statusLine).join(" | "))
        verifyPlainWords(texts(panel.statusLine), ["state.unavailable"])
        // A card's read: the telemetry summary's.
        const cardPage = find(panel.telemetry, i => i.objectName === "errorPage" && i.visible)
        verify(cardPage, "the card's error has its page")
        verify(shows(panel.telemetry, "The state database is busy."))
    }

    // The newest read of the findings failed: the line keeps its words (QA-116's three forms) but
    // isn't shown as good, the error says why, nothing claims that no finding is open, and the
    // panel reads again by itself.
    function test_a_failed_reread_isnt_shown_as_all_clear() { // spec: QA-116, APP-033
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [])
        tryCompare(panel.statusLine, "line", "All checks pass", 5000)
        const line = find(panel.statusLine, i => i.objectName === "statusLine")
        verify(Qt.colorEqual(line.color, Theme.ok))
        const none = "Nothing is open: Diagnostics has found no problem."
        verify(shows(panel.findingsList, none))
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: "F-0a1b2c", state: "new", was: null})
        answer(core, isTool("diagnostics.findings"), failed({code: "state.unavailable", message: "The state database is busy."}))
        const error = panel.statusLine.errorLine
        tryVerify(() => error.visible && error.text.indexOf("The state database is busy.") >= 0, 5000, error.text)
        verify(error.page.visible, "its page")
        compare(panel.statusLine.line, "All checks pass")
        verify(!Qt.colorEqual(line.color, Theme.ok), "not in the good colour")
        verify(!shows(panel.findingsList, none), texts(panel.findingsList).join(" | "))
        // No event follows: it reads again once its wait is over.
        answer(core, isTool("diagnostics.findings"), ok({findings: []}))
        tryVerify(() => !error.visible && Qt.colorEqual(line.color, Theme.ok), 5000)
        verify(shows(panel.findingsList, none))
    }

    // Diagnostics' own health in plain words: a drop's reason as what happened, a late check
    // counted, never named by its id.
    function test_the_health_card_is_in_plain_words() { // spec: QA-117
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [], Shapes.diagnosticsHealth({
            dropped: {client_queue_full: 0, payload_too_large: 1, store_queue_full: 0},
            heartbeats: [{id: "git_floor", last_run: "2026-12-19T10:00:00.000Z", interval_s: 21600, late: true},
                         {id: "ui:image/frozen_interface", last_run: null, interval_s: 5, late: false}]}))
        tryVerify(() => panel.healthCard.health !== null, 5000)
        verify(shows(panel.healthCard, "Events dropped: 1 (1 too large to send)"), texts(panel.healthCard).join(" | "))
        verify(shows(panel.healthCard, "1 check is late"))
        verifyPlainWords(texts(panel.healthCard), ["client_queue_full", "payload_too_large", "store_queue_full", "git_floor",
                                                   "frozen_interface", "ui:image"])
    }

    // An open finding: what the panel says after an asked fix stays true whatever you answer, and
    // a fix you approved that then fails says so in words, with its error's page.
    function test_an_approved_fix_that_fails_says_why() { // spec: QA-112, QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        const trash = Shapes.fixOffer("orphan_trash", "Move the orphan to the trash", true, "undoable")
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [trash])))
        tryCompare(panel.findingDetail.fixRepeater, "count", 1, 5000)
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_1", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        const sent = "Waiting for your answer in Confirmations: 'Move the orphan to the trash' runs only if you approve it."
        tryVerify(() => shows(panel.findingDetail, sent), 5000, texts(panel.findingDetail).join(" | "))
        // Another fix's run, or an undo, says nothing of this one.
        core.emit("diagnostics", "event", {kind: "fix_ran", fix_run: "fr_0000000000000001", finding: f.id,
                                           fix: "orphan_put_back", result: "done"})
        wait(100)
        verify(shows(panel.findingDetail, sent))
        // Another confirmation's end says nothing of this one either.
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_9", state: "denied"}})
        wait(100)
        verify(shows(panel.findingDetail, sent))
        // Approved: the line that waited goes as the confirmation ends.
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_1", state: "approved"}})
        tryVerify(() => !shows(panel.findingDetail, sent), 5000, texts(panel.findingDetail).join(" | "))
        // It ran and failed.
        core.emit("diagnostics", "event", {kind: "fix_ran", fix_run: "fr_0000000000000002", finding: f.id,
                                           fix: "orphan_trash", result: "failed",
                                           error: {code: "diagnostics.fix_failed", message: "The trash can't be reached."}})
        const error = panel.findingDetail.fixError
        tryVerify(() => error.visible, 5000, texts(panel.findingDetail).join(" | "))
        compare(error.text, "\"Move the orphan to the trash\" didn't work. The trash can't be reached.")
        verify(!shows(panel.findingDetail, sent), "the line that waited is gone")
        verify(error.page.visible && !error.page.expanded)
        error.page.header.click()
        tryVerify(() => shows(error, "What happened: " + core.explanationPage("diagnostics.fix_failed").happened), 5000)
        // Approved again, it ran: done.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_2", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        tryVerify(() => shows(panel.findingDetail, sent) && !error.visible, 5000)
        // Denied: the line goes and nothing ran.
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_2", state: "denied"}})
        tryVerify(() => !shows(panel.findingDetail, sent), 5000, texts(panel.findingDetail).join(" | "))
        // Asked once more and approved: done.
        panel.findingDetail.fixRepeater.itemAt(0).click()
        answer(core, isTool("diagnostics.fix"), ok({pending_confirmation: {confirmation_id: "cf_3", retry_token: "rt",
                                                                           expires_at: "2026-12-20T10:35:00.000Z", covers: ["confirm"]}}))
        tryVerify(() => shows(panel.findingDetail, sent), 5000)
        core.emit("confirmations", "event", {kind: "answered", confirmation: {id: "cf_3", state: "approved"}})
        core.emit("diagnostics", "event", {kind: "fix_ran", fix_run: "fr_0000000000000003", finding: f.id,
                                           fix: "orphan_trash", result: "done"})
        tryVerify(() => shows(panel.findingDetail, "Done: Move the orphan to the trash."), 5000, texts(panel.findingDetail).join(" | "))
        verifyPlainWords(detailTexts(panel), ["store.orphan", "diagnostics.fix_failed"])
    }

    // The suggestion's button is off while its call is open: two presses ask once.
    function test_a_suggestion_is_asked_for_once() { // spec: QA-112
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, [], null, [Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})])
        tryVerify(() => panel.suggestedSetup.visible, 5000)
        const add = button(panel.suggestedSetup, "Add the Claude Code rules")
        add.click()
        verify(!add.enabled, "off while it is asked")
        add.click()
        compare(callsOf(core, "diagnostics.fix").length, 1)
        answer(core, isTool("diagnostics.fix"), failed({code: "caller.not_allowed", message: "Only you can run it."}))
        verify(add.enabled, "and back")
    }

    // A suggestion you approved that didn't work says why, with its error's page; the line after
    // asking stays true whatever you answer.
    function test_a_failed_suggestion_says_why() { // spec: QA-112, QA-111
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const failedRun = {code: "diagnostics.fix_failed", message: ".claude/settings.json can't be written: it is read-only."}
        loadDiagnostics(core, [], null, [Shapes.checkInfo({state: "info",
            suggestion: Object.assign(Shapes.claudeRulesSuggestion(), {failed: failedRun})})])
        tryVerify(() => panel.suggestedSetup.visible, 5000)
        const failedLine = find(panel.suggestedSetup, i => i.objectName === "suggestionFailed")
        tryVerify(() => failedLine.visible, 5000)
        compare(failedLine.text, "The last time you approved it, \"Add the Claude Code rules\" didn't work: "
                                 + failedRun.message)
        verify(failedLine.page.visible, "its page")
        verifyPlainWords(texts(panel.suggestedSetup), ["check.claude.rules", "diagnostics.fix_failed"])
        // Refused outright: said with its page.
        button(panel.suggestedSetup, "Add the Claude Code rules").click()
        answer(core, isTool("diagnostics.fix"), failed({code: "caller.not_allowed", message: "Only you can run it."}))
        const error = find(panel.suggestedSetup, i => i.objectName === "suggestionError")
        tryVerify(() => error.visible, 5000)
        compare(error.text, "\"Add the Claude Code rules\" didn't run: Only you can run it.")
        verify(error.page.visible)
    }

    // Snooze, Dismiss and Mark as fixed: each calls its tool on the finding and says what it did.
    function test_snooze_dismiss_and_mark_as_fixed() { // spec: QA-113, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, [])))
        tryCompare(panel.findingDetail.actionRepeater, "count", 5, 5000)
        compare([0, 1, 2, 3, 4].map(i => panel.findingDetail.actionRepeater.itemAt(i).text),
                ["Snooze for an hour", "Snooze for a day", "Snooze for a week", "Dismiss", "Mark as fixed"])
        const changed = ok({findings: [f]})
        // Snooze for a day: until a day from now, RFC 3339 UTC.
        const before = Date.now()
        button(panel.findingDetail, "Snooze for a day").click()
        const snooze = answer(core, isTool("diagnostics.snooze"), changed)
        compare(snooze.args.id, f.id)
        verify(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/.test(snooze.args.until), snooze.args.until)
        const until = new Date(snooze.args.until).getTime()
        verify(until >= before + 24 * 3600 * 1000 && until <= Date.now() + 24 * 3600 * 1000, snooze.args.until)
        tryVerify(() => shows(panel.findingDetail, "Snoozed until " + Words.when(core, snooze.args.until)
                                                   + ": it stays in the list and sends no notification until then."), 5000,
                  texts(panel.findingDetail).join(" | "))
        // Dismiss.
        button(panel.findingDetail, "Dismiss").click()
        compare(answer(core, isTool("diagnostics.dismiss"), changed).args, {id: f.id})
        tryVerify(() => shows(panel.findingDetail, "Dismissed: it comes back if it happens again."), 5000)
        // Mark as fixed.
        button(panel.findingDetail, "Mark as fixed").click()
        compare(answer(core, isTool("diagnostics.mark_fixed"), changed).args, {id: f.id})
        tryVerify(() => shows(panel.findingDetail, "Marked as fixed: Diagnostics checks that it stays fixed, "
                                                   + "and it comes back if it happens again."), 5000)
        // One that fails says so with its page.
        button(panel.findingDetail, "Dismiss").click()
        answer(core, isTool("diagnostics.dismiss"), failed({code: "params.invalid", message: "It is closed already."}))
        tryVerify(() => panel.findingDetail.fixError.visible, 5000)
        compare(panel.findingDetail.fixError.text, "It wasn't dismissed: It is closed already.")
        // A closed finding offers none of them; one being checked offers no Mark as fixed.
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "verifying", was: "ongoing"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "verifying"}), [])))
        tryVerify(() => button(panel.findingDetail, "Mark as fixed") === null, 5000)
        verify(button(panel.findingDetail, "Dismiss") !== null)
        wait(1100)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id, state: "dismissed", was: "verifying"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, f, {state: "dismissed"}), [])))
        tryVerify(() => button(panel.findingDetail, "Dismiss") === null, 5000)
    }

    // APP-034: what needs the core is off while it is away or doesn't answer, and back with it;
    // "Copy" and "Show in Explorer" don't need it.
    function test_the_cores_buttons_wait_for_the_core() { // spec: APP-034, QA-114
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding({state: "ongoing"})
        loadDiagnostics(core, [f], null, [Shapes.checkInfo({state: "info", suggestion: Shapes.claudeRulesSuggestion()})])
        tryVerify(() => panel.findingsList.repeater.count === 1 && panel.suggestedSetup.visible, 5000)
        panel.exportedPath = "C:/Users/Fake/b.zip"
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(f, [Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")],
                                       {fix_runs: [Shapes.fixRun("fr_0123456789abcdef", f.id, "orphan_put_back", "done")]})))
        const detail = panel.findingDetail
        tryVerify(() => detail.undoRepeater.count === 1, 5000)
        const needs = () => [panel.exportButton, detail.fixRepeater.itemAt(0), detail.undoRepeater.itemAt(0),
                             detail.bundleButton, button(panel.suggestedSetup, "Add the Claude Code rules")]
                            .concat([0, 1, 2, 3, 4].map(i => detail.actionRepeater.itemAt(i)))
        for (const away of ["not_answering", "reconnecting"]) {
            core.applyState({connection: away})
            for (const b of needs())
                verify(!b.enabled, away + ": " + b.text)
            verify(detail.copyIdButton.enabled && panel.explorerButton.enabled, away)
            core.applyState({connection: "ready"})
            for (const b of needs())
                verify(b.enabled, "ready: " + b.text)
        }
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-away-core")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        core.applyState({connection: "not_answering"})
        verify(!preview.confirmSaveButton.enabled && !preview.fullForm.enabled)
        verify(preview.backButton.enabled && preview.chooseButton.enabled)
        core.applyState({connection: "ready"})
        verify(preview.confirmSaveButton.enabled && preview.fullForm.enabled)
    }

    // A button that goes with what it did (Dismiss, Undo, a check's "Stop waiting") leaves the
    // keyboard on the page's heading, and what it did is told to a screen reader.
    function test_an_action_leaves_the_keyboard_on_the_page() { // spec: APP-156, QA-114
        const start = (over, fixes) => {
            answered = {}
            const core = makeCore()
            const panel = makePanel(core)
            load(core)
            const f = Shapes.finding({state: "ongoing"})
            loadDiagnostics(core, [f])
            tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
            const win = panel.Window.window
            win.requestActivate()
            tryVerify(() => win.active, 5000)
            panel.findingsList.selected(f.id)
            answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(f, fixes, over)))
            tryVerify(() => panel.findingDetail.finding !== null && panel.findingDetail.fixRepeater.count === fixes.length, 5000)
            return {core: core, detail: panel.findingDetail, f: f, win: win}
        }
        const press = button => {
            button.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => button.activeFocus, 2000, button.text + " has the focus")
            keyClick(Qt.Key_Space)
        }
        const onHeading = (s, why) => {
            const header = find(s.detail, i => i.objectName === "findingPage").header
            tryVerify(() => header.activeFocus && header.visible, 5000, why + ": " + s.win.activeFocusItem)
        }
        const putBack = Shapes.fixOffer("orphan_put_back", "Put the orphan back", false, "undoable")

        let s = start({}, [])
        const told = []
        s.detail.announced.connect(text => told.push(text))
        press(button(s.detail, "Dismiss"))
        answer(s.core, isTool("diagnostics.dismiss"), failed({code: "params.invalid", message: "It is busy."}))
        tryVerify(() => button(s.detail, "Dismiss").activeFocus, 2000, "it stays, with the focus")
        keyClick(Qt.Key_Space)
        answer(s.core, isTool("diagnostics.dismiss"), ok({}))
        answer(s.core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(Object.assign({}, s.f, {state: "dismissed"}), [])))
        onHeading(s, "Dismiss is gone")
        compare(told, ["It wasn't dismissed: It is busy.", "Dismissed: it comes back if it happens again."])

        const run = Shapes.fixRun("fr_0123456789abcdef", "F-0a1b2c", "orphan_put_back", "done")
        s = start({fix_runs: [run]}, [putBack])
        press(s.detail.undoRepeater.itemAt(0))
        answer(s.core, isTool("diagnostics.undo"), ok({}))
        answer(s.core, isTool("diagnostics.finding"),
               ok(Shapes.findingDetail(s.f, [putBack], {fix_runs: [Object.assign({}, run, {result: "undone"})]})))
        onHeading(s, "Undo is gone")

        s = start({}, [Shapes.fixOffer("run_check_again", "Run the check again", false, "none")])
        s.detail.slowWaitMs = 100
        press(s.detail.fixRepeater.itemAt(0))
        tryVerify(() => s.detail.slowLine.visible, 5000)
        press(s.detail.slowLine.button)
        onHeading(s, "Stop waiting is gone")
    }

    // A snoozed finding still counts (Appendix M "The status line"; QA-113: it waits behind the
    // count, sending no notification), and the outcome says just that: snooze one of two that
    // need you and the status line still says two.
    function test_a_snoozed_finding_still_counts_and_the_outcome_says_so() { // spec: QA-113, QA-116
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const a = Shapes.finding({state: "ongoing"})
        const b = Shapes.finding({id: "F-0a1b2d", code: "check.git_floor", place: "check:git_floor", state: "ongoing"})
        loadDiagnostics(core, [a, b])
        answer(core, isTool("workspaces.list"), ok({workspaces: [], next_cursor: null}))
        tryCompare(panel.statusLine, "line", "2 things need you", 5000)
        panel.findingsList.selected(a.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(a, [])))
        tryCompare(panel.findingDetail.actionRepeater, "count", 5, 5000)
        button(panel.findingDetail, "Snooze for a day").click()
        const until = "2026-12-21T10:00:00.000Z"
        const snoozed = Object.assign({}, a, {state: "snoozed", snoozed_until: until})
        const call = answer(core, isTool("diagnostics.snooze"), ok({findings: [snoozed]}))
        const said = "Snoozed until " + Words.when(core, call.args.until)
                     + ": it stays in the list and sends no notification until then."
        tryVerify(() => shows(panel.findingDetail, said), 5000, texts(panel.findingDetail).join(" | "))
        // The core says it changed; the list is read again with it snoozed.
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: a.id, state: "snoozed", was: "ongoing"})
        answer(core, isTool("diagnostics.findings"), ok({findings: [snoozed, b]}))
        tryVerify(() => shows(panel.findingsList, "Snoozed until"), 5000, texts(panel.findingsList).join(" | "))
        compare(panel.statusLine.line, "2 things need you")
        verify(shows(panel.findingDetail, said), "the outcome still stands: " + texts(panel.findingDetail).join(" | "))
    }

    // The list's details: one heading per group even with a caused finding of another code
    // between two of it, each workspace by its name, each row starting with a capital, the
    // opened finding's first sentence said once there, and a finding seen again each time it
    // comes back.
    function test_the_lists_words_read_well() { // spec: QA-113
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const a = Shapes.finding()
        const b = Shapes.finding({id: "F-0a1b2d", place: "workspace:fedcba9876543210"})
        const caused = Shapes.finding({id: "F-0a1b2f", code: "check.workspace.orphans", place: "check:workspace.orphans",
                                       caused_by: a.id})
        const quiet = Shapes.finding({id: "F-0a1b2e", code: "confirm.denied", place: "process:lil-core", needs_you: false,
                                      state: "ongoing"})
        loadDiagnostics(core, [quiet, b, caused, a])
        answer(core, isTool("workspaces.list"), ok({workspaces: [
            {id: "0123456789abcdef", path: "D:/art/sketchbook", name: "Sketchbook", default: true, served: true, missing: false},
            {id: "fedcba9876543210", path: "D:/art/harbor", name: "Harbor", default: false, served: false, missing: false}],
            next_cursor: null}))
        tryVerify(() => panel.findingsList.repeater.count === 4, 5000)
        compare(findingRows(panel).map(r => r.findingId), [a.id, caused.id, b.id, quiet.id])
        const shown = []
        const walkItem = i => {
            if (i.visible && i.objectName === "groupHeading")
                shown.push(i.text)
            for (let n = 0; n < i.children.length; ++n)
                walkItem(i.children[n])
        }
        walkItem(panel.findingsList)
        compare(shown, [Words.findingTitle(core, "store.orphan"), Words.findingTitle(core, "confirm.denied")],
                "store.orphan's heading once")
        tryVerify(() => shows(panel.findingsList, "Needs you · the Sketchbook workspace · New"), 5000,
                  texts(panel.findingsList).join(" | "))
        verify(shows(panel.findingsList, "the Harbor workspace"), texts(panel.findingsList).join(" | "))
        verify(shows(panel.findingsList, "The core · Ongoing"), "a row starts with a capital")
        // The opened finding: its first sentence once in the card.
        panel.findingsList.selected(a.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(a, [])))
        compare(nextCall(core, isTool("diagnostics.seen")).args, {ids: [a.id]})
        answered[nextCall(core, isTool("diagnostics.seen")).id] = true
        const title = Words.findingTitle(core, "store.orphan")
        tryCompare(panel.findingDetail, "title", title, 5000)
        compare(texts(panel.findingDetail).filter(t => t.indexOf(title) >= 0), [title], "said once, as the title")
        verify(shows(panel.findingDetail, "At the Sketchbook workspace"))
        // Seen, then back: seen again.
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: a.id, state: "ongoing", was: "new"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(Object.assign({}, a, {state: "ongoing"}), [])))
        wait(1100)
        const back = Object.assign({}, a, {state: "came_back", last_at: "2026-12-20T11:00:00.000Z", occurrences: 2})
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: a.id, state: "came_back", was: "ongoing"})
        answer(core, isTool("diagnostics.finding"), ok(Shapes.findingDetail(back, [])))
        compare(nextCall(core, isTool("diagnostics.seen")).args, {ids: [a.id]}, "seen again once it came back")
    }

    // Owner-facing words name no code (`x.y_z`), no raw place, no finding id and no tool, job or
    // fix id: the rule of `no_ask_names_a_code_a_place_or_an_id`, for everything the owner reads.
    // A path is a value the owner may need (a model file, a folder, an orphan's files): a word that
    // starts at a drive or at one of `pathRoots` is checked for ids only, as its folder names are the
    // owner's own. Any other word with a `/` or `\` is checked whole and part by part. A file name
    // with one of `fileTypes` is a value too. Exempt: a setting of suite.toml, a missing model's
    // name in the registry ("registered as '<name>' in registry/models.yaml"), and the event log's
    // raw rows, a log viewer folded under its label, skipped by `ownerWords` even when it is open.
    readonly property var fileTypes: ["json", "toml", "yaml", "png", "jpg", "zip", "safetensors", "ckpt", "gguf",
                                      "pt", "pth", "exe", "glb", "psd"]
    // A workspace's projects folder, and the models root's folders the models report lists under.
    readonly property var pathStart: /^[^A-Za-z0-9]*(?:[A-Za-z]:[\\\/]|(?:projects|checkpoints|loras|vae)[\\\/])/

    function verifyNoIds(list, state) {
        const hits = []
        for (const t0 of list) {
            const t = String(t0).replace(/[\u200E\u2068\u2069\uFEFF\u200B]/g, "")
            // A raw place: its kind and a colon with its value right after it (not a colon and a
            // space, as words have).
            for (const raw of ["workspace:", "process:", "check:", "qml:", "engine:", "volume:"]) {
                if (new RegExp(raw + "\\S").test(t))
                    hits.push(raw + " in: " + t)
            }
            if (/\bF-[0-9a-f]{6}\b/.test(t))
                hits.push("a finding id in: " + t)
            // A setting of suite.toml (`[section] key`) and a model's own name in the registry are
            // values you may need.
            const kept = t.replace(/\[[a-z_]+\] [a-z_]+ in suite\.toml/g, "")
                .replace(/registered as '[^']*' in registry\/models\.yaml/g, "")
                .split(/\s+/)
            // An id is matched inside every word, a path's parts included.
            if (/\b(fr|cf|j|ws)_[0-9a-z]{3,}\b/.test(kept.join(" ").replace(/[\/\\]/g, " ")))
                hits.push("an id in: " + t)
            // A path from a drive or from a known folder holds your own names (a workspace's
            // folders, a model's file): only its ids are checked. Any other word is checked whole
            // and part by part.
            const words = kept.filter(w => !pathStart.test(w)).join(" ").replace(/[\/\\]/g, " ")
            const named = (words.match(/\b[a-z][a-z0-9_]*(\.[a-z0-9_]+)+\b/g) || [])
                .concat(words.match(/\b[a-z][a-z0-9]*_[a-z0-9_]+\b/g) || [])
                .filter(m => fileTypes.indexOf(m.slice(m.lastIndexOf(".") + 1)) < 0)
            if (named.length > 0)
                hits.push(named.join(", ") + " in: " + t)
        }
        compare(hits, [], state + ": a code, a place or an id:\n" + hits.join("\n"))
    }

    // What the owner reads under `item`: every drawn text, and every accessible name and
    // description set on a visible item, and every tooltip's text; but for the items of `skip`.
    function ownerWords(item, skip) {
        const out = []
        const walkItem = i => {
            if (!i.visible || (skip && skip.indexOf(i) >= 0))
                return
            if (typeof i.text === "string" && typeof i.lineCount === "number" && i.text !== "")
                out.push(i.text)
            const a = LilShim.accessibleOf(i)
            if (a && a.name)
                out.push(String(a.name))
            // accessibleOf gives no description: the attached Accessible does.
            if (i.Accessible && i.Accessible.description)
                out.push(String(i.Accessible.description))
            if (i.ToolTip && i.ToolTip.text)
                out.push(String(i.ToolTip.text))
            for (let n = 0; n < i.children.length; ++n)
                walkItem(i.children[n])
        }
        walkItem(item)
        return out
    }

    // The whole panel as the owner reads it, the event log's raw rows aside (and folded), and the
    // opened finding's id line, which says its id and nothing else.
    function panelWords(panel) {
        verify(!panel.log.rawEvents.expanded, "the raw events are folded")
        const detail = panel.findingDetail
        if (detail.idLine.visible)
            compare(detail.idLine.text, "Finding ID: " + detail.findingId)
        return ownerWords(panel, [panel.log.rawEvents, detail.idLine])
    }

    // A confirmation `view` opened in the Confirmations panel: its card and dialog as you read them.
    function confirmationWords(view) {
        answered = {}
        const core = makeCore()
        const host = createTemporaryObject(confirmationsComponent, tc, {core: core})
        tryVerify(() => core.calls.some(c => c.kind === "appCall" && c.name === "app/confirmations.list"), 5000)
        Confirm.answerLists(core, [view], [])
        tryVerify(() => host.panel.list.loaded, 5000)
        const card = ownerWords(host.panel.cardRepeater.itemAt(0))
        host.panel.showConfirmation(view.id)
        tryVerify(() => host.panel.dialogPopup.opened, 5000)
        wait(100)
        return card.concat(ownerWords(host.panel.dialogPopup.contentItem))
    }

    // Every text the panel renders, in every state its grabs show (grab_diagnostics.qml), the Grid's
    // cards with them, and the confirmations its buttons ask: nothing names a code, a place or an id.
    function test_no_owner_text_names_a_code_a_place_or_an_id() { // spec: QA-111, QA-113, QA-116, APP-115
        const fresh = over => {
            // A new core numbers its calls from the start again.
            answered = {}
            const core = makeCore()
            const panel = makePanel(core, {shell: fakeShellComponent.createObject(tc)})
            load(core, over)
            for (let i = 0; i < 24; ++i)
                core.emit("diagnostics", "event", {kind: "error", code: "store.io", tool: "asset.get", job_id: "j_0000000000000004"})
            return {core: core, panel: panel}
        }
        // ok: every card of the Grid loaded, a model listed and one missing, and the event log full.
        let s = fresh({"models.report": ok(report({
            models: [{path: "checkpoints\\example-xl.safetensors", size: 6938000000, sha256: "aa", family: "sdxl", states: [],
                      model_id: "m_xl", model_name: "Example XL", untrusted: true}],
            missing: [{model_id: "m_gone", model_name: "Gone model", sha256: "cc"}]}))})
        loadDiagnostics(s.core, [])
        tryCompare(s.panel.statusLine, "line", "All checks pass", 5000)
        tryVerify(() => s.panel.log.view.count > 0 && shows(s.panel.models, "registered as 'm_gone' in registry/models.yaml"), 5000)
        verifyNoIds(panelWords(s.panel), "ok")
        // problems: recent errors and engine troubles, Diagnostics not answering yet.
        answered = {}
        const problems = makeCore()
        const panel = makePanel(problems, {shell: fakeShellComponent.createObject(tc)})
        load(problems, {
            "engines.status": ok({engines: [comfy({state: "unreachable"})]}),
            "diagnostics.recent": ok({errors: [
                {code: "comfyui.out_of_memory", count: 3, first_at: "2026-10-30T09:00:00Z", last_at: "2026-10-30T10:00:00Z",
                 last_message: "ComfyUI ran out of GPU memory, also on 2 retries.", last_tool: "comfy.prompt",
                 last_job_id: "j_0123456789abcdef"},
                {code: "store.io", count: 1, first_at: "2026-10-30T08:00:00Z", last_at: "2026-10-30T08:00:00Z",
                 last_message: "The file couldn't be written.", last_tool: "asset.get"}]})})
        tryVerify(() => panel.errors.rows.length === 2, 5000)
        verify(shows(panel.findingsList, "Diagnostics hasn't answered yet"), texts(panel.findingsList).join(" | "))
        verifyNoIds(panelWords(panel), "problems")
        // findings-some
        s = fresh()
        loadDiagnostics(s.core, Shapes.quietFindings())
        answer(s.core, isTool("workspaces.list"), ok({workspaces: Shapes.quietWorkspaces(), next_cursor: null}))
        tryVerify(() => s.panel.findingsList.repeater.count === 5 && shows(s.panel.findingsList, "Sketchbook"), 5000)
        verifyNoIds(panelWords(s.panel), "findings-some")
        // finding-open, its page unfolded
        const f = Shapes.quietFindings()[2]
        s.panel.findingsList.selected(f.id)
        answer(s.core, isTool("diagnostics.finding"), ok(Shapes.quietDetail(f)))
        tryVerify(() => s.panel.findingDetail.fixRepeater.count === 2, 5000)
        verifyNoIds(panelWords(s.panel), "finding-open")
        // health-card, every reason and a late check with its finding
        s = fresh()
        loadDiagnostics(s.core, [Shapes.finding({id: "F-0a1b31", code: "diagnostics.heartbeat_missed", place: "process:lil-core"})],
                        Shapes.diagnosticsHealth({
            dropped: {client_queue_full: 1, payload_too_large: 2, store_queue_full: 3}, clock_jumps: 1,
            heartbeats: [{id: "git_floor", last_run: "2026-12-19T10:00:00.000Z", interval_s: 21600, late: true}]}))
        tryVerify(() => s.panel.healthCard.health !== null, 5000)
        verifyNoIds(panelWords(s.panel), "health-card")
        // suggested-setup, and its failed run
        s = fresh()
        loadDiagnostics(s.core, [], null, [Shapes.checkInfo({state: "info", suggestion: Object.assign(Shapes.claudeRulesSuggestion(),
            {failed: {code: "diagnostics.fix_failed", message: ".claude/settings.json can't be written: it is read-only."}})})])
        tryVerify(() => s.panel.suggestedSetup.visible, 5000)
        verifyNoIds(panelWords(s.panel), "suggested-setup")
        // The confirmations the panel's buttons ask, as an app's own: the suggested setup's
        // `{will}`, and a finding fix's `{finding, fix, will}`.
        const asks = [
            {state: "claude_rules", view: Confirm.view({id: "cf_0000000000000301", tool: "diagnostics.fix", caller_kind: "ui:image",
                                                        arguments: {will: Shapes.claudeRulesWill()}})},
            {state: "orphan_trash", view: Confirm.view({id: "cf_0000000000000302", tool: "diagnostics.fix", caller_kind: "ui:image",
                                                        arguments: Shapes.fixAskArguments("F-0a1b2c", "orphan_trash", Shapes.orphanTrashWill())})},
            {state: "restart_core", view: Confirm.view({id: "cf_0000000000000303", tool: "diagnostics.fix", caller_kind: "ui:image",
                                                        arguments: Shapes.fixAskArguments("F-0a1b32", "restart_core", Shapes.restartCoreWill())})}
        ]
        for (const ask of asks) {
            const words = confirmationWords(ask.view)
            verify(words.some(t => t.replace(/[\u200E\u2068\u2069]/g, "") === "You asked for a Diagnostics fix"), words.join(" | "))
            verify(words.some(t => t.replace(/[\uFEFF\u200B]/g, "").indexOf(ask.view.arguments.will) >= 0),
                   ask.state + ": its will: " + words.join(" | "))
            verifyNoIds(words, ask.state + " confirmation")
        }
    }
}
