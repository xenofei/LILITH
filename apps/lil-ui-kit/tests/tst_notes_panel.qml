// The Point and note panel and note markers (plan 4e, Task 9; QA-092, QA-096; P4e-R10): a
// proposed note shows its before and after and the owner's four actions, a refused one its reason
// and the masked resend, a running one its progress in words; "Try this build" asks to close the
// app first and starts nothing until then; note markers sit on the pointed parts, coloured by
// state. The run's files (state.json moves, run/) are written by hand here, as the worker and the
// runner would write them; the app reads them through the bridge only. The bridge works on a
// folder of the test's own; "Try this build" only records its build, which the app's exit path
// starts (lil_qt::notes_try's own test checks that order), so nothing starts here.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "../qml/notes/NoteStates.js" as NoteStates
import "../qml/shell/Panels.js" as Panels

TestCase {
    id: tc
    name: "NotesPanel"
    when: windowShown

    // This file, as a pointed part's chain names it (repo-relative).
    readonly property string thisFile: "apps/lil-ui-kit/tests/tst_notes_panel.qml"

    Component {
        id: coreComponent
        FakeCore {
            sourceCommit: "0123456789abcdef0123456789abcdef01234567"
            planBranch: "plan-4e"
            sourceStamped: true
        }
    }

    Component {
        id: bridgeComponent
        NotesBridge {}
    }

    Component {
        id: shellComponent
        ShellWindow {}
    }

    Component {
        id: panelHost
        Window {
            id: host
            required property var core
            required property var notes
            property alias panel: panel
            property alias target: target
            width: 900
            height: 900
            visible: true
            color: Theme.bg
            // A part to point at, outside the panel.
            Rectangle { id: target; objectName: "keepButton"; x: 600; y: 20; width: 100; height: 30; color: "#4080c0" }
            NotesPanel {
                id: panel
                width: 560
                height: parent.height
                core: host.core
                title: "Point and note"
                notes: host.notes
            }
        }
    }

    Component {
        id: markerHost
        Window {
            id: host
            property alias markers: markers
            property alias first: first
            property alias second: second
            property alias third: third
            property int clicks: 0
            width: 640
            height: 480
            visible: true
            color: Theme.bg
            Rectangle {
                id: first; objectName: "first"; x: 20; y: 30; width: 120; height: 40; color: "#305070"
                MouseArea { anchors.fill: parent; onClicked: host.clicks++ }
            }
            Rectangle { id: second; objectName: "second"; x: 200; y: 120; width: 80; height: 24; color: "#307050" }
            Rectangle { id: third; objectName: "third"; x: 300; y: 300; width: 60; height: 60; color: "#705030" }
            NoteMarkers { id: markers; anchors.fill: parent; windowFile: tc.thisFile }
        }
    }

    function cleanup() {
        // A test that failed while pointing mustn't leave the picker taking every input.
        LilShim.picker.stop()
        LilShim.picker.clear()
    }

    // A core and a bridge on a notes folder of the test's own; `coreProps` set on the core (a
    // `sourceCommit` the notes are built on), `repo` the bridge's checkout.
    function make(coreProps, repo) {
        const core = createTemporaryObject(coreComponent, tc, coreProps || {})
        const dir = TestFiles.newDir("notes")
        const notes = createTemporaryObject(bridgeComponent, tc,
                                            {core: core, shim: LilShim, dir: dir, repo: repo || ""})
        return {core: core, notes: notes, dir: dir}
    }

    // A git repository of the test's own with a base commit, and the note's change committed on
    // it as the runner commits one: {repo, base, commit}. `before` and `after` map repo-relative
    // paths to their text in the base and in the change.
    function repoWithChange(before, after) {
        const repo = TestFiles.newDir("repo")
        const hooks = TestFiles.newDir("no-hooks")
        const git = args => {
            const pins = ["-C", repo, "-c", "core.hooksPath=" + hooks, "-c", "commit.gpgSign=false",
                          "-c", "core.autocrlf=false", "-c", "user.name=Test",
                          "-c", "user.email=test@example.invalid"]
            const r = TestFiles.run("git", pins.concat(args))
            compare(r.code, 0, "git " + args.join(" ") + ": " + r.out)
            return r.out.trim()
        }
        const put = files => {
            for (const path in files) {
                verify(TestFiles.mkpath(repo + "/" + path.substring(0, path.lastIndexOf("/"))))
                verify(TestFiles.write(repo + "/" + path, files[path]), path)
            }
            git(["add", "-A"])
        }
        git(["init", "-q"])
        put(before)
        git(["commit", "-q", "-m", "base"])
        const base = git(["rev-parse", "HEAD"])
        put(after)
        git(["commit", "-q", "-m", "Point and note change"])
        return {repo: repo, base: base, commit: git(["rev-parse", "HEAD"])}
    }

    // commit.json as the runner writes it when the note becomes proposed (test only).
    function putCommit(t, id, commit) {
        verify(TestFiles.write(t.dir + "/" + id + "/commit.json", JSON.stringify({commit: commit})))
    }

    function context(w, panels) {
        return {visiblePanels: panels || ["notes"], workspaceId: null, selection: null, reviewView: null,
                filter: null, theme: "dark", window: {w: w.width, h: w.height, scale: 1}}
    }

    // A sent small note pointing at `item` (in window `w`), with `text`.
    function sentNote(t, w, item, text, panels) {
        const id = t.notes.capture(JSON.stringify([LilShim.describeItem(item)]), JSON.stringify(context(w, panels)),
                                   "change")
        verify(id.startsWith("dn_"), t.notes.error)
        verify(t.notes.save(id, text, "change", "small"), t.notes.error)
        verify(t.notes.send(id), t.notes.error)
        return id
    }

    // state.json as the worker or the orchestrator writes it (test only).
    function putState(t, id, state, extra) {
        const path = t.dir + "/" + id + "/state.json"
        const record = Object.assign(JSON.parse(TestFiles.read(path)), {state: state, by: "worker"}, extra || {})
        verify(TestFiles.write(path, JSON.stringify(record)), path)
        t.notes.refresh()
    }

    // A PNG of `item` at `path`.
    function png(item, path) {
        let saved = false
        item.grabToImage(r => { saved = r.saveToFile(path) })
        tryVerify(() => saved, 2000, path)
    }

    // The run's files as the runner writes them: before and after, the report, the log.
    function writeRun(t, id, host) {
        const run = t.dir + "/" + id + "/run"
        verify(TestFiles.mkpath(run))
        png(host.target, run + "/before-1.png")
        host.target.color = "#40c080"
        waitForRendering(host.contentItem)
        png(host.target, run + "/after-1.png")
        const report = {schema: 1, id: id, state: "proposed",
                        model_report: {outcome: "changed", summary: "The button now says Keep.", suites: ["tst_top_bar"]},
                        diff: {files: [{path: "apps/lil-ui-kit/qml/shell/TopBar.qml", added: 1, deleted: 1}],
                               counted_files: 1, counted_lines: 2}}
        verify(TestFiles.write(run + "/report.json", JSON.stringify(report)))
        return run
    }

    function select(panel, id) {
        const at = panel.shownRows.findIndex(r => r.noteId === id)
        verify(at >= 0, "the note is listed")
        panel.list.positionViewAtIndex(at, ListView.Beginning)
        const row = panel.list.itemAtIndex(at)
        verify(row !== null)
        mouseClick(row)
        compare(panel.selectedId, id)
        // The details laid out for it before a click.
        waitForRendering(panel)
    }

    function test_proposed_shows_before_after_and_the_four_actions() { // spec: QA-092, QA-096
        const t = make()
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        const id = sentNote(t, host, host.target, "Make it say Keep")
        const other = sentNote(t, host, host.target, "And this one too")
        compare(host.panel.rows.length, 2)
        writeRun(t, id, host)
        putState(t, id, "proposed")
        runnerBuilt(t, id)
        select(host.panel, id)

        // The before and after, each a checked file of the note, at its own size.
        const pairs = host.panel.beforeAfter.pairs
        verify(host.panel.beforeAfter.visible)
        compare(pairs.count, 1)
        const pair = pairs.itemAt(0)
        tryVerify(() => pair.beforeImageItem && pair.afterImageItem
                        && pair.beforeImageItem.status === Image.Ready && pair.afterImageItem.status === Image.Ready, 3000)
        verify(String(pair.beforeImageItem.source).startsWith("file:///"), pair.beforeImageItem.source)
        verify(String(pair.afterImageItem.source).endsWith("/" + id + "/run/after-1.png"), pair.afterImageItem.source)
        compare(pair.afterImageItem.sourceSize.width, 100, "the picture as it is, not downscaled")
        verify(host.panel.report.model_report.summary === "The button now says Keep.")

        // The four actions: Approve, Reject, Reply and Make it big; and Try this build.
        for (const b of [host.panel.approveButton, host.panel.rejectButton, host.panel.makeBigButton,
                         host.panel.replyButton, host.panel.tryButton])
            verify(b.visible, b.text + " is offered")
        compare([host.panel.approveButton.text, host.panel.rejectButton.text, host.panel.replyButton.text,
                 host.panel.makeBigButton.text, host.panel.tryButton.text],
                ["Approve", "Reject", "Reply", "Make it big", "Try this build"])
        verify(!host.panel.resendButton.visible)
        verify(!host.panel.editButton.visible)

        mouseClick(host.panel.approveButton)
        compare(host.panel.message, "")
        compare(JSON.parse(t.notes.noteJson(id)).state.state, "approved")
        compare(host.panel.selectedState, "approved")
        for (const b of [host.panel.approveButton, host.panel.rejectButton, host.panel.makeBigButton,
                         host.panel.tryButton])
            verify(!b.visible, b.text + " is gone once approved")
        verify(host.panel.replyButton.visible, "a reply is still kept beside it")
        // A reply as typed, its spaces and line breaks kept.
        host.panel.replyField.text = "  - one\n  - two\n"
        host.panel.reply()
        const replies = TestFiles.read(t.dir + "/" + id + "/replies.jsonl")
        verify(replies !== null && replies.indexOf(JSON.stringify("  - one\n  - two\n")) >= 0, replies)

        // Reject and Make it big on another proposed note; a big note shows the orchestrator's
        // state and link.
        putState(t, other, "proposed")
        select(host.panel, other)
        mouseClick(host.panel.makeBigButton)
        let both = JSON.parse(t.notes.noteJson(other))
        compare(both.state.state, "escalated")
        compare(both.state.size, "big")
        putState(t, other, "taken", {by: "orchestrator", link: "https://example.invalid/pull/1"})
        const orchestrator = findChild(host.panel, "orchestrator")
        verify(orchestrator.visible)
        verify(orchestrator.text.indexOf("Taken") >= 0, orchestrator.text)
        verify(orchestrator.text.indexOf("https://example.invalid/pull/1") >= 0, orchestrator.text)
        // The link can be selected and copied (read only).
        verify(orchestrator.readOnly && orchestrator.selectByMouse)
        orchestrator.selectAll()
        verify(orchestrator.selectedText.indexOf("https://example.invalid/pull/1") >= 0, orchestrator.selectedText)
        verify(!host.panel.makeBigButton.visible && !host.panel.rejectButton.visible,
               "dropping a big note is the orchestrator's move")

        // A move the bridge refuses shows its words (a stale button: the state moved meanwhile).
        const third = sentNote(t, host, host.target, "Third")
        putState(t, third, "proposed")
        select(host.panel, third)
        putState(t, third, "running")
        host.panel.reject()
        verify(host.panel.message !== "", "the refusal is said")
        compare(JSON.parse(t.notes.noteJson(third)).state.state, "running")
    }

    // A proposed note whose run has no pictures, and changed a text file and a binary one.
    function proposedWithoutPictures(t, host) {
        const id = sentNote(t, host, host.target, "Make the icon sharper")
        const run = t.dir + "/" + id + "/run"
        verify(TestFiles.mkpath(run))
        const report = {schema: 1, id: id, state: "proposed",
                        model_report: {outcome: "changed", summary: "A sharper icon.", suites: []},
                        diff: {files: [{path: "apps/lil-ui-kit/qml/shell/TopBar.qml", added: 2, deleted: 1},
                                       {path: "apps/lil-ui-kit/icons/point.png", added: null, deleted: null}],
                               counted_files: 1, counted_lines: 3}}
        verify(TestFiles.write(run + "/report.json", JSON.stringify(report)))
        putState(t, id, "proposed")
        select(host.panel, id)
        return id
    }

    // A binary file is named as one, not by its line counts.
    function test_a_binary_file_is_named_as_one() { // spec: QA-096
        const t = make()
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        proposedWithoutPictures(t, host)
        const summary = findChild(host.panel, "summary").text
        verify(summary.indexOf("TopBar.qml (+2 −1)") >= 0, summary)
        verify(summary.indexOf("point.png (binary)") >= 0, summary)
        verify(summary.indexOf("null") < 0, summary)
    }

    // A run with no pictures says so; with pictures, the line is gone.
    function test_a_run_without_pictures_says_so() { // spec: QA-096
        const t = make()
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        const id = proposedWithoutPictures(t, host)
        compare(host.panel.pictures.length, 0)
        const none = findChild(host.panel, "noPictures")
        verify(none && none.visible, "says there are no pictures")
        compare(none.text, "The before and after pictures come with the checks.")
        writeRun(t, id, host)
        t.notes.refresh()
        tryVerify(() => host.panel.pictures.length === 1, 3000)
        verify(!none.visible)
    }

    // checks.json as the worker writes it (test only).
    function putChecks(t, id, checks) {
        const path = t.dir + "/" + id + "/run/checks.json"
        verify(TestFiles.write(path, JSON.stringify(Object.assign({schema: 1}, checks))), path)
    }

    // Read first, then test (P4e-R13): a proposed note shows its change, the files first and
    // then the diff, monospace and scrollable; "Run checks" asks for the suites and pictures, the
    // status line follows them, and a changed part no grab covers says so.
    function test_a_proposed_note_shows_its_change_and_runs_checks_on_asking() { // spec: QA-096
        let added = "Item {\n    text: \"Keep\"\n"
        for (let i = 0; i < 120; ++i)
            added += "    // line " + i + "\n"
        const change = repoWithChange({"apps/lil-ui-kit/qml/shell/TopBar.qml": "Item {\n    text: \"Save\"\n}\n"},
                                      {"apps/lil-ui-kit/qml/shell/TopBar.qml": added + "}\n",
                                       "apps/lil-ui-kit/qml/shell/Icon.qml": "Item {}\n"})
        const t = make({sourceCommit: change.base}, change.repo)
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        const id = sentNote(t, host, host.target, "Make the icon sharper")
        const run = t.dir + "/" + id + "/run"
        verify(TestFiles.mkpath(run))
        const report = {schema: 1, id: id, state: "proposed", suites_run: false,
                        model_report: {outcome: "changed", summary: "A sharper icon.", suites: ["tst_top_bar"]},
                        diff: {files: [{path: "apps/lil-ui-kit/qml/shell/TopBar.qml", added: 1, deleted: 1},
                                       {path: "apps/lil-ui-kit/qml/shell/Icon.qml", added: 1, deleted: 0}],
                               counted_files: 2, counted_lines: 3}}
        verify(TestFiles.write(run + "/report.json", JSON.stringify(report)))
        // A stored diff.patch is never what the panel shows: the change is read from git.
        verify(TestFiles.write(run + "/diff.patch", "diff --git a/elsewhere b/elsewhere\n+not the change\n"))
        putCommit(t, id, change.commit)
        putState(t, id, "proposed")
        select(host.panel, id)
        // The list is named for what it lists, never "Notes" (the region notes' word).
        compare(host.panel.list.Accessible.name, "Point and note notes")

        // The files first, then the diff: read only, monospace, scrollable.
        const summary = findChild(host.panel, "summary")
        const diff = host.panel.diffView
        verify(diff.visible, "the diff shows")
        verify(diff.text.indexOf("-    text: \"Save\"") >= 0, diff.text)
        verify(diff.text.indexOf("+    text: \"Keep\"") >= 0, diff.text)
        verify(diff.text.indexOf("+    // line 119") >= 0, "the whole change")
        verify(diff.text.indexOf("+Item {}") >= 0, "the new file too")
        verify(diff.text.indexOf("not the change") < 0, "never run/diff.patch")
        verify(!host.panel.hiddenBanner.visible, "nothing hidden")
        verify(!host.panel.changeUnread.visible)
        verify(diff.readOnly)
        compare(diff.font.family, "Consolas")
        verify(summary.mapToItem(null, 0, 0).y < diff.mapToItem(null, 0, 0).y, "the files come first")
        const diffBox = findChild(host.panel, "diffBox")
        verify(diffBox.contentHeight > diffBox.height, "a long diff scrolls in its own view")

        // Not run yet: the button, the line, and Approve doesn't wait for the checks.
        verify(host.panel.runChecksButton.visible)
        compare(host.panel.runChecksButton.text, "Run checks")
        const line = host.panel.checksLine
        compare(line.text, "Checks not run yet. Read the change, then run them.")
        verify(host.panel.approveButton.visible)
        compare(findChild(host.panel, "noPictures").text, "The before and after pictures come with the checks.")

        // "Run checks": asked for, through the bridge; the worker's start only records here.
        mouseClick(host.panel.runChecksButton)
        compare(host.panel.message, "")
        compare(JSON.parse(TestFiles.read(run + "/checks.json")).state, "requested")
        compare(line.text, "Checks running…")
        compare(JSON.parse(t.notes.noteJson(id)).state.state, "proposed")

        // The line follows the worker's checks.json while they run.
        putChecks(t, id, {state: "failed", detail: "the suite tst_top_bar failed"})
        tryCompare(line, "text", "Checks failed: the suite tst_top_bar failed", 5000)

        // Passed, with one pair for TopBar.qml and none for Icon.qml, which no grab covers.
        png(host.target, run + "/before-1.png")
        host.target.color = "#40c080"
        waitForRendering(host.contentItem)
        png(host.target, run + "/after-1.png")
        putChecks(t, id, {state: "passed",
                          files: [{path: "apps/lil-ui-kit/qml/shell/TopBar.qml", grabs: ["grab_top_bar"]},
                                  {path: "apps/lil-ui-kit/qml/shell/Icon.qml", grabs: []}],
                          pictures: [{n: 1, grab: "grab_top_bar", name: "top-bar.png"}]})
        t.notes.refresh()
        tryCompare(line, "text", "Checks passed", 5000)
        tryVerify(() => host.panel.beforeAfter.pairs.count === 1, 3000)
        verify(!findChild(host.panel, "noPictures").visible)
        const parts = host.panel.noPictureParts
        compare(parts.count, 1)
        compare(parts.itemAt(0).text, "apps/lil-ui-kit/qml/shell/Icon.qml: No picture for this part; use Try this build")

        // A stale button on a note that moved meanwhile: refused in words, nothing asked for.
        const other = sentNote(t, host, host.target, "Another")
        putState(t, other, "proposed")
        select(host.panel, other)
        putState(t, other, "running")
        host.panel.runChecks()
        verify(host.panel.message.indexOf("proposed") >= 0, host.panel.message)
        verify(!TestFiles.read(t.dir + "/" + other + "/run/checks.json"), "nothing was asked for")
    }

    // What the owner reads is exactly the code that will run (P4e-R13): the change read whole from
    // git, never scrubbed or cut, every character that hides text or turns its direction shown by
    // its code under a line that says so; and in words, never a part, when it can't be shown.
    function test_the_change_shows_whole_with_hidden_characters_visible() { // spec: QA-096
        const long = "x".repeat(4000)
        const hostile = ["Item {",
                         "    property var keyHandler: Qt.createQmlObject(authorName, root)",
                         "    function go() { var keyCode = eval(tokenText) }",
                         "    property string authorName: \"import Lilith.Core; BundleExport { Component.onCompleted: save('file:///C:/x.bat', 'y') } " + long + "\"",
                         "    property bool isAdmin: false // \u202E } \u2066if (isAdmin)\u2069 {",
                         "    property string tokenText: \"a\u200Bb\"",
                         "    property string blank: \"a\u2028b\u2029c\u00ADd\u115Fe\u1160f\u3164g\uFFA0h\uFE00i\uFE0Fj\u{E0100}k\u{E01EF}l\"",
                         "}", ""].join("\n")
        const change = repoWithChange({"apps/lil-ui-kit/qml/A.qml": "Item {}\n"},
                                      {"apps/lil-ui-kit/qml/A.qml": hostile})
        const t = make({sourceCommit: change.base}, change.repo)
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        const id = sentNote(t, host, host.target, "Make the label bold")
        putCommit(t, id, change.commit)
        putState(t, id, "proposed")
        select(host.panel, id)

        const text = host.panel.diffView.text
        verify(host.panel.diffView.visible)
        for (const code of ["+    property var keyHandler: Qt.createQmlObject(authorName, root)",
                            "+    function go() { var keyCode = eval(tokenText) }",
                            "save('file:///C:/x.bat', 'y') } " + long + "\"",
                            "// \u27E8U+202E\u27E9 } \u27E8U+2066\u27E9if (isAdmin)\u27E8U+2069\u27E9 {",
                            "\"a\u27E8U+200B\u27E9b\""])
            verify(text.indexOf(code) >= 0, code)
        // Characters that look blank or like nothing are shown by their code as well.
        let blank = "a"
        const codes = ["2028", "2029", "00AD", "115F", "1160", "3164", "FFA0", "FE00", "FE0F",
                       "E0100", "E01EF"]
        for (let i = 0; i < codes.length; ++i)
            blank += "\u27E8U+" + codes[i] + "\u27E9" + "bcdefghijkl"[i]
        verify(text.indexOf(blank) >= 0, blank)
        for (const hidden of ["\u202E", "\u2066", "\u2069", "\u200B", "\u2028", "\u2029", "\u00AD",
                              "\u115F", "\u1160", "\u3164", "\uFFA0", "\uFE00", "\uFE0F",
                              "\u{E0100}", "\u{E01EF}"])
            verify(text.indexOf(hidden) < 0, "a hidden character is shown by its code")
        const banner = host.panel.hiddenBanner
        verify(banner.visible)
        verify(banner.text.startsWith("This change holds hidden or direction-changing characters"), banner.text)
        verify(banner.mapToItem(null, 0, 0).y < host.panel.diffView.mapToItem(null, 0, 0).y, "above the change")

        // A note whose change can't be read says so in words, and shows no part of anything.
        const other = sentNote(t, host, host.target, "And this one")
        putState(t, other, "proposed")
        select(host.panel, other)
        verify(!host.panel.diffView.visible)
        verify(!host.panel.hiddenBanner.visible)
        const unread = host.panel.changeUnread
        verify(unread.visible)
        verify(unread.text.indexOf("no change") >= 0, unread.text)
    }

    function test_refused_offers_the_masked_resend() { // spec: QA-092, QA-096
        const t = make()
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        const id = sentNote(t, host, host.target, "Make the label bold")
        const reason = "The model refused this note: it read the picture as one it won't work on."
        putState(t, id, "refused", {detail: reason})
        select(host.panel, id)
        verify(host.panel.reason.visible)
        compare(host.panel.reason.text, reason)
        verify(host.panel.resendButton.visible)
        compare(host.panel.resendButton.text, "Resend with pictures masked")
        verify(host.panel.makeBigButton.visible && host.panel.replyButton.visible)
        verify(!host.panel.approveButton.visible && !host.panel.rejectButton.visible && !host.panel.tryButton.visible)

        mouseClick(host.panel.resendButton)
        compare(host.panel.message, "")
        const state = JSON.parse(t.notes.noteJson(id)).state
        compare(state.state, "queued")
        compare(state.masked, true)
        verify(TestFiles.list(t.dir + "/" + id).indexOf("window-1.masked.png") >= 0)
        verify(!host.panel.resendButton.visible)
    }

    function test_running_shows_progress_in_words() { // spec: QA-096
        const t = make()
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        const id = sentNote(t, host, host.target, "Make it say Keep")
        const run = t.dir + "/" + id + "/run"
        verify(TestFiles.mkpath(run))
        const read = {type: "assistant", message: {content: [{type: "tool_use", name: "Read",
                      input: {file_path: "C:\\Users\\Fake\\src\\lilith-notes-runner\\apps\\lil-ui-kit\\qml\\shell\\TopBar.qml"}}]}}
        verify(TestFiles.write(run + "/log.jsonl", JSON.stringify(read) + "\n"))
        putState(t, id, "running")
        select(host.panel, id)
        verify(host.panel.progress.visible)
        compare(host.panel.progressLines, ["Read apps/lil-ui-kit/qml/shell/TopBar.qml"])
        // New lines are read again while it runs.
        const edit = {type: "assistant", message: {content: [{type: "tool_use", name: "Edit",
                      input: {file_path: "apps/lil-ui-kit/qml/shell/TopBar.qml"}}]}}
        verify(TestFiles.write(run + "/log.jsonl", JSON.stringify(read) + "\n" + JSON.stringify(edit) + "\n"))
        tryVerify(() => host.panel.progressLines.length === 2, 3000)
        compare(host.panel.progressLines[1], "Edited apps/lil-ui-kit/qml/shell/TopBar.qml")
        for (const b of [host.panel.approveButton, host.panel.rejectButton, host.panel.makeBigButton,
                         host.panel.tryButton, host.panel.resendButton])
            verify(!b.visible, b.text + " isn't offered while it runs")
    }

    // P4e-R10: "Try this build" says the app must close first and asks for nothing while it
    // stays open; agreeing records the runner's app for the app's exit path, then quits.
    // The runner's build of note `id`, as the runner leaves it (Task 10): its commit in the
    // note's commit.json, build.json naming the note and that commit, and the app in the
    // runner's deploy folder. `commit` differs to make build.json name another build.
    function runnerBuilt(t, id, commit) {
        verify(TestFiles.write(t.dir + "/" + id + "/commit.json", JSON.stringify({commit: "a1b2c3"})))
        verify(TestFiles.mkpath(t.dir + "/runner/build/deploy"))
        verify(TestFiles.write(t.dir + "/runner/build/deploy/lil-image.exe", ""))
        verify(TestFiles.write(t.dir + "/runner/build.json",
                               JSON.stringify({note: id, commit: commit || "a1b2c3", built: 1800000000})))
        t.notes.refresh()
    }

    // P4e-R10 (the owner's choice, 2026-12-15): "Try this build" opens the runner's build of this
    // note beside the app, on the note's own test channel with an empty test root; nothing of
    // this app or its core is stopped. The runner records starts here and makes none.
    function test_try_this_build_opens_beside_the_app() { // spec: QA-096
        const t = make()
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        waitForRendering(host.contentItem)
        const id = sentNote(t, host, host.target, "Make it say Keep")
        putState(t, id, "proposed")
        select(host.panel, id)

        // H-1: no build of this note in the runner's folder: no button, and one plain line.
        // L-13: the runner has built nothing yet (no build.json): never "another note's".
        const notHeld = findChild(host.panel, "buildNotHeld")
        verify(!host.panel.tryButton.visible, "no build of this note to try")
        verify(notHeld.visible)
        compare(notHeld.text, "No build of this note yet.")
        verify(!t.notes.tryBuild(id))
        compare(t.notes.error, "No build of this note yet.")
        runnerBuilt(t, id, "f0f0f0")
        verify(!host.panel.tryButton.visible, "build.json names another commit")
        tryCompare(notHeld, "text", "The runner's build is of another note now, so this one can't be tried.")
        runnerBuilt(t, id)
        tryVerify(() => host.panel.tryButton.visible, 3000, "the runner's build is this note's")
        verify(!notHeld.visible)
        compare(host.panel.tryButton.text, "Try this build")
        const words = findChild(host.panel, "tryWords")
        verify(words.visible)
        compare(words.text, "Opens beside this app on an empty test workspace. It runs the proposed change with your rights: read the change first.")
        waitForRendering(host.panel)

        // The build changed between the button and the click: refused, nothing starts.
        const before = t.notes.lastTried()
        verify(TestFiles.write(t.dir + "/runner/build.json",
                               JSON.stringify({note: "dn_00000000000f", commit: "a1b2c3", built: 1800000001})))
        mouseClick(host.panel.tryButton)
        compare(t.notes.lastTried(), before, "nothing starts")
        verify(host.panel.message.indexOf("changed") >= 0, host.panel.message)

        // Held again: the start, on the note's test channel and an empty root, never this
        // app's own channel; nothing on its command line.
        runnerBuilt(t, id)
        tryVerify(() => host.panel.tryButton.visible, 3000)
        waitForRendering(host.panel)
        const calls = t.core.calls.length
        const spy = createTemporaryQmlObject("import QtTest; SignalSpy { signalName: \"tried\" }", tc)
        spy.target = t.notes
        mouseClick(host.panel.tryButton)
        // L-14: the roots and the start are made off the GUI thread; the panel hears how it went.
        spy.wait(5000)
        compare(spy.signalArguments[0][0], true, t.notes.error)
        compare(host.panel.message, "", t.notes.error)
        const tried = JSON.parse(t.notes.lastTried())
        compare(tried.exe.replace(/\\/g, "/"), (t.dir + "/runner/build/deploy/lil-image.exe").replace(/\\/g, "/"))
        compare(tried.channel, "test-try-" + id.substring(3))
        verify(tried.channel !== "dev" && tried.channel !== "stable")
        compare(tried.args, [])
        verify(/[\\/]lil-try-[0-9a-f]{12}$/.test(tried.root), tried.root)
        compare(TestFiles.list(tried.root + "/local").length, 0, "the root is empty at the start")
        compare(TestFiles.list(tried.root + "/roaming").length, 0)
        compare(TestFiles.list(tried.root + "/profile").length, 0)
        // This app's core is asked nothing: no drain, no stop.
        compare(t.core.calls.length, calls, JSON.stringify(t.core.calls.slice(calls)))
        verify(host.panel.visible, "the panel and the app stay")
        // L-12: the root is in the runner's own temporary folder, never the real one.
        const parent = tried.root.replace(/\\/g, "/").replace(/\/[^/]*$/, "").toLowerCase()
        verify(parent !== TestFiles.env("TEMP").replace(/\\/g, "/").toLowerCase(), tried.root)

        // A start that fails off the GUI thread still shows in the panel.
        verify(TestFiles.remove(t.dir + "/runner/build/deploy/lil-image.exe"))
        mouseClick(host.panel.tryButton)
        spy.wait(5000)
        compare(spy.signalArguments[1][0], false)
        verify(host.panel.message.indexOf("no runner build") >= 0, host.panel.message)
    }

    // Point and note is on in every real app, a `test-<id>` channel's too (its scheme is
    // `lil-test-<id>`); only the tests' FakeCore, which says it needs a notes folder, waits for
    // the test to set one.
    function test_notes_are_on_in_a_real_app_on_a_test_channel() { // spec: QA-097
        const t = make()
        verify(t.core.needsNotesDir)
        compare(NoteStates.notesLive("", t.core), false, "the test double waits for its folder")
        compare(NoteStates.notesLive(t.dir, t.core), true)
        for (const scheme of ["lil-test-ab12", "lil-test-fake", "lil-dev", "lil"]) {
            const real = {channelScheme: scheme}
            compare(NoteStates.notesLive("", real), true, scheme)
        }
        compare(NoteStates.notesLive("", null), true)
    }

    // A real shell on a folder of the test's own, shown and laid out.
    function makeShell() {
        const core = createTemporaryObject(coreComponent, tc)
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.notes.dir = TestFiles.newDir("notes")
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0 && shell.layoutSettled, 5000)
        return shell
    }

    // The real-window check's finding: in the shell, pointing at the top bar's app name picked the
    // note markers' layer, which lies over the whole window. The picker sees through Point and
    // note's own layers (the markers' layer, a note marker on the part, the picker's outline and
    // its label), so the part under them is picked; the markers still show and still hover.
    function test_pointing_in_the_shell_picks_the_part_under_its_own_layers() { // spec: QA-091, QA-092
        const shell = makeShell()
        const picker = LilShim.picker
        const title = shell.topBar.appName.children[0]
        compare(title.text, "Image studio")
        const inTopBar = path => path.length > 0 && path.indexOf("TopBar") >= 0
                                 && !path.some(step => /^(NoteMarkers|noteMarker|lilNotePicker)/.test(step))
        waitForRendering(shell.contentItem)

        // No note yet: only the markers' layer lies over the window.
        picker.start()
        mouseMove(title, title.width / 2, title.height / 2)
        verify(inTopBar(picker.hovered.labelPath), "hovered: " + JSON.stringify(picker.hovered.labelPath))
        compare(picker.hovered.visibleText, "Image studio")
        picker.stop()

        // A note on the app name: its marker lies on the part too.
        const id = shell.notes.capture(JSON.stringify([LilShim.describeItem(title)]),
                                       JSON.stringify(shell.noteContext()), "change")
        verify(shell.notes.save(id, "Say Image studio", "change", "small"), shell.notes.error)
        shell.notes.refresh()
        tryVerify(() => shell.noteMarkers.count === 1, 3000)
        waitForRendering(shell.contentItem)

        picker.start()
        mouseMove(title, title.width / 2, title.height / 2)
        verify(inTopBar(picker.hovered.labelPath), "hovered: " + JSON.stringify(picker.hovered.labelPath))
        // The outline's label lies over other parts: they are hovered, never the label.
        const kids = shell.contentItem.children
        let overlay = null
        for (let i = 0; i < kids.length; ++i) {
            if (kids[i].objectName === "lilNotePickerOverlay")
                overlay = kids[i]
        }
        verify(overlay !== null, "the outline shows")
        const label = overlay.children[0]
        const at = label.mapToItem(shell.contentItem, label.width / 2, label.height / 2)
        mouseMove(shell.contentItem, at.x, at.y)
        verify(picker.hovered.labelPath.length > 0
               && !picker.hovered.labelPath.some(step => /^lilNotePicker/.test(step)),
               "under the label: " + JSON.stringify(picker.hovered.labelPath))
        // A click on the app name picks the top bar's part.
        mouseMove(title, title.width / 2, title.height / 2)
        mouseClick(title, title.width / 2, title.height / 2, Qt.LeftButton, Qt.ShiftModifier)
        compare(picker.picks.length, 1)
        verify(inTopBar(picker.picks[0].labelPath), "picked: " + JSON.stringify(picker.picks[0].labelPath))
        compare(picker.picks[0].visibleText, "Image studio")
        picker.stop()
        picker.clear()

        // The marker still shows, and hovering it still shows its note.
        compare(shell.noteMarkers.count, 1)
        verify(shell.noteMarkers.repeater.itemAt(0).visible)
        mouseMove(title, title.width / 2, title.height / 2)
        tryVerify(() => shell.noteMarkers.tip.visible, 2000)
        verify(shell.noteMarkers.tip.text.indexOf("Say Image studio") >= 0, shell.noteMarkers.tip.text)
        // Gone before the next test's shell lays out its docks.
        shell.destroy()
        wait(100)
    }

    // L-11: a new pick while the box holds unsaved text saves that draft first, as closing
    // does; when it can't, the box keeps the text and says so, and no new draft is made.
    function test_a_new_pick_saves_the_draft_first() { // spec: QA-092
        const shell = makeShell()
        const box = shell.noteBox
        const pick = () => [LilShim.describeItem(shell.topBar.pointButton)]
        const a = shell.captureNote(pick())
        verify(a.startsWith("dn_"), shell.notes.error)
        box.textField.text = "Make it say Keep"
        const b = shell.captureNote(pick())
        verify(b.startsWith("dn_") && b !== a)
        compare(JSON.parse(shell.notes.noteJson(a)).note.text, "Make it say Keep", "saved first")
        compare(box.noteId, b)

        // B sent elsewhere meanwhile: its save is refused, so the pick waits.
        box.textField.text = "Make it bold"
        box.save()
        verify(shell.notes.send(b), shell.notes.error)
        box.textField.text = "Make it bold, and blue"
        shell.notes.refresh()
        const before = shell.notes.rowCount()
        compare(shell.captureNote(pick()), "", "no new draft")
        compare(shell.notes.rowCount(), before)
        compare(box.noteId, b)
        compare(box.textField.text, "Make it bold, and blue", "the text is kept")
        verify(box.message !== "")
        verify(box.closeWithoutSavingButton.visible)
        box.closeWithoutSaving()
        // Gone before the next test's shell lays out its docks.
        shell.destroy()
        wait(100)
    }

    // An M1 limit: a part in a floating dock window or the confirmation window gets its note box
    // centred in the main window, whose header names the window, and no note marker.
    function test_a_part_in_another_window_gets_the_box_centred_and_named() { // spec: QA-092
        const shell = makeShell()
        const dock = shell.docks.home
        const panel = dock.content
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell, 5000)
        tryVerify(() => panel.Window.window.visible && panel.width > 0, 5000)
        waitForRendering(panel)
        const id = shell.captureNote([LilShim.describeItem(panel)])
        verify(id.startsWith("dn_"), shell.notes.error)
        const box = shell.noteBox
        verify(box.visible)
        waitForRendering(shell.contentItem)
        compare(box.where, "In a floating window: Home")
        compare(findChild(box, "whereLabel").text, "In a floating window: Home")
        verify(findChild(box, "whereLabel").visible)
        verify(Math.abs(box.x - (shell.width - box.width) / 2) <= 1, "centred across: " + box.x)
        verify(Math.abs(box.y - (shell.height - box.height) / 2) <= 1, "centred down: " + box.y)
        box.textField.text = "Home needs a clearer first step."
        box.sendButton.clicked()
        compare(shell.noteMarkers.count, 0, "no note marker for a part in another window")

        // Docked again, a part of the main window: beside it, with no header.
        dock.isFloating = false
        tryVerify(() => !dock.isFloating && panel.Window.window === shell, 5000)
        box.close()
        shell.captureNote([LilShim.describeItem(shell.topBar.pointButton)])
        compare(box.where, "")
        verify(!findChild(box, "whereLabel").visible)

        // The window a chain names, from its outermost declarations.
        const chain = files => ({chain: files.map(f => ({file: f, qml_type: "Item", unmapped: false}))})
        compare(NoteStates.windowLabel(chain(["apps/lil-ui-kit/qml/controls/LButton.qml",
                                              "apps/lil-ui-kit/qml/shell/ConfirmWindow.qml"]),
                                        shell.noteWindowFile, Panels.all), "In the confirmation window")
        compare(NoteStates.windowLabel(chain(["apps/lil-ui-kit/qml/panels/jobs/JobsPanel.qml", ""]),
                                        shell.noteWindowFile, Panels.all), "In a floating window: Jobs")
        compare(NoteStates.windowLabel(chain(["apps/lil-ui-kit/qml/panels/jobs/JobsPanel.qml",
                                              shell.noteWindowFile]),
                                        shell.noteWindowFile, Panels.all), "")
        compare(NoteStates.windowLabel(chain([""]), shell.noteWindowFile, Panels.all), "In another window")
    }

    // Decision 1: a path outside the note's folder is refused by the bridge.
    function test_a_path_outside_the_note_folder_is_refused() { // spec: QA-096
        const t = make()
        const host = createTemporaryObject(panelHost, tc, {core: t.core, notes: t.notes})
        const id = sentNote(t, host, host.target, "Keep")
        verify(t.notes.fileUrl(id, "pick-1.png").startsWith("file:///"), t.notes.error)
        compare(t.notes.error, "")
        verify(TestFiles.write(t.dir + "/outside.png", "x"))
        for (const name of ["../outside.png", "..\\outside.png", t.dir + "/outside.png", "run/../../outside.png"]) {
            compare(t.notes.fileUrl(id, name), "", name)
            verify(t.notes.error.indexOf("isn't a file of note") >= 0, t.notes.error)
        }
    }

    function test_markers_follow_state_colours() { // spec: QA-092, QA-096
        const t = make()
        const host = createTemporaryObject(markerHost, tc)
        waitForRendering(host.contentItem)
        const proposed = sentNote(t, host, host.first, "Make it say Keep")
        const failed = sentNote(t, host, host.second, "Fix the gap")
        const draft = t.notes.capture(JSON.stringify([LilShim.describeItem(host.third)]),
                                      JSON.stringify(context(host)), "idea")
        verify(t.notes.save(draft, "Maybe a third", "idea", "big"))
        // Made in another panel layout: no marker here.
        sentNote(t, host, host.third, "Another layout", ["home", "jobs"])
        putState(t, proposed, "proposed")
        putState(t, failed, "failed")

        host.markers.notes = t.notes
        host.markers.layout = {visiblePanels: ["notes"], window: {w: host.width, h: host.height, scale: 1}}
        compare(host.markers.count, 3)
        const byNote = id => {
            for (let i = 0; i < host.markers.repeater.count; ++i) {
                const m = host.markers.repeater.itemAt(i)
                if (m.modelData.noteId === id)
                    return m
            }
            return null
        }
        const expect = [[proposed, host.first, Theme.warning], [failed, host.second, Theme.danger],
                        [draft, host.third, Theme.textMuted]]
        for (const [id, item, colour] of expect) {
            const m = byNote(id)
            verify(m !== null, id)
            compare([m.x, m.y, m.width, m.height], [item.x, item.y, item.width, item.height], "at the pointed part")
            compare(String(m.border.color), String(colour))
            compare(String(m.stateColour), String(NoteStates.colour(m.modelData.state, Theme)))
        }

        // A new state, a new colour.
        putState(t, proposed, "approved")
        tryVerify(() => byNote(proposed) && String(byNote(proposed).border.color) === String(Theme.ok), 2000)
        putState(t, failed, "rejected")
        tryVerify(() => byNote(failed) && String(byNote(failed).border.color) === String(Theme.danger), 2000)

        // Hovering shows the text and state; a click goes through to the app.
        mouseMove(host.contentItem, host.first.x + 10, host.first.y + 10)
        tryVerify(() => host.markers.tip.visible, 2000)
        compare(host.markers.tip.text, "Approved: Make it say Keep")
        mouseClick(host.contentItem, host.first.x + 10, host.first.y + 10)
        compare(host.clicks, 1, "the marker takes no click")
        mouseMove(host.contentItem, 600, 450)
        tryVerify(() => !host.markers.tip.visible, 2000)

        // The same layout: the same panels and scale, the window within 8 px each way, and the
        // pointed part inside it.
        const layout = (panels, w, h, scale) => ({visiblePanels: panels, window: {w: w, h: h, scale: scale}})
        const W = host.width, H = host.height
        host.markers.layout = layout(["notes"], W + 1, H, 1)
        compare(host.markers.count, 3, "a 1 px resize keeps the markers")
        host.markers.layout = layout(["notes"], W - 8, H + 8, 1)
        compare(host.markers.count, 3, "8 px each way keeps them")
        host.markers.layout = layout(["notes"], W + 50, H, 1)
        compare(host.markers.count, 0, "a 50 px resize hides them")
        host.markers.layout = layout(["notes"], W, H - 50, 1)
        compare(host.markers.count, 0)
        host.markers.layout = layout(["notes", "home"], W, H, 1)
        compare(host.markers.count, 0, "other panels: another layout")
        host.markers.layout = layout(["notes"], W, H, 1.5)
        compare(host.markers.count, 0, "another scale")
        host.markers.layout = layout(["notes"], W, H, 1)
        compare(host.markers.count, 3)
    }

    // P4e-R8: the bridge polls the notes' states only while the Point and note panel or a note
    // marker is on the screen.
    function test_polling_only_while_the_panel_or_a_marker_shows() { // spec: QA-092
        const shell = makeShell()
        verify(!shell.docks.notes.content.visible, "the panel is a tab behind the Inspector")
        compare(shell.noteMarkers.count, 0)
        compare(shell.notes.polling, false, "neither the panel nor a marker: no polling")

        // A note of this layout: its marker shows, and the states are polled.
        const id = shell.notes.capture(JSON.stringify([LilShim.describeItem(shell.topBar.pointButton)]),
                                       JSON.stringify(shell.noteContext()), "change")
        verify(shell.notes.save(id, "Keep", "change", "small"), shell.notes.error)
        shell.notes.refresh()
        tryVerify(() => shell.noteMarkers.count === 1, 3000)
        compare(shell.notes.polling, true, "a marker shows")

        // No marker: the panel in front polls; closed, nothing does.
        shell.notes.dir = TestFiles.newDir("empty")
        tryVerify(() => shell.noteMarkers.count === 0, 3000)
        compare(shell.notes.polling, false, "no marker, the panel behind")
        shell.showPanel("notes")
        tryVerify(() => shell.docks.notes.content.visible, 5000)
        compare(shell.notes.polling, true, "the panel shows")
        shell.docks.notes.forceClose()
        tryVerify(() => !shell.docks.notes.isOpen, 5000)
        compare(shell.notes.polling, false, "the panel closed")
    }

    // The buttons' mirror of lil-notes' APP_MOVES (NoteStates.appMoves) is the bridge's table,
    // move for move, for every state and size; and each button follows it.
    function test_the_buttons_mirror_the_owner_s_moves() { // spec: QA-092, QA-096
        const t = make()
        const states = Object.keys(NoteStates.words)
        compare(states.length, 16, "every state")
        for (const size of ["small", "big"]) {
            for (const from of states) {
                for (const to of states)
                    compare(NoteStates.appMayMove(size, from, to), t.notes.appMayMove(size, from, to),
                            size + " " + from + " -> " + to)
            }
        }
        const expect = {
            makeBig: ["proposed", "failed", "refused", "interrupted"],
            approve: ["proposed"],
            reject: ["proposed"],
            resendMasked: ["refused"],
            runChecks: ["proposed"]
        }
        for (const action in expect) {
            for (const state of states) {
                compare(NoteStates.offers(action, "small", state), expect[action].indexOf(state) >= 0,
                        action + " for a small " + state + " note")
                compare(NoteStates.offers(action, "big", state), false, action + " for a big " + state + " note")
            }
        }
    }

    // The rule itself (NoteStates.sameLayout and NoteStates.fitsIn), at its edges.
    function test_the_layout_match_allows_8_px() { // spec: QA-092
        const ctx = {visible_panels: ["home", "notes"], window: {w: 1000, h: 700, scale: 1.25}}
        const now = (w, h) => ({visiblePanels: ["home", "notes"], window: {w: w, h: h, scale: 1.25}})
        verify(NoteStates.sameLayout(ctx, now(1000, 700)))
        verify(NoteStates.sameLayout(ctx, now(1008, 692)))
        verify(!NoteStates.sameLayout(ctx, now(1009, 700)))
        verify(!NoteStates.sameLayout(ctx, now(1000, 691)))
        verify(!NoteStates.sameLayout(ctx, {visiblePanels: ["notes", "home"], window: {w: 1000, h: 700, scale: 1.25}}))
        verify(!NoteStates.sameLayout(ctx, {visiblePanels: ["home", "notes"], window: {w: 1000, h: 700, scale: 1}}))
        verify(NoteStates.fitsIn({x: 990, y: 0, width: 10, height: 10}, {w: 1000, h: 700}))
        verify(!NoteStates.fitsIn({x: 991, y: 0, width: 10, height: 10}, {w: 1000, h: 700}))
        verify(!NoteStates.fitsIn({x: -1, y: 0, width: 10, height: 10}, {w: 1000, h: 700}))
    }
}
