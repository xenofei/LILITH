// The diagnostics bundle: its preview, its export and save (ARCH-121, QA-121; into this process's
// temporary folder only, with a fake shim: no window of Explorer's opens), and who has the
// keyboard meanwhile (APP-156).
import QtQuick
import QtQuick.Dialogs
import Lilith.Shim
import "CoreShapes.js" as Shapes
import "../qml/panels/diagnostics/DiagnosticsText.js" as Words

DiagnosticsCase {
    id: tc
    name: "DiagnosticsBundle"

    // --- The bundle and its preview (QA-121) ------------------------------------------------------

    function visibleLine(item, name) {
        for (const c of findAll(item, name))
            if (c.visible)
                return c
        return null
    }

    // Every item under `item` named `name`, each once.
    function findAll(item, name) {
        const out = []
        const walkItem = i => {
            if (!i || out.indexOf(i) >= 0 && i.objectName === name)
                return
            if (i.objectName === name)
                out.push(i)
            for (const c of (i.children || []))
                walkItem(c)
            if (i.contentItem && i.contentItem !== i && (i.children || []).indexOf(i.contentItem) < 0)
                walkItem(i.contentItem)
        }
        walkItem(item)
        return out
    }

    function test_export_opens_the_preview_and_saves_where_you_pick() { // spec: ARCH-121, ARCH-122, APP-134, QA-121
        const core = makeCore()
        const shim = makeShim()
        const panel = makePanel(core, {shim: shim})
        load(core)
        const dir = TestFiles.newDir("bundle-preview")
        compare(panel.exportButton.text, "Export diagnostics bundle")
        verify(!panel.explorerButton.visible, "nothing to show yet")
        const preview = previewed(core, panel, previewOf(dir))
        verify(!panel.exportButton.enabled, "one at a time")
        compare(preview.fileList.count, 3, "each file once")
        verify(shows(preview, "Removed: 1 custom node name, 1 path, 1 user folder."), texts(preview).join(" | "))
        verify(shows(preview, "Nothing was removed here."))
        // The second file: its marks in place, and its line the full form holds otherwise.
        preview.fileList.currentIndex = 1
        tryVerify(() => preview.lineView.count === 4 && findAll(preview.lineView, "removedMark").length === 2, 5000)
        const differs = findAll(preview.lineView, "differsMark").filter(m => m.visible)
        compare(differs.length, 1, "the node's line differs in the full form")
        verify(shows(preview, "Removed here: 1 custom node name, 1 path."))

        // Save: where it goes, then the warnings, before anything is written.
        preview.saveButton.click()
        const asked = answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        compare(asked.args, {}, "the diagnostics folder")
        verify(visibleLine(preview.warnings, "publicIssueLine") !== null)
        verify(visibleLine(preview.warnings, "checkPreviewLine") !== null)
        verify(visibleLine(preview.warnings, "syncedLine") === null)
        verify(!shows(preview, "holds no names") && !shows(preview, "no names"), "no promise names are gone")
        compare(callsOf(core, "diagnostics.bundle_save"), [], "nothing written yet")
        const to = dir + "/picked.zip"
        preview.destination = to
        preview.askDestination()
        compare(answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false})).args, {to: to})
        preview.confirmSaveButton.click()
        const saved = answer(core, isTool("diagnostics.bundle_save"),
                             ok({path: to, bytes: 18, files: ["health.json", "engines.json"], redactions: 12345}))
        compare(saved.args, {preview: "bp_0123456789abcdef", form: "shareable", to: to})
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
        tryVerify(() => !preview.visible && panel.banner.visible, 5000)
        compare(panel.banner.kind, "ok")
        verify(panel.banner.text.indexOf(to) >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("12,345") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("leaves this PC only when you hand it on") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf("Look through the bundle before you share it") >= 0, "the preview is gone: " + panel.banner.text)
        verify(panel.exportButton.enabled)
        verify(panel.explorerButton.visible)
        panel.explorerButton.click()
        compare(shim.shown, [to])
        // The next export starts at the diagnostics folder, its search box empty.
        preview.searchField.text = "left from before"
        const next = previewed(core, panel, previewOf(dir))
        compare(next.destination, "", "not the file the last bundle went to")
        compare(next.searchField.text, "")
        next.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    // PDF-R18: a folder another program syncs is warned of before the zip is written, and "Back"
    // returns to the preview with nothing written.
    function test_synced_destination_warns() { // spec: QA-121, PDF-R18
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-synced")
        const preview = previewed(core, panel, previewOf(dir))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        const to = dir + "/OneDrive/bundle.zip"
        preview.destination = to
        preview.askDestination()
        verify(!preview.confirmSaveButton.enabled, "no save before the answer")
        compare(answer(core, isTool("diagnostics.bundle_destination"), ok({synced: true})).args, {to: to})
        tryVerify(() => visibleLine(preview.warnings, "syncedLine") !== null, 5000)
        verify(shows(preview, Words.syncedLine))
        preview.backButton.click()
        verify(preview.visible && preview.fileList.visible, "back to the preview")
        compare(callsOf(core, "diagnostics.bundle_save"), [], "nothing written")
        // The diagnostics folder again: no warning once it says so.
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.folderButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => visibleLine(preview.warnings, "syncedLine") === null, 5000)
    }

    // QA-121: every save shows the public-issue line; the full form, made as a preview of its own,
    // shows its own warning too, and the old preview is removed.
    function test_public_issue_warning_on_every_save() { // spec: QA-121, PDF-R18
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-public")
        for (let round = 0; round < 2; ++round) {
            const preview = previewed(core, panel, previewOf(dir))
            preview.saveButton.click()
            answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
            verify(visibleLine(preview.warnings, "publicIssueLine") !== null, "save " + round)
            compare(String(visibleLine(preview.warnings, "publicIssueLine").text), Words.publicIssueLine)
            if (round === 1) {
                preview.backButton.click()
                preview.discardButton.click()
                break
            }
            preview.fullForm.click()
            const warning = "This full bundle holds what each job was given. That can include your prompts, adult content and folder paths, so keep it for yourself or share it only with someone you trust."
            const made = answer(core, isTool("diagnostics.bundle"),
                                ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full", warning: warning})))
            compare(made.args, {preview: true, form: "full"})
            compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
            answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
            tryVerify(() => visibleLine(preview.warnings, "fullWarningLine") !== null, 5000)
            verify(visibleLine(preview.warnings, "publicIssueLine") !== null, "the full form too")
            verify(shows(preview, warning))
            verify(!shows(preview, "LILITH removes the names"), "the full form keeps them: " + texts(preview).join(" | "))
            verify(!shows(preview, "exactly as it will be saved"), "the lines shown are the shareable form's")
            verify(preview.fullForm.checked)
            preview.confirmSaveButton.click()
            compare(answer(core, isTool("diagnostics.bundle_save"), ok({path: dir + "/f.zip", bytes: 1, files: [], redactions: 0})).args,
                    {preview: "bp_fedcba9876543210", form: "full"})
            answer(core, isTool("diagnostics.bundle_discard"), ok({}))
            tryVerify(() => !preview.visible, 5000)
        }
    }

    // QA-121: the search box finds the text in every file of the bundle, ignoring case, in this
    // process; a hit opens its file at its line.
    function test_search_finds_text_in_every_file() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-search")
        const preview = previewed(core, panel, previewOf(dir))
        const before = core.calls.length
        preview.searchField.text = "sample title"
        preview.searchField.accepted()
        tryVerify(() => preview.hitList.count === 1, 5000)
        compare(preview.hits[0].file, "logs/lil-core.2027-01-15.log")
        compare(preview.hits[0].line, 2)
        verify(shows(preview, "Found in 1 line."))
        compare(core.calls.length, before, "the search never reaches the core")
        // Opened from the keyboard, as a click opens it.
        preview.hitList.forceActiveFocus(Qt.TabFocusReason)
        preview.hitList.currentIndex = 0
        keyClick(Qt.Key_Return)
        tryCompare(preview, "selected", 2)
        preview.fileList.currentIndex = 0
        tryCompare(preview, "selected", 0)
        preview.hitList.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Enter)
        tryCompare(preview, "selected", 2)
        // The full form searches the full copies too.
        preview.preview = Object.assign({}, preview.preview, {form: "full"})
        preview.search("SAMPLE-NODES")
        tryVerify(() => preview.hitList.count === 1 && preview.hits[0].file === "engines.json", 5000)
        preview.search("nowhere in it")
        tryVerify(() => !preview.searching && preview.hits.length === 0, 5000)
        verify(shows(preview, "Not found in the bundle's files."))
    }

    // An answer the core had to cut holds no preview: the panel says so in words, for the first
    // preview and for a switch of form, and never opens one with no files. A preview whose index
    // can't be read says that too, instead of showing a file with no marks.
    function test_a_cut_answer_is_an_error_and_never_an_empty_preview() { // spec: QA-121, ARCH-025
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        panel.exportButton.click()
        answer(core, isTool("diagnostics.bundle"), ok({truncated: true}))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.kind, "danger")
        verify(panel.banner.text.indexOf(Words.cutPreviewLine) >= 0, panel.banner.text)
        verify(!panel.bundlePreview.visible, "no empty preview")
        verify(panel.exportButton.enabled)

        const made = previewOf(TestFiles.newDir("bundle-cut"))
        const preview = previewed(core, panel, made)
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.fullForm.click()
        answer(core, isTool("diagnostics.bundle"), ok({truncated: true}))
        tryVerify(() => preview.banner.visible, 5000)
        verify(preview.banner.text.indexOf(Words.cutPreviewLine) >= 0, preview.banner.text)
        compare(preview.form, "shareable")
        compare(preview.files.length, 3, "the preview there was stays")
        compare(callsOf(core, "diagnostics.bundle_discard"), [])

        preview.backButton.click()
        verify(TestFiles.write(made.dir + "/../index.json", "{"))
        preview.fileList.currentIndex = 1
        tryVerify(() => !preview.reading && preview.readFailed !== "", 5000)
        verify(shows(preview, "This file can't be read"), texts(preview).join(" | "))
    }

    // A crash's message is left out of the shareable form: the preview counts it and says why, and
    // that the full form keeps it. Without one, or in the full form, it says nothing of it.
    function test_a_left_out_crash_message_is_said() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const made = previewOf(TestFiles.newDir("bundle-crash"))
        const preview = previewed(core, panel, made)
        const line = find(preview, i => i.objectName === "crashMessageLine")
        verify(!line.visible)
        made.files[2].redactions = {profile: 1, crash_message: 2}
        preview.open(made)
        verify(line.visible)
        verify(shows(preview, "2 crash messages"), texts(preview).join(" | "))
        preview.open(Object.assign({}, made, {form: "full"}))
        verify(!line.visible)
    }

    // A switch of form that fails leaves the box, the warnings and the save on the form there is.
    function test_a_failed_switch_keeps_the_form() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-switch")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.fullForm.click()
        answer(core, isTool("diagnostics.bundle"), failed({code: "store.io", message: "The disk is full."}))
        tryVerify(() => !preview.busy, 5000)
        compare(preview.form, "shareable")
        verify(!preview.fullForm.checked, "the box shows the shareable form")
        verify(visibleLine(preview.warnings, "publicIssueLine") !== null)
        preview.backButton.click()
        preview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    function test_discard_removes_the_preview() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-discard")))
        preview.discardButton.click()
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
        verify(!preview.visible)
        verify(panel.exportButton.enabled)
        compare(callsOf(core, "diagnostics.bundle_save"), [])
    }

    // What diagnostics-check.ps1 can't read from the native dialog on every Windows build. The dialog
    // here is Qt's own, the offscreen platform's.
    function test_the_save_dialog_asks_for_a_zip() { // spec: ARCH-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-dialog")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.chooseButton.click()
        tryVerify(() => preview.saveDialog.item !== null, 5000, "the dialog is made")
        const dialog = preview.saveDialog.item
        compare(dialog.nameFilters, ["ZIP files (*.zip)"])
        compare(dialog.defaultSuffix, "zip")
        compare(dialog.fileMode, FileDialog.SaveFile)
        dialog.reject()
        wait(50)
        compare(preview.destination, "", "a cancel keeps the diagnostics folder")
        compare(callsOf(core, "diagnostics.bundle_save"), [], "a cancel saves nothing")
    }

    function test_a_failed_bundle_says_why_and_its_fix() { // spec: ARCH-121
        const core = makeCore()
        const shell = fakeShellComponent.createObject(tc)
        const panel = makePanel(core, {shell: shell})
        load(core)
        // An unknown action is shown by its label and does nothing else.
        panel.exportBundle()
        answer(core, isTool("diagnostics.bundle"), failed({code: "store.io", message: "The disk is <b>full</b>.",
            fix: {ui_action: {id: "free_disk", label: "Free some disk"}, user_hint: "Remove old files."}}))
        tryVerify(() => panel.banner.visible, 5000)
        compare(panel.banner.kind, "danger")
        for (const s of ["The disk is <b>full</b>.", "Remove old files.", "Free some disk"])
            verify(panel.banner.text.indexOf(s) >= 0, panel.banner.text)
        verify(!panel.fixButton.visible, "no button for an action this build doesn't know")
        verify(!panel.explorerButton.visible)
        verify(!panel.bundlePreview.visible, "no preview")

        // show_job with its job: "Show the job", which opens Jobs on it through the shell.
        panel.exportBundle()
        answer(core, isTool("diagnostics.bundle"), failed({code: "x.y", message: "No.", data: {job_id: "j_77"},
            fix: {ui_action: {id: "show_job", label: "Show the job"}}}))
        tryVerify(() => panel.fixButton.visible, 5000)
        compare(panel.fixButton.text, "Show the job")
        panel.fixButton.click()
        compare(shell.opened, [{id: "jobs", method: "showJob", arg: "j_77", focus: true}])
    }

    function test_a_show_job_fix_with_no_button_keeps_its_label() { // spec: ARCH-121
        const fix = {ui_action: {id: "show_job", label: "Show the job"}, user_hint: "Look at it."}
        const core = makeCore()
        const panel = makePanel(core)
        load(core, {"models.report": failed({code: "x.y", message: "No report.", fix: fix})})
        tryVerify(() => shows(panel.models, "No report."), 5000)
        verify(shows(panel.models, "Show the job"), "a card has no button, so its label stays: " + texts(panel.models).join(" | "))
        panel.exportBundle()
        answer(core, isTool("diagnostics.bundle"), failed({code: "x.y", message: "No bundle.", fix: fix}))
        tryVerify(() => panel.banner.visible, 5000)
        verify(!panel.fixButton.visible, "no job to open")
        verify(panel.banner.text.indexOf("Show the job") >= 0, panel.banner.text)
    }

    function test_a_failed_save_stays_in_the_preview() { // spec: ARCH-121, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-save-failed")))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.confirmSaveButton.click()
        answer(core, isTool("diagnostics.bundle_save"), failed({code: "params.invalid", message: "A file is already there."}))
        tryVerify(() => preview.banner.visible, 5000)
        compare(preview.banner.kind, "danger")
        verify(preview.banner.text.indexOf("A file is already there.") >= 0, preview.banner.text)
        verify(preview.visible, "the preview stays")
        compare(callsOf(core, "diagnostics.bundle_discard"), [], "and isn't removed")
    }

    // What the save step and the line after a save say of the folder is true of it: synced, not
    // synced, or one the core couldn't judge.
    function test_what_a_save_says_fits_the_folder() { // spec: QA-121, ARCH-122, PDF-R18
        const unread = failed({code: "store.io", message: "The folder can't be read."})
        const handOn = "leaves this PC only when you hand it on"
        for (const [folder, reply, line] of [["private", ok({synced: false}), ""],
                                             ["synced", ok({synced: true}), "syncedLine"],
                                             ["unread", unread, "syncUnknownLine"],
                                             ["unjudged", ok({synced: null}), "syncUnknownLine"]]) {
            answered = {}
            const core = makeCore()
            const panel = makePanel(core)
            load(core)
            const dir = TestFiles.newDir("bundle-folder-" + folder)
            const preview = previewed(core, panel, previewOf(dir))
            preview.saveButton.click()
            answer(core, isTool("diagnostics.bundle_destination"), reply)
            tryVerify(() => preview.confirmSaveButton.enabled, 5000, folder + ": it can be saved")
            for (const name of ["syncedLine", "syncUnknownLine"])
                compare(visibleLine(preview.warnings, name) !== null, name === line, folder + ": " + name)
            preview.confirmSaveButton.click()
            answer(core, isTool("diagnostics.bundle_save"), ok({path: dir + "/b.zip", bytes: 1, files: [], redactions: 0}))
            tryVerify(() => panel.banner.visible, 5000)
            const said = panel.banner.text
            compare(said.indexOf(handOn) >= 0, folder === "private", folder + ": " + said)
            compare(said.indexOf("may copy it off this PC") >= 0, folder === "synced", folder + ": " + said)
            compare(said.indexOf("couldn't tell whether another program syncs") >= 0, line === "syncUnknownLine", folder + ": " + said)
        }
    }

    // Two folders picked one after the other: the first one's late answer says nothing of the
    // second.
    function test_a_late_folder_answer_is_for_its_own_folder() { // spec: QA-121, PDF-R18
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const dir = TestFiles.newDir("bundle-two-folders")
        const preview = previewed(core, panel, previewOf(dir))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        const pick = to => {
            preview.destination = to
            preview.askDestination()
            return nextCall(core, c => c.name === "diagnostics.bundle_destination" && c.args.to === to)
        }
        const first = pick(dir + "/a.zip")
        const second = pick(dir + "/OneDrive/b.zip")
        answered[second.id] = true
        core.respond(second.id, ok({synced: true}))
        tryVerify(() => visibleLine(preview.warnings, "syncedLine") !== null, 5000)
        answered[first.id] = true
        core.respond(first.id, ok({synced: false}))
        verify(visibleLine(preview.warnings, "syncedLine") !== null, "the second folder is synced")
    }

    // While the preview is open nothing of the panel under it takes a click, the wheel or the
    // keyboard, nor is there for a screen reader: over the files, and in the save step, which is
    // mostly empty. The figures are where you left them once it closes.
    function test_nothing_behind_the_preview_is_reached() { // spec: QA-121, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        loadDiagnostics(core, Shapes.quietFindings())
        tryVerify(() => panel.findingsList.repeater.count === 5, 5000)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        verify(waitForPolish(win), "laid out")
        panel.scroller.contentY = 40
        const row = findingRows(panel)[4].button
        const at = row.mapToItem(panel, row.width / 2, row.height / 2)
        const preview = previewed(core, panel, previewOf(TestFiles.newDir("bundle-over")))
        const check = step => {
            mouseClick(panel, at.x, at.y)
            mouseWheel(panel, at.x, at.y, 0, -240)
            compare(panel.selectedFinding, "", step + ": no click reaches a row under it")
            compare(panel.scroller.contentY, 40, step + ": nor the wheel")
            for (let i = 0; i < 20; ++i) {
                keyClick(Qt.Key_Tab)
                verify(holds(preview, win.activeFocusItem), step + ", Tab " + i + ": " + win.activeFocusItem)
                verify(win.activeFocusItem.visible, step + ", Tab " + i + ": it shows")
            }
            compare(walk.interactiveCount(panel), walk.interactiveCount(preview), step + ": only the preview is there")
        }
        check("the files")
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        const save = preview.confirmSaveButton
        verify(save.mapToItem(panel, 0, save.height).y < at.y, "the row is under the step's empty part")
        check("the save step")
        preview.backButton.click()
        preview.discardButton.click()
        tryVerify(() => !preview.visible, 5000)
        compare(panel.scroller.contentY, 40, "where it was scrolled to")
        mouseClick(panel, at.x, at.y)
        verify(panel.selectedFinding !== "", "the row takes the click again")
    }

    // The keyboard stays on something that shows as the save step opens and closes, as the form
    // changes, and as a control goes with its own press.
    function test_the_save_step_keeps_the_keyboard_on_what_shows() { // spec: QA-121, APP-156
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        const dir = TestFiles.newDir("bundle-keyboard")
        const preview = previewed(core, panel, previewOf(dir))
        const press = button => {
            button.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => button.activeFocus, 2000, button.text + " has the focus")
            keyClick(Qt.Key_Space)
        }
        const has = (item, why) => tryVerify(() => item.activeFocus && item.visible, 2000, why + ": " + win.activeFocusItem)
        press(preview.saveButton)
        has(preview.fullForm, "the save step's first control")
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        press(preview.backButton)
        has(preview.saveButton, "back on Save…")

        press(preview.saveButton)
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        press(preview.fullForm)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"})))
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        has(preview.fullForm, "the form's box, once the other form is there")

        preview.destination = dir + "/a.zip"
        press(preview.folderButton)
        has(preview.chooseButton, "\"Use the diagnostics folder\" is gone")
        press(preview.backButton)

        // The lines found go while the keyboard is on them.
        preview.search("sample title")
        tryVerify(() => preview.hitList.count === 1, 5000)
        preview.hitList.forceActiveFocus(Qt.TabFocusReason)
        preview.search("nowhere in it")
        tryVerify(() => !preview.searching, 5000)
        has(preview.searchField, "no line found")
    }

    // A hit in the file already open says nothing of where the next file opens.
    function test_a_hit_leaves_the_next_file_at_its_top() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const made = previewOf(TestFiles.newDir("bundle-hit"))
        const rows = n => Array.from({length: 400}, (_, i) => i === n ? "a needle" : "row " + i).join("\n") + "\n"
        verify(TestFiles.write(made.dir + "/health.json", rows(300)))
        verify(TestFiles.write(made.dir + "/logs/lil-core.2027-01-15.log", rows(-1)))
        const preview = previewed(core, panel, made)
        tryVerify(() => preview.lineView.count >= 400, 5000)
        preview.search("needle")
        tryVerify(() => preview.hits.length === 1, 5000)
        preview.showHit(preview.hits[0])
        verify(preview.lineView.contentY > 0, "at the hit")
        preview.fileList.currentIndex = 2
        tryVerify(() => !preview.reading && preview.lineView.count >= 400, 5000)
        compare(preview.lineView.contentY, preview.lineView.originY, "the next file from its top")
    }

    // A hit in a file that is still being read: pressed twice it still leads to its line, and
    // another file chosen meanwhile opens at its own top.
    function test_a_hit_waits_for_its_own_file() { // spec: QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const made = previewOf(TestFiles.newDir("bundle-hit-loading"))
        const rows = n => Array.from({length: 400}, (_, i) => i === n ? "a needle" : "row " + i).join("\n") + "\n"
        verify(TestFiles.write(made.dir + "/engines.json", rows(300)))
        verify(TestFiles.write(made.dir + "/logs/lil-core.2027-01-15.log", rows(-1)))
        const preview = previewed(core, panel, made)
        const view = preview.lineView
        preview.search("needle")
        tryVerify(() => preview.hits.length === 1, 5000)
        const hit = preview.hits[0]
        preview.showHit(hit)
        verify(preview.reading, "its file is being read")
        preview.showHit(hit)
        tryVerify(() => !preview.reading && view.count >= 400, 5000)
        const row = view.itemAtIndex(300)
        verify(row && row.y >= view.contentY && row.y < view.contentY + view.height, "pressed twice: at the hit")

        preview.fileList.currentIndex = 0
        tryVerify(() => !preview.reading, 5000)
        preview.showHit(hit)
        verify(preview.reading)
        preview.fileList.currentIndex = 2
        tryVerify(() => !preview.reading && view.count >= 400, 5000)
        compare(view.contentY, view.originY, "another file chosen meanwhile, from its top")
    }

    function test_a_file_explorer_cant_show_is_said() { // spec: ARCH-121
        const core = makeCore()
        const shim = makeShim()
        const panel = makePanel(core, {shim: shim})
        load(core)
        const dir = TestFiles.newDir("bundle-moved")
        const preview = previewed(core, panel, previewOf(dir))
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.confirmSaveButton.click()
        answer(core, isTool("diagnostics.bundle_save"), ok({path: dir + "/picked.zip", bytes: 1, files: [], redactions: 0}))
        tryVerify(() => panel.explorerButton.visible, 5000)
        shim.accepts = false
        panel.explorerButton.click()
        compare(panel.banner.kind, "danger")
        verify(panel.banner.text.indexOf("Explorer can't show") >= 0, panel.banner.text)
        verify(panel.banner.text.indexOf(dir + "/picked.zip") >= 0, panel.banner.text)
    }

    function test_explorer_takes_only_an_existing_zip() { // spec: ARCH-121
        const dir = TestFiles.newDir("explorer")
        const zip = dir + "/a.zip"
        verify(TestFiles.write(zip, "x"))
        verify(TestFiles.write(dir + "/a.exe", "x"))
        verify(TestFiles.mkpath(dir + "/folder.zip"))
        const argument = LilShim.explorerSelectArgument(zip)
        verify(argument.startsWith('/select,"') && argument.endsWith('a.zip"'), argument)
        verify(argument.indexOf("/", 1) < 0 || argument.indexOf("\\") > 0, "native separators: " + argument)
        for (const refused of [dir + "/missing.zip", dir + "/a.exe", dir + "/folder.zip", "a.zip", ""])
            compare(LilShim.explorerSelectArgument(refused), "", refused)
    }

    // PDF-R22, PDF-R23: a bundle being made is a long call. After the slow-call wait the panel says
    // so; "Stop waiting" gives its button and the keyboard back, and the preview that comes after
    // all is removed, not opened.
    function test_a_slow_bundle_can_be_let_go_of() { // spec: APP-034, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        panel.slowWaitMs = 300
        panel.exportButton.click()
        verify(!panel.exportSlowLine.visible, "no line before the slow-call wait")
        const late = nextCall(core, isTool("diagnostics.bundle"))
        tryVerify(() => panel.exportSlowLine.visible, 5000)
        compare(panel.exportSlowLine.button.text, "Stop waiting")
        panel.exportSlowLine.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!panel.exportSlowLine.visible && panel.exportButton.enabled, "the button is back")
        tryVerify(() => panel.exportButton.activeFocus, 2000, "with the keyboard: " + win.activeFocusItem)
        const dir = TestFiles.newDir("bundle-late")
        answered[late.id] = true
        core.respond(late.id, ok(previewOf(dir)))
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_0123456789abcdef"})
        verify(!panel.bundlePreview.opened, "nobody waits for it")
        verify(panel.exportButton.activeFocus)

        // The next one opens as ever.
        previewed(core, panel, previewOf(dir))
        verify(!panel.exportSlowLine.visible)
        panel.bundlePreview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    // The same in the save step: "Stop waiting" keeps the form there is; a save's line only hides,
    // since the zip may still be written, and how it ends is said.
    function test_a_slow_form_and_a_slow_save_say_so() { // spec: APP-034, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const win = panel.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 5000)
        panel.slowWaitMs = 300
        const dir = TestFiles.newDir("bundle-slow-save")
        const preview = previewed(core, panel, previewOf(dir))
        const line = preview.slowLine
        preview.saveButton.click()
        answer(core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        preview.fullForm.click()
        const other = nextCall(core, isTool("diagnostics.bundle"))
        compare(preview.confirmSaveButton.text, "Save", "nothing is being saved")
        tryVerify(() => line.visible, 5000)
        compare(line.button.text, "Stop waiting")
        line.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!line.visible && !preview.busy && !preview.fullForm.checked, "the form there is")
        tryVerify(() => preview.fullForm.activeFocus, 2000, "the keyboard: " + win.activeFocusItem)
        answered[other.id] = true
        core.respond(other.id, ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"})))
        compare(answer(core, isTool("diagnostics.bundle_discard"), ok({})).args, {preview: "bp_fedcba9876543210"})
        compare(preview.form, "shareable")

        preview.confirmSaveButton.click()
        const save = nextCall(core, isTool("diagnostics.bundle_save"))
        compare(preview.confirmSaveButton.text, "Saving…")
        tryVerify(() => line.visible, 5000)
        compare(line.button.text, "Hide")
        line.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!line.visible && preview.busy, "it still waits")
        answered[save.id] = true
        core.respond(save.id, failed({code: "store.io", message: "The diagnostics bundle could not be written"}))
        tryVerify(() => preview.banner.visible, 5000)
        tryVerify(() => preview.confirmSaveButton.activeFocus, 2000, "the keyboard: " + win.activeFocusItem)
        preview.backButton.click()
        preview.discardButton.click()
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
    }

    // QA-120: the finding page makes a bundle from its finding: "Make a bundle for this finding"
    // (a tab stop, named) asks for a preview with the finding's id and opens it as the export
    // does, with a line naming the finding by its title; a switch to the full form asks again
    // with the same finding. The panel's own export names no finding, even after one. By
    // keyboard: the preview takes the focus as it opens, and gives it back as it closes to the
    // button that opened it, or to the findings list when that button is gone.
    function test_a_finding_makes_a_bundle_of_its_own() { // spec: QA-120, QA-121
        const core = makeCore()
        const panel = makePanel(core)
        load(core)
        const f = Shapes.finding()
        loadDiagnostics(core, [f])
        tryVerify(() => panel.findingsList.repeater.count === 1, 5000)
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.quietDetail(f)))
        const action = panel.findingDetail.bundleButton
        tryVerify(() => action.visible, 5000)
        compare(action.text, Words.findingBundleLabel)
        compare(action.Accessible.name, "Make a bundle for this finding")
        compare(action.focusPolicy, Qt.StrongFocus, "a tab stop")
        verify(action.enabled)
        const preview = panel.bundlePreview
        const dir = TestFiles.newDir("bundle-finding")
        const win = action.Window.window
        win.requestActivate()
        // Space on `button`, once it has the keyboard focus.
        const press = button => {
            button.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => win.active && button.activeFocus, 2000, button.text + " has the focus")
            keyClick(Qt.Key_Space)
        }
        const findingLine = () => find(preview, i => i.objectName === "findingLine")

        press(action)
        const made = answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        compare(made.args, {preview: true, finding: f.id})
        tryVerify(() => preview.visible && preview.lineView.count > 0, 5000)
        verify(!action.enabled, "one bundle at a time")
        tryVerify(() => preview.fileList.activeFocus, 2000, "the preview takes the focus")
        const line = findingLine()
        verify(line.visible)
        compare(line.text, Words.findingBundleLine(Words.findingTitle(core, f.code)))
        compare(line.text, "Made from one finding, with the logs of its time: "
                + "The suite found an orphan: output files on disk that no asset lists, probably left by a crash "
                + "while they were being saved.")
        verify(line.text.indexOf(f.id) < 0, "no id")

        preview.fullForm.click()
        const full = answer(core, isTool("diagnostics.bundle"),
                            ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"})))
        compare(full.args, {preview: true, form: "full", finding: f.id}, "the full form keeps the finding")
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => preview.form === "full", 5000)
        verify(findingLine().visible, "and still says so")
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && action.enabled, 5000)
        tryVerify(() => action.activeFocus, 2000, "the focus is back on the finding's button")

        // The panel's export: no finding, no line, and the focus back on Export.
        press(panel.exportButton)
        compare(answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir))).args, {preview: true})
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000, "the preview takes the focus")
        verify(!findingLine().visible, "no finding named")
        preview.fullForm.click()
        compare(answer(core, isTool("diagnostics.bundle"),
                       ok(previewOf(dir, {preview: "bp_fedcba9876543210", form: "full"}))).args,
                {preview: true, form: "full"})
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => preview.form === "full", 5000)
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && panel.exportButton.activeFocus, 5000, "the focus is back on Export")

        // The finding's button gone meanwhile (no finding open): the findings list takes it.
        press(action)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000)
        panel.selectedFinding = ""
        tryVerify(() => !action.visible, 2000)
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        const row = panel.findingsList.repeater.itemAt(0)
        tryVerify(() => !preview.visible && row.button.activeFocus, 5000, "the focus is on the findings list")

        // The opener gone and no finding listed: "Export diagnostics bundle" takes it.
        panel.findingsList.selected(f.id)
        answer(core, isTool("diagnostics.finding"), ok(Shapes.quietDetail(f)))
        tryVerify(() => action.visible && action.enabled, 5000)
        press(action)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000)
        core.emit("diagnostics", "event", {kind: "finding_changed", finding: f.id})
        answer(core, isTool("diagnostics.findings"), ok({findings: []}))
        tryVerify(() => panel.findingsList.repeater.count === 0, 5000)
        panel.selectedFinding = ""
        tryVerify(() => !action.visible, 2000)
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && panel.exportButton.activeFocus, 5000, "the focus is on Export")

        // And with Export off too: the panel itself, never a hidden item.
        press(panel.exportButton)
        answer(core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        tryVerify(() => preview.visible && preview.fileList.activeFocus, 5000)
        panel.exporting = true
        verify(!panel.exportButton.enabled, "Export is off")
        press(preview.discardButton)
        answer(core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible && panel.activeFocus, 5000, "the focus is on the panel")
        verify(win.activeFocusItem === panel, "the panel itself, shown: " + win.activeFocusItem)
        panel.exporting = false
    }

    // --- The bundle preview never takes the keyboard from someone typing elsewhere -------------

    // Export, Diagnostics put behind a tab, typing in another panel, then the answer comes: the
    // preview opens without the focus, and doesn't take it when Diagnostics is shown again.
    function test_a_bundle_answer_behind_a_tab_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        focusField(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-behind")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        verifyTypingReaches(t, "x", "the answer behind a tab")
        t.dock.setAsCurrentTab()
        tryVerify(() => t.panel.isOnScreen && t.panel.bundlePreview.visible, 5000)
        verifyTypingReaches(t, "y", "Diagnostics shown again")
        t.shell.destroy()
        wait(100)
    }

    // Save, Diagnostics put behind a tab, typing in another panel, then the save finishes with
    // findings listed: the focus stays in the field, not on a hidden row.
    function test_a_bundle_saved_behind_a_tab_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        loadDiagnostics(t.core, [Shapes.finding()])
        tryVerify(() => t.panel.findingsList.repeater.count === 1, 5000)
        const dir = TestFiles.newDir("bundle-save-behind")
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        preview.saveButton.click()
        answer(t.core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        preview.confirmSaveButton.click()
        const save = nextCall(t.core, isTool("diagnostics.bundle_save"))
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        focusField(t)
        answered[save.id] = true
        verify(t.core.respond(save.id, ok({path: dir + "/lilith.zip", bytes: 5, files: [], redactions: 0})))
        answer(t.core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.opened, 5000)
        verifyTypingReaches(t, "x", "the save behind a tab")
        t.shell.destroy()
        wait(100)
    }

    // Diagnostics on screen, the focus in another docked panel: neither the preview's opening
    // nor its closing takes it. A close comes by itself when a save finishes (a click on Discard
    // or Save puts the focus in the panel first, so that one is yours): the save is sent, then
    // you type in the other panel while it runs.
    function test_a_bundle_beside_another_panel_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        const dir = TestFiles.newDir("bundle-beside")
        t.panel.exportButton.click()
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        focusField(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(dir))))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.visible, 5000)
        verify(t.panel.isOnScreen)
        verifyTypingReaches(t, "x", "the preview opened beside")
        preview.saveButton.click()
        answer(t.core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        preview.confirmSaveButton.click()
        const save = nextCall(t.core, isTool("diagnostics.bundle_save"))
        focusField(t)
        answered[save.id] = true
        verify(t.core.respond(save.id, ok({path: dir + "/lilith.zip", bytes: 5, files: [], redactions: 0})))
        answer(t.core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.visible, 5000)
        verify(t.panel.isOnScreen)
        verifyTypingReaches(t, "y", "the preview closed beside")
        t.shell.destroy()
        wait(100)
    }

    // Typing in another panel, then off to another window while the bundle is made: the answer
    // comes meanwhile, and back in the window the field still has the keyboard.
    function test_a_bundle_answer_while_away_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.click()
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        focusField(t)
        leaveWindow(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-away")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        verifyTypingReaches(t, "x", "the answer while away")
        t.shell.destroy()
        wait(100)
    }

    // The same with a save that finishes while away: Export doesn't take the keyboard.
    function test_a_bundle_saved_while_away_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        const dir = TestFiles.newDir("bundle-save-away")
        t.panel.exportButton.click()
        answer(t.core, isTool("diagnostics.bundle"), ok(previewOf(dir)))
        const preview = t.panel.bundlePreview
        tryVerify(() => preview.opened, 5000)
        preview.saveButton.click()
        answer(t.core, isTool("diagnostics.bundle_destination"), ok({synced: false}))
        tryVerify(() => preview.confirmSaveButton.enabled, 5000)
        preview.confirmSaveButton.click()
        const save = nextCall(t.core, isTool("diagnostics.bundle_save"))
        focusField(t)
        leaveWindow(t)
        answered[save.id] = true
        verify(t.core.respond(save.id, ok({path: dir + "/lilith.zip", bytes: 5, files: [], redactions: 0})))
        answer(t.core, isTool("diagnostics.bundle_discard"), ok({}))
        tryVerify(() => !preview.opened, 5000)
        comeBack(t)
        verifyTypingReaches(t, "x", "the save while away")
        t.shell.destroy()
        wait(100)
    }

    // The focus in Diagnostics when the window went inactive: the preview still takes it, and has
    // it back in the window.
    function test_a_bundle_answer_while_away_from_diagnostics_takes_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        leaveWindow(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-away-own")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        tryVerify(() => t.panel.bundlePreview.fileList.activeFocus, 5000,
                  "the preview has the keyboard: " + t.shell.activeFocusItem)
        t.shell.destroy()
        wait(100)
    }

    // Diagnostics behind a tab with the focus nowhere: the window inactive, and the item it last
    // had (Export) hidden with the panel. Only the panel being off screen stops the answer from
    // moving the focus here: back in the window, nothing of the hidden preview has it. (A tab
    // switch in an active window gives the focus to the new tab's dock, another panel's, so that
    // path never reaches the check.)
    function test_a_bundle_answer_behind_a_tab_takes_no_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 2000)
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        leaveWindow(t)
        t.shell.docks.hardware.setAsCurrentTab()
        tryVerify(() => !t.panel.isOnScreen, 5000, "Diagnostics behind a tab")
        verify(!t.panel.exportButton.visible, "the item the window had is hidden")
        compare(t.shell.activeFocusItem, null, "the window is still inactive")
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-behind-nowhere")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        // The window gives the keyboard back where its own tab switch left it (the hidden dock's
        // scope); nothing of the preview's has it.
        let inPreview = false
        for (let i = t.shell.activeFocusItem; i; i = i.parent)
            inPreview = inPreview || i === t.panel.bundlePreview
        verify(!inPreview, "the hidden preview hasn't the focus: " + t.shell.activeFocusItem)
        t.shell.destroy()
        wait(100)
    }

    // Diagnostics floats, and is docked into the main window, active and with a field of another
    // panel typed in, while the bundle is made; then off to another window. Back in the window,
    // the field still has the keyboard: the panel knows its new window's last focus item, though
    // that never changed there.
    function test_a_bundle_answer_after_docking_leaves_the_focus() { // spec: QA-121, APP-156
        const t = shellOnDiagnostics()
        t.dock.isFloating = true
        tryVerify(() => t.panel.Window.window && t.panel.Window.window !== t.shell && t.panel.isOnScreen, 5000, "floating")
        t.panel.Window.window.requestActivate()
        t.panel.exportButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => t.panel.exportButton.activeFocus, 5000, "the keyboard is in the floating panel")
        keyClick(Qt.Key_Space)
        const call = nextCall(t.core, isTool("diagnostics.bundle"))
        t.shell.requestActivate()
        tryVerify(() => t.shell.active, 5000)
        focusField(t)
        t.dock.isFloating = false
        tryVerify(() => !t.dock.isFloating && t.panel.Window.window === t.shell && t.panel.isOnScreen, 5000, "docked again")
        verifyTypingReaches(t, "w", "docked")
        leaveWindow(t)
        answered[call.id] = true
        verify(t.core.respond(call.id, ok(previewOf(TestFiles.newDir("bundle-docked")))))
        tryVerify(() => t.panel.bundlePreview.opened, 5000)
        comeBack(t)
        verifyTypingReaches(t, "x", "the answer after docking")
        t.shell.destroy()
        wait(100)
    }
}
