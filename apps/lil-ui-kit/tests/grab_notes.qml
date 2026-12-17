// grab_notes: Point and note's note box, panel and note markers offscreen, in the shell at the
// 1280 x 800 offscreen screen, saved as <grab dir>/notes-<state>.png (LIL_GRAB_DIR, else CMake's
// build/<preset>/grabs) for the owner's look: the note box beside a pointed part; the Point and
// note panel on a proposed note before its checks (its diff, "Run checks" and its line) and after
// them (its before and after, its actions and "Try this build"'s line), a
// running one (its progress) and a refused one (its reason and the masked resend); and the note
// markers on the shell, one hovered. The notes live in a folder of the test's own; the run's
// files are written as the runner writes them. Each grab must have the window's size and not be
// one flat colour.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    name: "GrabNotes"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: fakeComponent
        FakeCore {
            project: "sketchbook"
            sourceCommit: "0123456789abcdef0123456789abcdef01234567"
            planBranch: "plan-4e"
            sourceStamped: true
        }
    }

    Component {
        id: shellComponent
        ShellWindow {}
    }

    // Two small pictures for a run's before and after.
    Component {
        id: swatchHost
        Window {
            width: 360
            height: 120
            visible: true
            color: "#1f2229"
            property alias before: before
            property alias after: after
            Rectangle {
                id: before; width: 360; height: 120; color: "#2a2e37"
                Rectangle { x: 24; y: 40; width: 120; height: 36; radius: 4; color: "#7aa2f7" }
                Text { x: 40; y: 48; text: "Save"; color: "#16181d"; font.pixelSize: 16 }
            }
            Rectangle {
                id: after; width: 360; height: 120; color: "#2a2e37"; visible: false
                Rectangle { x: 24; y: 40; width: 120; height: 36; radius: 4; color: "#9ece6a" }
                Text { x: 40; y: 48; text: "Keep"; color: "#16181d"; font.pixelSize: 16; font.bold: true }
            }
        }
    }

    function distinctColours(img) {
        const seen = {}
        let n = 0
        for (let gy = 0; gy < 32; ++gy) {
            for (let gx = 0; gx < 32; ++gx) {
                const key = String(img.pixel(Math.floor((gx + 0.5) * img.width / 32),
                                             Math.floor((gy + 0.5) * img.height / 32)))
                if (!seen[key]) {
                    seen[key] = true
                    ++n
                }
            }
        }
        return n
    }

    function save(win, state) {
        wait(300)
        const img = grabImage(win.contentItem)
        const dpr = win.devicePixelRatio
        compare(img.width, Math.round(win.width * dpr))
        compare(img.height, Math.round(win.height * dpr))
        verify(distinctColours(img) >= 4, "not one flat colour")
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/notes-" + state + ".png")
        verify(TestFiles.list(dir).indexOf("notes-" + state + ".png") >= 0)
    }

    function png(item, path) {
        let saved = false
        item.grabToImage(r => { saved = r.saveToFile(path) })
        tryVerify(() => saved, 2000, path)
    }

    // `coreProps` set on the core (a `sourceCommit` the notes are built on), `repo` the notes
    // bridge's checkout.
    function makeShell(coreProps, repo) {
        const core = fakeComponent.createObject(tc, coreProps || {})
        const shell = createTemporaryObject(shellComponent, tc, {core: core})
        shell.notes.dir = TestFiles.newDir("notes")
        shell.notes.repo = repo || ""
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0 && shell.layoutSettled, 5000)
        wait(50)
        return shell
    }

    // A git repository of the test's own with a base commit, and the note's change committed on
    // it as the runner commits one: {repo, base, commit}.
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

    // A sent note pointing at `item`, in the shell's current layout.
    function sentNote(shell, item, text) {
        const id = shell.notes.capture(JSON.stringify([LilShim.describeItem(item)]),
                                       JSON.stringify(shell.noteContext()), "change")
        verify(shell.notes.save(id, text, "change", "small"), shell.notes.error)
        verify(shell.notes.send(id), shell.notes.error)
        return id
    }

    function putState(shell, id, state, extra) {
        const path = shell.notes.dir + "/" + id + "/state.json"
        const record = Object.assign(JSON.parse(TestFiles.read(path)), {state: state, by: "worker"}, extra || {})
        verify(TestFiles.write(path, JSON.stringify(record)))
        shell.notes.refresh()
    }

    // What "Run checks" leaves (P4e-R13): the before and after, and checks.json.
    function writeChecks(shell, id) {
        const run = shell.notes.dir + "/" + id + "/run"
        const swatch = createTemporaryObject(swatchHost, tc)
        waitForRendering(swatch.contentItem)
        png(swatch.before, run + "/before-1.png")
        swatch.after.visible = true
        waitForRendering(swatch.contentItem)
        png(swatch.after, run + "/after-1.png")
        const checks = {schema: 1, state: "passed", suites: ["tst_top_bar"],
                        files: [{path: "apps/lil-ui-kit/qml/shell/TopBar.qml", grabs: ["grab_top_bar"]}],
                        pictures: [{n: 1, grab: "grab_top_bar", name: "top-bar.png"}]}
        verify(TestFiles.write(run + "/checks.json", JSON.stringify(checks)))
        shell.notes.refresh()
    }

    function writeRun(shell, id) {
        const run = shell.notes.dir + "/" + id + "/run"
        verify(TestFiles.mkpath(run))
        const report = {schema: 1, id: id, state: "proposed",
                        model_report: {outcome: "changed", summary: "The save button now says Keep, in bold.",
                                       suites: ["tst_top_bar"]},
                        diff: {files: [{path: "apps/lil-ui-kit/qml/shell/TopBar.qml", added: 2, deleted: 1}],
                               counted_files: 1, counted_lines: 3}}
        verify(TestFiles.write(run + "/report.json", JSON.stringify(report)))
        const lines = [
            {type: "assistant", message: {content: [{type: "tool_use", name: "Grep", input: {pattern: "pointButton"}}]}},
            {type: "assistant", message: {content: [{type: "tool_use", name: "Read",
                input: {file_path: "C:\\Users\\Fake\\src\\lilith-notes-runner\\apps\\lil-ui-kit\\qml\\shell\\TopBar.qml"}}]}},
            {type: "assistant", message: {content: [{type: "tool_use", name: "Edit",
                input: {file_path: "C:\\Users\\Fake\\src\\lilith-notes-runner\\apps\\lil-ui-kit\\qml\\shell\\TopBar.qml"}}]}},
            {type: "assistant", message: {content: [{type: "tool_use", name: "Read",
                input: {file_path: "apps/lil-ui-kit/tests/tst_top_bar.qml"}}]}}
        ]
        verify(TestFiles.write(run + "/log.jsonl", lines.map(l => JSON.stringify(l)).join("\n") + "\n"))
    }

    function showNote(shell, id) {
        shell.showPanel("notes")
        const panel = shell.docks.notes.content
        tryVerify(() => panel.visible && panel.width > 0, 5000)
        panel.selectedId = id
        wait(100)
        return panel
    }

    function test_grab_note_box() { // spec: QA-092
        const shell = makeShell()
        const id = shell.captureNote([LilShim.describeItem(shell.topBar.pointButton)])
        verify(id.startsWith("dn_"), shell.notes.error)
        verify(shell.noteBox.visible)
        shell.noteBox.textField.text = "Make this button say \"Point at it\" and put it before the GPU meter."
        save(shell, "box")
        shell.noteBox.sendButton.clicked()
        verify(shell.noteBox.sent)
        save(shell, "box-sent")
        shell.destroy()
        wait(100)
    }

    function test_grab_notes_panel() { // spec: QA-096
        // The proposed note's change, read from git as the panel reads it.
        const bar = text => ["Rectangle {", "    LButton {", "        id: saveButton", text,
                             "        onClicked: root.save()", "    }", "}", ""].join("\n")
        const change = repoWithChange({"apps/lil-ui-kit/qml/shell/TopBar.qml": bar("        text: \"Save\"")},
                                      {"apps/lil-ui-kit/qml/shell/TopBar.qml":
                                           bar("        text: \"Keep\"\n        font.bold: true")})
        const shell = makeShell({sourceCommit: change.base}, change.repo)
        const running = sentNote(shell, shell.topBar.pointButton, "The Point and note button should sit nearer the jobs.")
        const refused = sentNote(shell, shell.topBar.pointButton, "Make the label bold.")
        const proposed = sentNote(shell, shell.topBar.pointButton, "Make the save button say Keep.")
        writeRun(shell, proposed)
        writeRun(shell, running)
        putState(shell, proposed, "proposed")
        // The runner's build of the proposed note (Task 10's build.json), so it can be tried.
        const dir = shell.notes.dir
        verify(TestFiles.mkpath(dir + "/runner"))
        verify(TestFiles.write(dir + "/" + proposed + "/commit.json", JSON.stringify({commit: change.commit})))
        verify(TestFiles.write(dir + "/runner/build.json",
                               JSON.stringify({note: proposed, commit: change.commit, built: 1800000000})))
        putState(shell, running, "running")
        putState(shell, refused, "refused",
                 {detail: "The model refused this note: it wouldn't work on one of the pictures it was sent."})

        let panel = showNote(shell, proposed)
        // Read first: the diff and "Run checks", no pictures yet.
        verify(panel.diffView.visible && panel.runChecksButton.visible)
        verify(panel.diffView.text.indexOf("+        text: \"Keep\"") >= 0, panel.diffView.text)
        compare(panel.checksLine.text, "Checks not run yet. Read the change, then run them.")
        save(shell, "panel-proposed-unread")
        writeChecks(shell, proposed)
        tryCompare(panel.checksLine, "text", "Checks passed", 3000)
        tryVerify(() => panel.beforeAfter.pairs.count === 1 && panel.beforeAfter.pairs.itemAt(0).afterImageItem
                        && panel.beforeAfter.pairs.itemAt(0).afterImageItem.status === Image.Ready, 3000)
        verify(panel.tryButton.visible, "the runner's build is this note's")
        verify(findChild(panel, "tryWords").visible)
        save(shell, "panel-proposed")
        panel = showNote(shell, running)
        tryVerify(() => panel.progressLines.length === 4, 3000)
        save(shell, "panel-running")
        panel = showNote(shell, refused)
        verify(panel.resendButton.visible)
        save(shell, "panel-refused")
        shell.destroy()
        wait(100)
    }

    function test_grab_note_markers() { // spec: QA-092
        const shell = makeShell()
        const a = sentNote(shell, shell.topBar.pointButton, "Make this button say Point at it.")
        const b = sentNote(shell, shell.docks.home.content, "Home needs a clearer first step.")
        putState(shell, a, "proposed")
        putState(shell, b, "failed")
        // Both parts are in this window: its own file is their outermost declaration.
        tryVerify(() => shell.noteMarkers.count === 2, 3000, "a marker on each pointed part")
        verify(shell.notes.polling, "polling while a marker shows")
        const m = shell.noteMarkers.markers.find(x => x.noteId === a)
        mouseMove(shell.contentItem, m.x + m.width / 2, m.y + m.height / 2)
        tryVerify(() => shell.noteMarkers.tip.visible, 2000)
        save(shell, "markers")
        shell.destroy()
        wait(100)
    }
}
