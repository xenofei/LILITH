// grab_open_note: the shell after an open request (Task 20; APP-019, SP-08, P4c-R26), offscreen,
// for the reviewer: a sealed version opened through an old name (<grab dir>/open-note-sealed.png:
// "Version 1.0.0, read-only.", "Opened through its old name …") and a hash mismatch
// (open-note-hash-mismatch.png: "This file changed since the link was made."), each with the asset
// selected in the Asset browser and shown in the Inspector. The answers are the core's own shapes.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "GrabOpenNote"
    when: windowShown
    width: 200
    height: 100

    readonly property string wsId: "0123456789abcdef"
    readonly property string sealed: "lil://" + wsId + "/sketchbook/chr_paper_crane@1.0.0#sha256=" + "c".repeat(64)

    FakeCore {
        id: fake
        project: "sketchbook"
    }

    QtObject {
        id: fakeShim
        function activate(window, takeFocus) {}
    }

    Component {
        id: shellComponent
        ShellWindow {
            core: fake
            shim: fakeShim
        }
    }

    property var answered: ({})

    function init() {
        wait(100)
        answered = {}
        fake.calls = []
        fake.cancelled = []
        fake.project = "sketchbook"
        fake.applyState({connection: "ready", workspace: {id: wsId, path: "D:/art/harbor"}})
    }

    // The browser's list, the Inspector's detail and a second `ref.resolve`, as the core would
    // answer them.
    function answerPanels() {
        const all = [Shapes.assetSummary("sketchbook", "chr_paper_crane", {status: "approved", approved_version: "1.0.0",
                                                                         version: "1.0.0"}),
                     Shapes.assetSummary("sketchbook", "prop_signal_lamp")]
        for (const c of fake.calls) {
            if (answered[c.id] || fake.cancelled.indexOf(c.id) >= 0)
                continue
            if (c.name === "assets.query") {
                answered[c.id] = true
                fake.respond(c.id, fake.assetsQueryAnswer(c.args, all))
            } else if (c.name === "ref.resolve") {
                // A hash mismatch's name, resolved once more without the hash.
                answered[c.id] = true
                fake.respond(c.id, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", []))
            } else if (c.name === "asset.get") {
                answered[c.id] = true
                fake.respond(c.id, Shapes.tool(Shapes.assetGetResult(c.args.project, c.args.asset_id)))
            }
        }
    }

    function grab(outcome, name) {
        const shell = createTemporaryObject(shellComponent, tc)
        shell.visible = true
        tryVerify(() => shell.layoutSettled && shell.docks.home.content.onScreen, 5000, "laid out")
        shell.handleLaunchJson(JSON.stringify({kind: "lilref", target: sealed, title: "Paper crane", intent: "open",
                                               focus: true, activate: true}))
        let resolve = null
        tryVerify(() => (resolve = fake.calls.find(c => c.name === "ref.resolve")) !== undefined, 2000)
        answered[resolve.id] = true
        fake.respond(resolve.id, outcome)
        const browser = shell.docks.browser.content
        tryVerify(() => {
            answerPanels()
            return browser.grid.currentRef === "lil://" + wsId + "/sketchbook/chr_paper_crane"
        }, 5000, "the browser selects it")
        tryVerify(() => {
            answerPanels()
            return shell.docks.inspector.content.assetRef !== "" && shell.docks.inspector.content.detail.loaded
        }, 5000, "the Inspector shows it")
        verify(shell.docks.inspector.content.opened !== null, "with the note")
        wait(300)
        answerPanels()
        const img = grabImage(shell.contentItem)
        compare(img.width, Math.round(shell.width * shell.devicePixelRatio))
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/" + name)
        verify(TestFiles.list(dir).indexOf(name) >= 0, "saved in " + dir)
        shell.destroy()
    }

    function test_grab_open_note_sealed_redirected() { // spec: APP-019, P4c-R26
        grab(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", ["sketchbook/old_crane"], true),
             "open-note-sealed.png")
    }

    function test_grab_open_note_hash_mismatch() { // spec: SP-08
        grab(Shapes.hashMismatch(sealed, "sketchbook/chr_paper_crane", "1.0.0"), "open-note-hash-mismatch.png")
    }
}
