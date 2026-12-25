// Open routing (Task 20; APP-014, APP-019, APP-020, APP-065, SP-08, P4c-R26): every open request
// (a launch's target, raw ref or `.lilref`, and an agent's `open_requests:image` event) goes through
// ShellWindow.openTarget: the core resolves it (`ref.resolve`, answered here in the core's own
// shapes, CoreShapes.js), the Asset browser selects the asset and the Inspector shows the note of
// how it was opened (OpenNote). A refused link still shows in Home's Opened card. One request at a
// time, the newest winning; the focus rules of a launch and of an agent's request; untrusted text
// shown as plain text with no token; and the accessibility walk over the Inspector with the note.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "OpenRouting"
    when: windowShown
    width: 200
    height: 100

    readonly property string wsId: "0123456789abcdef"
    readonly property string key: "lil://" + wsId + "/sketchbook/chr_paper_crane"
    readonly property string sealed: key + "@1.0.0#sha256=" + "c".repeat(64)
    readonly property string root: "D:/art/harbor/"

    FakeCore {
        id: fake
        project: "sketchbook"
    }

    // LilShim's activate as a record.
    QtObject {
        id: fakeShim
        property var activations: []
        function activate(window, takeFocus) {
            activations = activations.concat([{window: window, takeFocus: takeFocus}])
        }
    }

    Component {
        id: shellComponent
        ShellWindow {
            core: fake
            shim: fakeShim
        }
    }

    // A paste target, to read the clipboard back.
    TextEdit {
        id: pasteTarget
        visible: false
    }

    A11yWalk { id: walk }

    property var answered: ({})

    // The shell of the test before deletes its docks later (KDDockWidgets' names are
    // process-wide): let that run first.
    function init() {
        wait(100)
        fakeShim.activations = []
        answered = {}
        // The calls of the tests before (their shells' calls are left open in the fake).
        fake.calls = []
        fake.cancelled = []
        fake.project = "sketchbook"
        fake.applyState({connection: "ready", coreInstance: "c_0000000000000001", workspace: {id: wsId, path: "D:/art/harbor"}})
    }

    function makeShell() {
        const shell = createTemporaryObject(shellComponent, tc)
        verify(shell, "ShellWindow created")
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.onScreen && shell.layoutSettled,
                  5000, "the docks are laid out")
        return shell
    }

    function launch(shell, fields) {
        shell.handleLaunchJson(JSON.stringify(Object.assign({intent: "open", focus: true, activate: true},
                                                            fields)))
    }

    function inspector(shell) {
        return shell.docks.inspector.content
    }

    function browser(shell) {
        return shell.docks.browser.content
    }

    function noteOf(shell) {
        return find(inspector(shell), "openNote")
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

    // The `ref.resolve` calls not answered (nor cancelled) yet.
    function resolves() {
        return fake.calls.filter(c => c.name === "ref.resolve" && !answered[c.id] && fake.cancelled.indexOf(c.id) < 0)
    }

    function allResolves() {
        return fake.calls.filter(c => c.name === "ref.resolve")
    }

    // The one open `ref.resolve`, answered with `outcome`; its args.
    function answerResolve(outcome) {
        let open = []
        tryVerify(() => (open = resolves()).length === 1, 2000, "one ref.resolve is out")
        answered[open[0].id] = true
        verify(fake.respond(open[0].id, outcome), "answered")
        return open[0].args
    }

    function answerQueries(all) {
        for (const c of fake.calls) {
            if (c.name === "assets.query" && !answered[c.id] && fake.cancelled.indexOf(c.id) < 0) {
                answered[c.id] = true
                fake.respond(c.id, fake.assetsQueryAnswer(c.args, all))
            }
        }
    }

    // Opens `target` (a launch of `kind`) and answers its `ref.resolve` with `outcome`: the args.
    function openWith(shell, kind, target, outcome, over) {
        launch(shell, Object.assign({kind: kind, target: target}, over || {}))
        return answerResolve(outcome)
    }

    function focusHome(shell) {
        shell.requestActivate()
        tryVerify(() => shell.active, 2000, "the window is active")
        shell.docks.home.focusPanel()
        tryVerify(() => shell.activeFocusItem !== null, 2000, "Home has the focus")
        return shell.activeFocusItem
    }

    // ---- each kind, and its source ---------------------------------------------------------------

    function test_resolved_sealed() { // spec: APP-019, P4c-R26
        const shell = makeShell()
        const args = openWith(shell, "ref", sealed, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(args, {ref: sealed}, "a ref goes as {ref}")
        const n = inspector(shell).opened
        compare(n.state, "shown")
        compare(n.kind, "sealed")
        compare(n.version, "1.0.0")
        compare(n.key, key)
        compare(n.readOnly, true)
        compare(noteOf(shell).outcomeText, "Version 1.0.0, read-only.")
        compare(noteOf(shell).heading, "Opened")
        compare(shell.openOutcome, "sealed", "the log line names the kind only")
        // The browser selects it, the Inspector shows it; both visible, the keyboard in the grid.
        compare(inspector(shell).keyOf(browser(shell).selection.active), key)
        tryVerify(() => shell.docks.browser.content.visible && shell.docks.inspector.content.visible, 2000,
                  "the browser and the Inspector are both visible")
        tryVerify(() => browser(shell).grid.activeFocus, 2000, "the keyboard is in the browser's grid")
        const all = [Shapes.assetSummary("sketchbook", "chr_paper_crane"), Shapes.assetSummary("sketchbook", "prop_signal_lamp")]
        tryVerify(() => {
            answerQueries(all)
            return browser(shell).grid.currentRef === key
        }, 3000, "the grid selects it once the list is in")
        verify(inspector(shell).opened !== null, "the note stays with its asset")
        compare(fakeShim.activations.length, 1)
        compare(fakeShim.activations[0].takeFocus, true)
    }

    function test_resolved_sealed_from_a_path() { // spec: APP-019, P4c-R26
        const shell = makeShell()
        const path = root + "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png"
        const args = openWith(shell, "target", path,
                              Shapes.resolvedSealedPath(wsId, "sketchbook", "chr_paper_crane", "1.0.0", "crane_b.png"))
        compare(args, {path: path}, "a path goes as {path}")
        compare(noteOf(shell).outcomeText, "Version 1.0.0, read-only. File: crane_b.png.")
        compare(inspector(shell).keyOf(browser(shell).selection.active), key)
    }

    function test_resolved_candidate() { // spec: APP-019
        const shell = makeShell()
        const path = root + "projects/sketchbook/assets/chr_paper_crane/candidates/r_0123456789abcdef/take_02.png"
        openWith(shell, "target", path,
                 Shapes.resolvedCandidate(wsId, "sketchbook", "chr_paper_crane", "r_0123456789abcdef", "take_02.png"))
        const n = inspector(shell).opened
        compare(n.kind, "candidate")
        compare(n.key, key)
        compare(noteOf(shell).outcomeText, "A take's file: take_02.png.")
        compare(browser(shell).selection.active, key + "@candidate/r_0123456789abcdef/take_02.png")
    }

    function test_resolved_asset() { // spec: APP-019
        const shell = makeShell()
        openWith(shell, "target", root + "projects/sketchbook/assets/chr_paper_crane",
                 Shapes.resolvedAsset("sketchbook", "chr_paper_crane"))
        compare(inspector(shell).opened.kind, "asset")
        compare(noteOf(shell).outcomeText, "", "nothing more")
        compare(browser(shell).selection.active, key, "the ref made from the workspace, project and asset")
        compare(shell.openOutcome, "asset")
    }

    function test_resolved_inbox() { // spec: APP-019
        const shell = makeShell()
        const before = browser(shell).selection.active
        openWith(shell, "target", root + "inbox/2026-12/a.png", Shapes.resolvedInbox("inbox/2026-12/a.png"))
        const note = noteOf(shell)
        compare(note.outcomeText, "This file is in the Inbox.")
        verify(note.inboxButton.visible, "Show the Inbox")
        compare(note.inboxButton.text, "Show the Inbox")
        verify(!note.copyButton.visible && !note.restoreButton.visible)
        compare(browser(shell).selection.active, before, "no asset is shown")
        note.inboxButton.clicked()
        tryVerify(() => browser(shell).source === "inbox", 2000, "the browser is on its Inbox")
        tryVerify(() => browser(shell).visible, 2000, "and shown")
    }

    function test_resolved_outside() { // spec: APP-019
        const shell = makeShell()
        openWith(shell, "target", "C:\\art\\loose\\crane.png", Shapes.resolvedOutside())
        compare(noteOf(shell).outcomeText, "This file isn't in the workspace.")
        compare(noteOf(shell).shownTarget, "C:\\art\\loose\\crane.png", "with the path")
        compare(shell.openOutcome, "outside")
    }

    // ---- the brief's named tests ---------------------------------------------------------------

    function test_sealed_reads_read_only() { // spec: P4c-R26
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        verify(noteOf(shell).outcomeText.indexOf("read-only") >= 0, noteOf(shell).outcomeText)
        compare(inspector(shell).opened.readOnly, true)
        // A take isn't sealed: nothing says read-only.
        openWith(shell, "target", root + "projects/sketchbook/assets/chr_paper_crane/candidates/r_0123456789abcdef/t.png",
                 Shapes.resolvedCandidate(wsId, "sketchbook", "chr_paper_crane", "r_0123456789abcdef", "t.png"))
        compare(noteOf(shell).outcomeText.indexOf("read-only"), -1)
    }

    function test_redirect_says_where_from() { // spec: APP-019
        const shell = makeShell()
        const asked = "lil://" + wsId + "/sketchbook/old_crane@1.0.0"
        openWith(shell, "ref", asked,
                 Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", ["sketchbook/old_crane", "sketchbook/crane_mid"]))
        compare(noteOf(shell).redirectText, "Opened through its old name sketchbook/old_crane.")
        compare(find(noteOf(shell), "openNoteRedirect").visible, true)
        compare(inspector(shell).keyOf(browser(shell).selection.active), key, "the end name is shown")
        // No redirect, no line.
        openWith(shell, "ref", sealed, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(noteOf(shell).redirectText, "")
        compare(find(noteOf(shell), "openNoteRedirect").visible, false)
    }

    function test_hash_mismatch_text() { // spec: SP-08
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.hashMismatch(sealed, "sketchbook/chr_paper_crane", "1.0.0"))
        // Its name is resolved once more, without the hash.
        compare(answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [])),
                {ref: key + "@1.0.0"})
        const note = noteOf(shell)
        compare(note.outcomeText, "This file changed since the link was made.")
        verify(note.warns, "in the warning colour")
        compare(String(find(note, "openNoteText").color), String(Theme.warning))
        compare(note.redirectText, "")
        compare(inspector(shell).keyOf(browser(shell).selection.active), key, "the asset is still shown")
        compare(inspector(shell).opened.key, key)
        compare(shell.openOutcome, "ref.hash_mismatch")
        wait(100)
        compare(allResolves().length, 2, "two calls, never a third")
    }

    function test_a_hash_mismatch_after_a_redirect_shows_the_end_name() { // spec: SP-08, APP-019
        const shell = makeShell()
        const old = "lil://" + wsId + "/sketchbook/old_crane@1.0.0#sha256=" + "c".repeat(64)
        // The refusal names the asset as asked (resolve.rs: data.ref is the ref given).
        openWith(shell, "ref", old, Shapes.hashMismatch(old, "sketchbook/chr_paper_crane", "1.0.0", ["sketchbook/old_crane"]))
        compare(answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", ["sketchbook/old_crane"])),
                {ref: "lil://" + wsId + "/sketchbook/old_crane@1.0.0"})
        const note = noteOf(shell)
        compare(note.outcomeText, "This file changed since the link was made.")
        compare(note.redirectText, "Opened through its old name sketchbook/old_crane.")
        compare(inspector(shell).keyOf(browser(shell).selection.active), key, "the end name is shown")
        compare(inspector(shell).opened.key, key)
        // A refusal of the second call: the note alone.
        const before = browser(shell).selection.active
        openWith(shell, "ref", old, Shapes.hashMismatch(old, "sketchbook/chr_paper_crane", "1.0.0", ["sketchbook/old_crane"]))
        answerResolve(Shapes.assetUnknownName("sketchbook", "old_crane"))
        compare(noteOf(shell).outcomeText, "This file changed since the link was made.")
        compare(inspector(shell).opened.key, undefined, "no asset")
        compare(browser(shell).selection.active, before, "nothing more is shown")
        compare(shell.openOutcome, "ref.hash_mismatch")
        wait(100)
        compare(allResolves().length, 4, "two calls each")
    }

    function test_trashed_offers_the_trash_entry() { // spec: APP-019
        const shell = makeShell()
        const before = browser(shell).selection.active
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"))
        const note = noteOf(shell)
        compare(note.outcomeText, "This asset is in the trash.")
        verify(note.restoreButton.visible && note.restoreButton.enabled, "Restore from trash")
        compare(note.restoreButton.text, "Restore from trash")
        verify(note.restoreButton.requiresCore, "it needs the core")
        compare(browser(shell).selection.active, before, "nothing is shown")
        compare(inspector(shell).opened.entryId, "te_0123456789abcdef")
        // A refusal shows the core's words in the note.
        note.restoreButton.clicked()
        let restore = fake.calls.filter(c => c.name === "trash.restore")
        compare(restore.length, 1)
        compare(restore[0].args, {entry_id: "te_0123456789abcdef"})
        fake.respond(restore[0].id, Shapes.refusal("trash.restore_conflict", "Something is already at projects/sketchbook/assets/chr_paper_crane."))
        compare(note.restoreError, "Something is already at projects/sketchbook/assets/chr_paper_crane.")
        compare(resolves().length, 0, "nothing more is asked")
        // Success sends the same request once more.
        note.restoreButton.clicked()
        restore = fake.calls.filter(c => c.name === "trash.restore")
        compare(restore.length, 2)
        fake.respond(restore[1].id, Shapes.restored("projects/sketchbook/assets/chr_paper_crane"))
        const args = answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(args, {ref: sealed})
        compare(noteOf(shell).outcomeText, "Version 1.0.0, read-only.")
        compare(allResolves().length, 2, "sent twice in all: once, and once after the restore")
        // With no core the button is off.
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"))
        fake.applyState({connection: "reconnecting"})
        verify(!note.restoreButton.enabled, "off without the core")
    }

    // PDF-R23: "Restore from trash" is off while its restore is out, so a second click sends
    // nothing; after the slow-call wait the note says so, and "Hide" hides that line only. The
    // restore's late answer is taken as any other: a refusal (the core never replaces what is at
    // the asset's place now) is said in the note, a success opens the asset again.
    function test_a_slow_restore_from_the_note() { // spec: APP-019, APP-034
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"))
        const note = noteOf(shell)
        note.slowWaitMs = 2000
        note.restoreButton.clicked()
        // Before anything runs the event loop: the timer can't have fired.
        verify(!note.slowLine.visible, "no line before the slow-call wait")
        let restore = fake.calls.filter(c => c.name === "trash.restore")
        compare(restore.length, 1)
        verify(!note.restoreButton.enabled, "off while it is out")
        note.restore()
        compare(fake.calls.filter(c => c.name === "trash.restore").length, 1, "a second click sends nothing")
        tryVerify(() => note.slowLine.visible, 5000)
        compare(note.slowLine.text, "This is taking longer than usual.")
        compare(note.slowLine.button.text, "Hide")
        note.slowLine.button.clicked()
        verify(!note.slowLine.visible, "hidden")
        verify(!note.restoreButton.enabled, "the restore is still out")
        compare(fake.cancelled.indexOf(restore[0].id), -1, "and goes on")
        // Something was put at the asset's place meanwhile: the late refusal is said.
        fake.respond(restore[0].id, Shapes.refusal("trash.restore_conflict", "Something is already at projects/sketchbook/assets/chr_paper_crane."))
        compare(note.restoreError, "Something is already at projects/sketchbook/assets/chr_paper_crane.")
        verify(note.restoreButton.enabled)
        // A late success opens the asset again.
        note.restoreButton.clicked()
        tryVerify(() => note.slowLine.visible, 5000)
        restore = fake.calls.filter(c => c.name === "trash.restore")
        fake.respond(restore[1].id, Shapes.restored("projects/sketchbook/assets/chr_paper_crane"))
        verify(!note.slowLine.visible)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(noteOf(shell).outcomeText, "Version 1.0.0, read-only.")
    }

    // PDF-R23: a restore from the note whose connection was lost says the
    // asset may or may not be back. The same core may still be at it: the line stays. Once the core
    // has restarted (the restore ended with it), the note's link is opened again, which shows what
    // it came to: still in the trash, or back.
    function test_a_restore_that_lost_its_connection_is_read_back_after_a_restart() { // spec: APP-019, APP-034
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"))
        const lost = "The connection was lost before the answer came, so the asset may or may not be back. "
                     + "Opening it again will show it."
        const loseOne = instance => {
            const note = noteOf(shell)
            note.restoreButton.clicked()
            const restore = fake.calls.filter(c => c.name === "trash.restore")
            fake.applyState({connection: "reconnecting"})
            fake.respond(restore[restore.length - 1].id, {status: "error", error: Shapes.unreachable("closed")})
            compare(note.restoreError, lost)
            const before = allResolves().length
            fake.applyState({connection: "ready"})
            compare(allResolves().length, before, "not opened again while the same core may still be at it")
            compare(note.restoreError, lost)
            fake.applyState({connection: "reconnecting"})
            fake.applyState({connection: "ready", coreInstance: instance})
            tryVerify(() => allResolves().length === before + 1, 2000, "opened again once the core restarted")
        }
        // It didn't land.
        loseOne("c_0000000000000002")
        answerResolve(Shapes.assetTrashed("te_0123456789abcdef"))
        tryCompare(noteOf(shell), "outcomeText", "This asset is in the trash.")
        compare(noteOf(shell).restoreError, "")
        // It landed.
        loseOne("c_0000000000000003")
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        tryCompare(noteOf(shell), "outcomeText", "Version 1.0.0, read-only.")
    }

    // The same core, still at it: the line stays, and the asset's topic is followed until the
    // restore ends. Its `untrashed` event with the note's entry opens the link again (back); an
    // event for another entry doesn't, and a core that restarted opens it again too (above).
    function test_a_lost_restore_on_the_same_core_is_settled_by_its_untrashed_event() { // spec: APP-019, APP-034
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"))
        const note = noteOf(shell)
        const topic = "asset:" + key
        const followers = fake.subscriberCount(topic)
        note.restoreButton.clicked()
        const restore = fake.calls.filter(c => c.name === "trash.restore")
        fake.applyState({connection: "reconnecting"})
        fake.respond(restore[0].id, {status: "error", error: Shapes.unreachable("closed")})
        compare(fake.subscriberCount(topic), followers + 1, "the asset's topic is followed for it")
        const before = allResolves().length
        fake.applyState({connection: "ready"})
        fake.emit(topic, "event", {kind: "untrashed", entry_id: "te_00000000000000ff"})
        wait(50)
        compare(allResolves().length, before, "another entry's restore says nothing of this one")
        compare(note.restoreError, "The connection was lost before the answer came, so the asset may or may not be back. "
                                   + "Opening it again will show it.")
        fake.emit(topic, "event", {kind: "untrashed", entry_id: "te_0123456789abcdef"})
        tryVerify(() => allResolves().length === before + 1, 2000, "opened again once it is back")
        compare(fake.subscriberCount(topic), followers, "settled: its topic let go of")
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        tryCompare(noteOf(shell), "outcomeText", "Version 1.0.0, read-only.")
    }

    // A snapshot of the asset's topic (one first subscribed while the core was away) in the
    // core's shape: `{error}` for an asset still in the trash opens nothing; the asset's detail
    // (the `asset.get` value) means it is back, and opens the link again.
    function test_a_lost_restore_is_settled_by_a_snapshot_of_its_asset() { // spec: APP-019, APP-034
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"))
        const note = noteOf(shell)
        const topic = "asset:" + key
        const followers = fake.subscriberCount(topic)
        note.restoreButton.clicked()
        const restore = fake.calls.filter(c => c.name === "trash.restore")
        fake.applyState({connection: "reconnecting"})
        fake.respond(restore[0].id, {status: "error", error: Shapes.unreachable("closed")})
        const before = allResolves().length
        fake.applyState({connection: "ready"})
        fake.emit(topic, "snapshot", {error: Shapes.assetTrashed("te_0123456789abcdef").error})
        wait(50)
        compare(allResolves().length, before, "still in the trash: nothing is opened")
        compare(fake.subscriberCount(topic), followers + 1, "still followed")
        fake.emit(topic, "snapshot", Shapes.assetGetResult("sketchbook", "chr_paper_crane"))
        tryVerify(() => allResolves().length === before + 1, 2000, "back: opened again")
        compare(fake.subscriberCount(topic), followers, "settled: its topic let go of")
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        tryCompare(noteOf(shell), "outcomeText", "Version 1.0.0, read-only.")
    }

    function test_outside_offers_copy_path_only() { // spec: APP-019
        const shell = makeShell()
        const path = "C:\\art\\loose\\crane 100%.png"
        openWith(shell, "target", path, Shapes.resolvedOutside())
        const note = noteOf(shell)
        verify(note.copyButton.visible, "Copy path")
        compare(note.copyButton.text, "Copy path")
        verify(!note.restoreButton.visible && !note.inboxButton.visible, "and nothing else")
        verify(find(note, "openNoteShowInExplorer") === null, "no Show in Explorer")
        note.copyButton.clicked()
        pasteTarget.text = ""
        pasteTarget.paste()
        compare(pasteTarget.text, path, "the path as it came")
    }

    function test_home_card_no_longer_routes() { // spec: P4a-R21, APP-019
        const shell = makeShell()
        const card = shell.openedCard
        launch(shell, {kind: "lilref", target: sealed, title: "Paper crane"})
        tryVerify(() => resolves().length === 1, 2000, "a target is resolved")
        verify(!card.visible, "the card shows no target")
        compare(noteOf(shell).heading, "Paper crane", "the note does")
        compare(typeof card.show, "undefined", "the card's routing is gone")
        // A refused link still shows in the card, and asks the core nothing.
        const before = allResolves().length
        const note = inspector(shell).opened
        launch(shell, {kind: "refused", message: "This link isn't one LILITH opens: lil-dev:open/@@@"})
        tryVerify(() => card.visible, 2000, "the card shows the refusal")
        compare(card.message, "This link isn't one LILITH opens: lil-dev:open/@@@")
        compare(allResolves().length, before, "nothing resolved")
        verify(inspector(shell).opened === note, "the note is left as it was")
    }

    // ---- each other refusal (decision 13) ------------------------------------------------------

    function test_other_refusals_show_the_cores_words_data() {
        return [
            {tag: "asset.unknown", outcome: Shapes.assetUnknownName("sketchbook", "chr_paper_crane")},
            {tag: "ref.invalid", outcome: Shapes.refInvalid(sealed, "This ref is of another workspace (" + wsId + "); this "
                                                          + "session's workspace is fedcba9876543210. The ref: `" + sealed
                                                          + "`")},
            {tag: "ref.redirect_broken", outcome: Shapes.redirectBroken("sketchbook/old_crane", "sketchbook/chr_paper_crane")},
            {tag: "manifest.needs_repair", outcome: Shapes.redirectsNeedRepair("line 3 isn't a mapping")},
            {tag: "params.invalid", outcome: Shapes.refusal("params.invalid", "give exactly one of ref and path")},
            {tag: "workspace.required", outcome: Shapes.refusal("workspace.required", "This tool works in a workspace, "
                                                                + "and the session has none.")},
            {tag: "store.io", outcome: Shapes.refusal("store.io", "The workspace couldn't be read: access denied.")},
            {tag: "an unknown code", outcome: {status: "error", error: {code: "ref.something_new", category: "user_fixable",
                                                                        message: "Something new went wrong.",
                                                                        trace_id: "t_0123456789abcdef", retry: "after_resolve"}}}
        ]
    }

    function test_other_refusals_show_the_cores_words(data) { // spec: APP-019, APP-020
        const shell = makeShell()
        const before = browser(shell).selection.active
        openWith(shell, "ref", sealed, data.outcome)
        const note = noteOf(shell)
        compare(note.outcomeText, Core.shownLinkText(data.outcome.error.message, 2000))
        verify(note.warns, "in the warning colour")
        compare(String(find(note, "openNoteText").color), String(Theme.warning))
        verify(!note.restoreButton.visible && !note.inboxButton.visible && !note.copyButton.visible,
               "nothing else is offered")
        verify(note.dismissButton.visible)
        compare(browser(shell).selection.active, before, "no asset is shown")
        compare(shell.openOutcome, data.outcome.error.code, "the log line names the code only")
    }

    function test_unreachable_reads_as_a_lost_connection() { // spec: APP-019
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.refusal("core.unreachable", "The core isn't running."))
        compare(noteOf(shell).outcomeText, "The connection was lost before this could be opened.")
    }

    function test_a_target_ref_resolve_does_not_take() { // spec: APP-019
        const shell = makeShell()
        for (const target of ["@doc_0123", "doc:sketchbook/notes"]) {
            launch(shell, {kind: "target", target: target})
            compare(inspector(shell).opened.state, "failed")
            compare(noteOf(shell).outcomeText, "LILITH can't show this target yet.")
        }
        compare(allResolves().length, 0, "nothing is sent")
    }

    // ---- one request at a time ----------------------------------------------------------------

    function test_a_request_before_ready_waits_for_the_core() { // spec: APP-019
        fake.applyState({connection: "connecting"})
        const shell = makeShell()
        launch(shell, {kind: "target", target: "C:\\a.png"})
        compare(inspector(shell).opened.state, "resolving")
        compare(noteOf(shell).outcomeText, "Waiting for the core…")
        launch(shell, {kind: "ref", target: sealed})
        wait(100)
        compare(allResolves().length, 0, "nothing sent before ready")
        fake.applyState({connection: "ready"})
        tryVerify(() => allResolves().length === 1, 2000, "sent once ready comes")
        compare(allResolves()[0].args, {ref: sealed}, "the newest only")
        compare(noteOf(shell).outcomeText, "Opening…")
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(noteOf(shell).outcomeText, "Version 1.0.0, read-only.")
        // Another drop and return of the connection sends nothing again.
        fake.applyState({connection: "reconnecting"})
        fake.applyState({connection: "ready"})
        wait(100)
        compare(allResolves().length, 1, "never sent twice")
    }

    function test_the_newest_wins_and_a_late_answer_is_dropped() { // spec: APP-019
        const shell = makeShell()
        launch(shell, {kind: "target", target: "C:\\first.png"})
        tryVerify(() => resolves().length === 1, 2000)
        const first = resolves()[0]
        launch(shell, {kind: "ref", target: sealed})
        verify(fake.cancelled.indexOf(first.id) >= 0, "the first is cancelled")
        tryVerify(() => resolves().length === 1, 2000)
        const second = resolves()[0]
        compare(second.args, {ref: sealed})
        // The first's answer comes late anyway, as a core that had already sent it: dropped.
        fake.callFinished(first.id, JSON.stringify(Shapes.resolvedOutside()))
        compare(inspector(shell).opened.state, "resolving", "the first's answer changes nothing")
        answered[second.id] = true
        fake.respond(second.id, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).opened.kind, "sealed")
        fake.callFinished(first.id, JSON.stringify(Shapes.resolvedOutside()))
        compare(inspector(shell).opened.kind, "sealed", "still the newest")
    }

    function test_a_workspace_change_drops_the_request() { // spec: APP-019
        const shell = makeShell()
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        const out = resolves()[0]
        fake.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        verify(fake.cancelled.indexOf(out.id) >= 0, "the call is dropped")
        compare(noteOf(shell).outcomeText, "The workspace changed before this could be opened.")
        compare(shell.openOutcome, "workspace_changed")
        // One waiting for the core is dropped too.
        fake.applyState({connection: "reconnecting"})
        launch(shell, {kind: "ref", target: sealed})
        compare(noteOf(shell).outcomeText, "Waiting for the core…")
        fake.applyState({connection: "ready", workspace: {id: wsId, path: "D:/art/harbor"}})
        compare(noteOf(shell).outcomeText, "The workspace changed before this could be opened.")
        wait(100)
        compare(allResolves().length, 1, "and never sent")
    }

    function test_a_lost_connection_drops_the_request() { // spec: APP-019
        const shell = makeShell()
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        const out = resolves()[0]
        fake.applyState({connection: "reconnecting"})
        verify(fake.cancelled.indexOf(out.id) >= 0, "the call is dropped")
        compare(noteOf(shell).outcomeText, "The connection was lost before this could be opened.")
        fake.applyState({connection: "ready"})
        wait(100)
        compare(allResolves().length, 1, "not sent again")
        // It comes back on another workspace: the note says so.
        fake.applyState({connection: "reconnecting"})
        fake.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        compare(noteOf(shell).outcomeText, "The workspace changed before this could be opened.")
    }

    // ---- focus ----------------------------------------------------------------------------------

    function test_focus_false_takes_no_keyboard_and_covers_nothing() { // spec: APP-065
        const shell = makeShell()
        const holder = focusHome(shell)
        launch(shell, {kind: "ref", target: sealed, focus: false})
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        wait(100)
        verify(shell.activeFocusItem === holder, "the keyboard stays where it was")
        verify(shell.docks.home.content.visible, "Home isn't covered")
        compare(inspector(shell).opened.kind, "sealed", "the note waits in the Inspector")
        compare(inspector(shell).keyOf(browser(shell).selection.active), key, "and the asset")
        compare(fakeShim.activations[0].takeFocus, false)
    }

    function test_an_agents_request_never_takes_focus() { // spec: APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000, "the shell follows its open requests")
        const holder = focusHome(shell)
        fake.emit("open_requests:image", "event", {target: sealed, intent: "edit", focus: false})
        const args = answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(args, {ref: sealed})
        compare(noteOf(shell).intentText, "Intent: Edit")
        verify(shell.activeFocusItem === holder, "the keyboard stays where it was")
        compare(fakeShim.activations.length, 1)
        compare(fakeShim.activations[0].takeFocus, false, "APP-065: the window only flashes")
        // A person's request (from an app or lil) may take it.
        fake.emit("open_requests:image", "event", {target: "C:\\x.png", intent: "use_as_input", focus: true})
        answerResolve(Shapes.resolvedOutside())
        compare(fakeShim.activations[1].takeFocus, true)
        compare(noteOf(shell).intentText, "Intent: Use as input")
        // A resync carries no request.
        fake.emit("open_requests:image", "resync_required", {})
        compare(resolves().length, 0)
    }

    function test_dismiss_keeps_the_keyboard_in_the_inspector() { // spec: APP-019, APP-156
        const shell = makeShell()
        openWith(shell, "target", "C:\\x.png", Shapes.resolvedOutside())
        const note = noteOf(shell)
        note.dismissButton.forceActiveFocus()
        verify(note.dismissButton.activeFocus)
        keyClick(Qt.Key_Space)
        compare(inspector(shell).opened, null, "the note is gone")
        verify(!note.visible)
        tryVerify(() => shell.docks.inspector.panelHasFocus, 2000, "the keyboard stays in the Inspector")
    }

    // ---- the note's life ------------------------------------------------------------------------

    function test_the_note_leaves_when_another_asset_is_shown() { // spec: APP-019
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        verify(inspector(shell).opened !== null)
        browser(shell).showAsset("lil://" + wsId + "/sketchbook/prop_signal_lamp", false)
        tryVerify(() => inspector(shell).opened === null, 2000, "another asset ends the note")
        // A note with no asset stays.
        openWith(shell, "target", "C:\\x.png", Shapes.resolvedOutside())
        browser(shell).showAsset(key, false)
        wait(100)
        compare(inspector(shell).opened.kind, "outside", "it stays until dismissed or replaced")
    }

    function test_the_note_shows_with_nothing_selected() { // spec: APP-019
        const shell = makeShell()
        openWith(shell, "target", "C:\\x.png", Shapes.resolvedOutside())
        const insp = inspector(shell)
        const nothing = find(insp, "nothingSelected")
        verify(noteOf(shell).visible)
        verify(nothing, "the Inspector's empty state")
        tryVerify(() => nothing.visible, 2000, "nothing is selected")
        verify(nothing.y >= noteOf(shell).y + noteOf(shell).height, "the note sits above")
    }

    // ---- untrusted text -------------------------------------------------------------------------

    function test_no_token_reaches_the_note_however_it_is_spelled() { // spec: P4a-R9
        const shell = makeShell()
        const id = "cf_0123456789abcdef"
        const token = "00112233445566778899aabbccddeeff"
        const clean = text => {
            const lower = String(text).toLowerCase()
            return lower.indexOf(token.slice(0, 16)) < 0 && lower.indexOf(token.slice(16)) < 0
        }
        for (const spelled of ["lil-dev:deny/" + id + "/" + token,
                               "lil-dev:DENY/" + id + "/" + token.toUpperCase(),
                               "C:\\art\\deny\\" + id + "\\" + token + ".png",
                               "C:\\art\\" + token + ".png",
                               "x?t=" + token.slice(0, 16) + "%E2%80%8B" + token.slice(16),
                               "x?t=" + token.slice(0, 16) + "\u00ad" + token.slice(16),
                               "lil-dev:deny%252F" + id + "%252F" + token]) {
            launch(shell, {kind: "lilref", target: spelled, title: "Crane " + spelled})
            const note = noteOf(shell)
            verify(clean(note.heading), note.heading)
            verify(clean(note.shownTarget), note.shownTarget)
            compare(inspector(shell).opened.target, spelled, "kept as it came")
            fake.emit("open_requests:image", "event", {target: spelled, intent: "open", focus: false})
            verify(clean(noteOf(shell).shownTarget), noteOf(shell).shownTarget)
            answerResolve(Shapes.resolvedOutside())
            verify(clean(noteOf(shell).shownTarget), noteOf(shell).shownTarget)
        }
        // What the core repeats of the target: a take's file name, an asset id, a whole ref with its
        // hash, a redirect's names; each line and its accessible name.
        const lines = () => {
            const note = noteOf(shell)
            return [note.outcomeText, note.redirectText, find(note, "openNoteText").Accessible.name,
                    find(note, "openNoteRedirect").Accessible.name]
        }
        const take = key + "@candidate/r_0123456789abcdef/" + token + ".png"
        openWith(shell, "ref", take, Shapes.resolvedCandidate(wsId, "sketchbook", "chr_paper_crane", "r_0123456789abcdef",
                                                              token + ".png"))
        verify(noteOf(shell).outcomeText.indexOf("A take's file: ") === 0, noteOf(shell).outcomeText)
        for (const line of lines())
            verify(clean(line), line)
        openWith(shell, "ref", "lil://" + wsId + "/sketchbook/" + token, Shapes.assetUnknownName("sketchbook", token))
        verify(noteOf(shell).outcomeText.indexOf(": There is no such asset") > 0, noteOf(shell).outcomeText)
        for (const line of lines())
            verify(clean(line), line)
        const other = "lil://fedcba9876543210/sketchbook/chr_paper_crane@1.0.0#sha256=" + token + token
        openWith(shell, "ref", other, Shapes.refInvalid(other, "This ref is of another workspace (fedcba9876543210); this "
                                                        + "session's workspace is " + wsId + ". The ref: `" + other + "`"))
        for (const line of lines())
            verify(clean(line), line)
        openWith(shell, "ref", sealed, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0",
                                                                ["sketchbook/" + token]))
        verify(noteOf(shell).redirectText.indexOf("Opened through its old name") === 0, noteOf(shell).redirectText)
        for (const line of lines())
            verify(clean(line), line)
        launch(shell, {kind: "target", target: "C:\\art\\100%25 crane.png"})
        compare(noteOf(shell).shownTarget, "C:\\art\\100%25 crane.png", "what holds no token reads as it came")
    }

    function test_hostile_text_is_plain_marked_and_bounded() { // spec: AI-222, P4a-R8
        const shell = makeShell()
        const before = TestFiles.networkRequests()
        const markup = '<b>x</b><img src="http://127.0.0.1:9/probe.png">'
        // A title with markup and a right-to-left override.
        openWith(shell, "lilref", sealed,
                 Shapes.resolvedSealedPath(wsId, "sketchbook", "chr_paper_crane", "1.0.0", "a\u202egnp.exe"),
                 {title: markup + "\u202e"})
        const note = noteOf(shell)
        verify(note.heading.indexOf("\u202e") < 0 && note.heading.indexOf("⟨U+202E⟩") >= 0, note.heading)
        verify(note.heading.indexOf("<b>x</b>") === 0, "markup shown as written: " + note.heading)
        verify(note.outcomeText.indexOf("\u202e") < 0, "the file name's override is marked: " + note.outcomeText)
        // A refusal's text: markup, an override and a 2,000-character line.
        const long = "y".repeat(2000)
        openWith(shell, "ref", sealed, Shapes.assetUnknownName("sketch" + markup + "\u202e" + long, "chr_paper_crane"))
        verify(note.outcomeText.indexOf("\u202e") < 0, "the refusal's override is marked")
        verify(note.outcomeText.length <= 2100, "cut: " + note.outcomeText.length)
        verify(note.height < inspector(shell).height, "the note stays inside the Inspector: " + note.height)
        // Every line of the note is plain text.
        for (const name of ["openNoteHeading", "openNoteTarget", "openNoteText", "openNoteRedirect",
                            "openNoteRestoreError", "openNoteIntent"])
            compare(find(note, name).textFormat, Text.PlainText, name)
        // A 2,000-character target, and one in the title.
        launch(shell, {kind: "lilref", target: "C:\\" + long + ".png", title: long})
        verify(note.shownTarget.length <= 310, "the target is cut: " + note.shownTarget.length)
        verify(note.heading.length <= 210, "the title is cut: " + note.heading.length)
        verify(note.height < inspector(shell).height, "still inside: " + note.height)
        wait(300)
        compare(TestFiles.networkRequests(), before, "nothing was loaded")
    }

    // ---- the note's workspace, events behind a person's request, the tabs ---------------------

    function test_a_note_leaves_with_its_workspace() { // spec: APP-019
        const shell = makeShell()
        const insp = inspector(shell)
        // A trashed asset's note, and its restore.
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"))
        const trashed = insp.opened
        compare(trashed.workspace, wsId)
        fake.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        compare(insp.opened, null, "another workspace: the note goes")
        // Even shown again, its restore never reaches this workspace's trash.
        insp.showOpened(trashed, false)
        noteOf(shell).restoreButton.clicked()
        compare(fake.calls.filter(c => c.name === "trash.restore").length, 0, "nothing restored")
        // Every note, not only a trashed asset's.
        openWith(shell, "target", "C:\\x.png", Shapes.resolvedOutside())
        compare(insp.opened.workspace, "fedcba9876543210")
        fake.applyState({connection: "ready", workspace: {id: wsId, path: "D:/art/harbor"}})
        compare(insp.opened, null)
        // A note made while no workspace is open goes when one comes.
        fake.applyState({connection: "ready", workspace: null})
        openWith(shell, "target", "C:\\x.png", Shapes.resolvedOutside())
        compare(insp.opened.workspace, "")
        fake.applyState({connection: "ready", workspace: {id: wsId, path: "D:/art/harbor"}})
        compare(insp.opened, null, "a note of no workspace goes too")
    }

    function test_an_event_waits_behind_a_persons_request() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000, "the shell follows its open requests")
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        const person = resolves()[0]
        fake.emit("open_requests:image", "event", {target: "C:\\agent.png", intent: "open", focus: false})
        wait(100)
        compare(fake.cancelled.indexOf(person.id), -1, "the person's request isn't cancelled")
        compare(allResolves().length, 1, "the event waits")
        // The person's answer is shown, then the event's request goes.
        answered[person.id] = true
        fake.respond(person.id, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(browser(shell).selection.active), key, "the person's asset is shown")
        compare(shell.openOutcome, "sealed")
        tryVerify(() => resolves().length === 1, 2000, "then the event's goes")
        compare(resolves()[0].args, {path: "C:\\agent.png"})
        // A person's request replaces an event's out.
        const event = resolves()[0]
        launch(shell, {kind: "target", target: "C:\\person.png"})
        verify(fake.cancelled.indexOf(event.id) >= 0, "the event's call is dropped")
        compare(resolves()[0].args, {path: "C:\\person.png"})
    }

    function test_another_apps_request_is_a_persons() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        const ev = (target, focus) => fake.emit("open_requests:image", "event", {target: target, intent: "open", focus: focus})
        ev("C:\\e1.png", false)
        tryVerify(() => resolves().length === 1, 2000)
        const e1 = resolves()[0]
        compare(e1.args, {path: "C:\\e1.png"})
        // Another app's request (it asks for the focus) replaces the agent's out.
        ev("C:\\p.png", true)
        verify(fake.cancelled.indexOf(e1.id) >= 0, "the agent's call is dropped")
        compare(resolves().length, 1)
        const p = resolves()[0]
        compare(p.args, {path: "C:\\p.png"})
        // A later agent's event waits behind it.
        ev("C:\\e2.png", false)
        wait(100)
        compare(fake.cancelled.indexOf(p.id), -1, "the app's request isn't cancelled")
        compare(allResolves().length, 2, "E2 waits")
        // E1's answer, when it comes, is dropped.
        fake.respond(e1.id, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        wait(100)
        compare(inspector(shell).opened.target, "C:\\p.png", "E1's answer changes nothing")
        answered[p.id] = true
        fake.respond(p.id, Shapes.resolvedOutside())
        compare(shell.openOutcome, "outside", "the app's answer is shown")
        tryVerify(() => resolves().length === 1, 2000, "then E2 goes")
        compare(resolves()[0].args, {path: "C:\\e2.png"})
        compare(allResolves().length, 3)
    }

    function test_an_event_goes_after_a_refusal() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        fake.emit("open_requests:image", "event", {target: "C:\\agent.png", intent: "open", focus: false})
        wait(100)
        compare(allResolves().length, 1, "the event waits")
        answerResolve(Shapes.assetUnknownName("sketchbook", "chr_paper_crane"))
        compare(shell.openOutcome, "asset.unknown")
        tryVerify(() => resolves().length === 1, 2000, "the event goes after the refusal")
        compare(resolves()[0].args, {path: "C:\\agent.png"})
    }

    function test_an_event_behind_a_lost_request_waits_for_the_core() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        fake.emit("open_requests:image", "event", {target: "C:\\agent.png", intent: "open", focus: false})
        wait(100)
        fake.applyState({connection: "reconnecting"})
        compare(noteOf(shell).outcomeText, "The connection was lost before this could be opened.")
        compare(inspector(shell).opened.target, sealed, "the note is the lost request's")
        wait(100)
        compare(resolves().length, 0, "nothing is sent without the core")
        fake.applyState({connection: "ready", workspace: {id: wsId, path: "D:/art/harbor"}})
        tryVerify(() => resolves().length === 1, 2000, "sent when the core is back")
        compare(resolves()[0].args, {path: "C:\\agent.png"})
        wait(100)
        compare(allResolves().filter(c => c.args.path === "C:\\agent.png").length, 1, "once")
    }

    function test_an_event_behind_a_request_goes_with_its_workspace() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        // A person's request waits for the core before any workspace is open, an agent's event
        // waits behind it.
        fake.applyState({connection: "connecting", workspace: null})
        launch(shell, {kind: "target", target: "C:\\person.png"})
        fake.emit("open_requests:image", "event", {target: "C:\\agent.png", intent: "open", focus: false})
        wait(100)
        compare(allResolves().length, 0, "nothing is sent without the core")
        // A workspace comes with the core: the person's request goes, the event is dropped.
        fake.applyState({connection: "ready", workspace: {id: wsId, path: "D:/art/harbor"}})
        tryVerify(() => resolves().length === 1, 2000)
        compare(resolves()[0].args, {path: "C:\\person.png"})
        answerResolve(Shapes.resolvedOutside())
        wait(200)
        compare(resolves().length, 0, "the event isn't sent into the workspace that came")
        compare(allResolves().filter(c => c.args.path === "C:\\agent.png").length, 0)
    }

    function test_a_flood_of_events_sends_one_call_at_a_time() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        for (let i = 0; i < 10; ++i)
            fake.emit("open_requests:image", "event", {target: "C:\\e" + i + ".png", intent: "open", focus: false})
        wait(100)
        compare(allResolves().length, 1, "one call")
        compare(allResolves()[0].args, {path: "C:\\e0.png"}, "the first")
        compare(fake.cancelled.length, 0, "none cancelled")
        answerResolve(Shapes.resolvedOutside())
        tryVerify(() => allResolves().length === 2, 2000)
        compare(allResolves()[1].args, {path: "C:\\e9.png"}, "then the last")
        answerResolve(Shapes.resolvedOutside())
        wait(100)
        compare(allResolves().length, 2, "and no more")
        compare(inspector(shell).opened.target, "C:\\e9.png")
    }

    function test_focus_brings_the_inspector_to_the_front_of_its_tabs() { // spec: APP-019
        const shell = makeShell()
        const insp = shell.docks.inspector
        const jobs = shell.docks.jobs
        verify(insp.tabHolder() === jobs.tabHolder(), "Jobs shares the Inspector's tabs")
        verify(insp.tabHolder() !== shell.docks.browser.tabHolder(), "and the browser is elsewhere")
        // The browser floating: the keyboard it takes is in its own window, so in the main window
        // Jobs still holds it when the Inspector is shown.
        shell.docks.browser.isFloating = true
        tryVerify(() => browser(shell).Window.window && browser(shell).Window.window !== shell
                  && browser(shell).Window.window.visible, 5000, "the browser floats")
        // Jobs in front of the Inspector, and holding the keyboard: a panel shown without the focus
        // would stay behind it (showWithoutFocus).
        jobs.setAsCurrentTab()
        tryVerify(() => !inspector(shell).visible && jobs.content.visible, 3000, "Jobs is in front of the Inspector")
        jobs.focusPanel()
        tryVerify(() => jobs.panelHasFocus, 2000, "Jobs has the keyboard")
        openWith(shell, "ref", sealed, Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        tryVerify(() => inspector(shell).visible, 3000, "the Inspector comes to the front of its tabs")
        verify(!jobs.content.visible)
        tryVerify(() => browser(shell).grid.activeFocus, 2000, "the keyboard is in the browser's grid")
    }

    // ---- the keyboard and the selection where the user works (audit M1, M2) -----------------

    readonly property string lamp: "lil://" + wsId + "/sketchbook/prop_signal_lamp"

    function twoAssets() {
        return [Shapes.assetSummary("sketchbook", "chr_paper_crane"), Shapes.assetSummary("sketchbook", "prop_signal_lamp")]
    }

    function marks() {
        return fake.calls.filter(c => c.name === "asset.mark")
    }

    // The Asset browser in front, its list read.
    function showBrowser(shell) {
        shell.showPanel("browser")
        const b = browser(shell)
        tryVerify(() => {
            answerQueries(twoAssets())
            return b.visible && b.assets.loaded && b.assets.rowCount() === 2
        }, 3000, "the browser lists the two assets")
        return b
    }

    // The user at work in the grid on the lamp.
    function workOnTheLamp(shell) {
        const b = showBrowser(shell)
        b.grid.selectRow(b.assets.rowOf(lamp), "only")
        b.grid.forceActiveFocus()
        tryVerify(() => b.grid.currentRef === lamp && b.grid.activeFocus, 2000, "the lamp, the keyboard in the grid")
        compare(inspector(shell).keyOf(b.selection.active), lamp)
        return b
    }

    function agentEvent(target) {
        fake.emit("open_requests:image", "event", {target: target, intent: "open", focus: false})
    }

    function test_a_late_answer_leaves_a_focus_that_has_moved_on() { // spec: APP-019, P4a-R21
        const shell = makeShell()
        const b = showBrowser(shell)
        b.grid.forceActiveFocus()
        fake.applyState({connection: "connecting"})
        launch(shell, {kind: "ref", target: sealed})
        // The person goes on while the core connects.
        b.toolbar.searchField.forceActiveFocus()
        verify(b.toolbar.searchField.activeFocus)
        fake.applyState({connection: "ready"})
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), key, "the asset is selected")
        compare(inspector(shell).opened.key, key, "with its note")
        verify(b.toolbar.searchField.activeFocus, "the search field keeps the keyboard")
        const before = marks().length
        keyClick(Qt.Key_3)
        wait(50)
        compare(marks().length, before, "the digit goes into the search, it marks nothing")
    }

    function test_a_late_refusal_leaves_a_focus_that_has_moved_on() { // spec: APP-019, P4a-R21
        const shell = makeShell()
        const b = showBrowser(shell)
        b.grid.forceActiveFocus()
        fake.applyState({connection: "connecting"})
        launch(shell, {kind: "ref", target: sealed})
        b.toolbar.searchField.forceActiveFocus()
        fake.applyState({connection: "ready"})
        answerResolve(Shapes.assetUnknownName("sketchbook", "chr_paper_crane"))
        compare(inspector(shell).opened.code, "asset.unknown", "the note shows")
        wait(50)
        verify(b.toolbar.searchField.activeFocus, "the search field keeps the keyboard")
    }

    function test_a_request_dropped_by_a_workspace_change_leaves_the_focus() { // spec: APP-019, P4a-R21
        const shell = makeShell()
        const b = showBrowser(shell)
        b.grid.forceActiveFocus()
        fake.applyState({connection: "connecting"})
        launch(shell, {kind: "ref", target: sealed})
        b.toolbar.searchField.forceActiveFocus()
        fake.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        compare(noteOf(shell).outcomeText, "The workspace changed before this could be opened.")
        wait(50)
        verify(b.toolbar.searchField.activeFocus, "the search field keeps the keyboard")
    }

    function test_a_late_answer_takes_a_focus_that_stayed() { // spec: APP-019
        const shell = makeShell()
        const b = showBrowser(shell)
        focusHome(shell)
        fake.applyState({connection: "connecting"})
        launch(shell, {kind: "ref", target: sealed})
        fake.applyState({connection: "ready"})
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        tryVerify(() => b.grid.activeFocus, 2000, "the keyboard goes to the grid as it always did")
    }

    function test_an_agents_event_keeps_the_selection_while_you_work_in_the_browser() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        const b = workOnTheLamp(shell)
        const insp = inspector(shell)
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(insp.keyOf(b.selection.active), lamp, "the selection is kept")
        compare(b.grid.currentRef, lamp, "and the current item")
        compare(insp.keyOf(insp.assetRef), lamp, "and the Inspector's asset")
        verify(b.grid.activeFocus, "the keyboard stays in the grid")
        const note = noteOf(shell)
        verify(note.visible)
        compare(insp.opened.target, sealed)
        verify(note.shownTarget.indexOf(key + "@1.0.0") === 0, note.shownTarget)
        compare(note.outcomeText, "Version 1.0.0, read-only.")
        compare(note.keptText, "Your selection was kept.")
        compare(find(note, "openNoteKept").color, Theme.textMuted, "a quiet line")
        verify(note.showInBrowserButton.visible)
        compare(note.showInBrowserButton.text, "Show in browser")
        compare(insp.opened.key, undefined, "a note without an asset")
        // The user's next digit marks the user's asset.
        keyClick(Qt.Key_3)
        tryVerify(() => marks().length === 1, 2000)
        compare(marks()[0].args.asset_id, "prop_signal_lamp")
        // "Show in browser" does what a person's request does: selected, shown, the keyboard.
        note.showInBrowserButton.clicked()
        compare(insp.keyOf(b.selection.active), key)
        tryVerify(() => b.grid.currentRef === key, 2000)
        tryVerify(() => b.grid.activeFocus, 2000, "the keyboard in the grid")
        compare(insp.opened.key, key, "the note now goes with its asset")
        verify(!note.showInBrowserButton.visible)
    }

    function test_an_agents_event_keeps_the_selection_while_you_work_in_the_inspector() { // spec: APP-019
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        const b = workOnTheLamp(shell)
        const insp = inspector(shell)
        shell.docks.inspector.setAsCurrentTab()
        let field = null
        tryVerify(() => {
            for (const c of fake.calls) {
                if (c.name === "asset.get" && !answered[c.id] && fake.cancelled.indexOf(c.id) < 0) {
                    answered[c.id] = true
                    fake.respond(c.id, Shapes.tool(Shapes.assetGetResult(c.args.project, c.args.asset_id)))
                }
            }
            field = find(insp, "tagField")
            return insp.visible && field && field.visible
        }, 3000, "the Inspector shows the lamp's tags")
        field.forceActiveFocus()
        verify(field.activeFocus)
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(insp.keyOf(b.selection.active), lamp, "the selection is kept")
        compare(insp.keyOf(insp.assetRef), lamp, "the Inspector still shows the lamp")
        verify(field.activeFocus, "the field keeps the keyboard")
        compare(noteOf(shell).keptText, "Your selection was kept.")
    }

    function test_an_agents_event_keeps_the_selection_while_you_work_in_review() { // spec: APP-019
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        const b = workOnTheLamp(shell)
        const review = shell.docks.review
        if (!review.isOpen)
            review.open()
        review.setAsCurrentTab()
        review.focusPanel()
        tryVerify(() => review.panelHasFocus, 2000, "Review has the keyboard")
        // The real panel: the keyboard is on an item inside it, and it shows the lamp.
        const held = shell.activeFocusItem
        verify(insideOf(held, review.content), "the keyboard is inside the Review panel")
        tryCompare(review.content.detail, "assetRef", lamp)
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), lamp, "the selection Review shows is kept")
        compare(review.content.detail.assetRef, lamp, "Review still shows the lamp")
        verify(review.panelHasFocus, "Review keeps the keyboard")
        verify(shell.activeFocusItem === held, "on the same item")
        compare(noteOf(shell).keptText, "Your selection was kept.")
    }

    function insideOf(item, ancestor) {
        for (let p = item; p; p = p.parent) {
            if (p === ancestor)
                return true
        }
        return false
    }

    function test_a_late_answer_leaves_the_keyboard_in_review() { // spec: APP-019, P4a-R21
        const shell = makeShell()
        const b = showBrowser(shell)
        focusHome(shell)
        fake.applyState({connection: "connecting"})
        launch(shell, {kind: "ref", target: sealed})
        // The user goes on into Review while the request is out.
        const review = shell.docks.review
        if (!review.isOpen)
            review.open()
        review.setAsCurrentTab()
        review.focusPanel()
        tryVerify(() => review.panelHasFocus, 2000, "Review has the keyboard")
        const held = shell.activeFocusItem
        verify(insideOf(held, review.content), "the keyboard is inside the Review panel")
        fake.applyState({connection: "ready"})
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), key, "a person's request selects the asset")
        wait(50)
        verify(shell.activeFocusItem === held, "the keyboard stays in Review")
        verify(!b.grid.activeFocus)
    }

    function test_an_agents_event_selects_when_you_work_elsewhere() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        // The keyboard nowhere.
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(browser(shell).selection.active), key, "selected")
        compare(noteOf(shell).keptText, "")
        verify(!noteOf(shell).showInBrowserButton.visible)
        // The keyboard on Home.
        const b = workOnTheLamp(shell)
        const holder = focusHome(shell)
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), key, "selected from Home too")
        verify(shell.activeFocusItem === holder, "the keyboard stays on Home")
    }

    function test_a_kept_selection_note_is_replaced_and_leaves_with_its_workspace() { // spec: APP-019
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        const b = workOnTheLamp(shell)
        const insp = inspector(shell)
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(insp.opened.target, sealed)
        // The user's own moves leave it: it stays until dismissed or replaced.
        keyClick(Qt.Key_Right)
        wait(50)
        compare(insp.opened.target, sealed, "it stays")
        // A second event replaces it.
        const other = "lil://" + wsId + "/sketchbook/chr_heron@2.0.0"
        agentEvent(other)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_heron", "2.0.0", [], true))
        compare(insp.opened.target, other)
        compare(noteOf(shell).keptText, "Your selection was kept.")
        compare(insp.keyOf(b.selection.active) === key, false, "still the user's selection")
        // A walk over the Inspector with the new action.
        compare(walk.problems(insp), [])
        // Cleared with its workspace.
        fake.applyState({connection: "ready", workspace: {id: "fedcba9876543210", path: "D:/art/quay"}})
        compare(insp.opened, null)
    }

    function test_a_kept_selection_note_shows_no_token() { // spec: P4a-R9
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        workOnTheLamp(shell)
        const token = "00112233445566778899aabbccddeeff"
        const clean = text => {
            const lower = String(text).toLowerCase()
            return lower.indexOf(token.slice(0, 16)) < 0 && lower.indexOf(token.slice(16)) < 0
        }
        const target = "C:\\art\\deny\\cf_0123456789abcdef\\" + token + ".png"
        agentEvent(target)
        answerResolve(Shapes.resolvedSealedPath(wsId, "sketchbook", "chr_paper_crane", "1.0.0", token + ".png"))
        const note = noteOf(shell)
        compare(note.keptText, "Your selection was kept.")
        verify(clean(note.shownTarget), note.shownTarget)
        verify(clean(note.outcomeText), note.outcomeText)
        verify(clean(find(note, "openNoteTarget").Accessible.name))
    }

    // ---- the focus rule across the app's windows, and text entries (audit re-check R1 to R3) ----

    Component {
        id: otherWindow
        Window {
            width: 50
            height: 50
            visible: true
        }
    }

    // Another top-level window active: the shell's own focus item is then none (offscreen too).
    function activateOther(shell) {
        const other = createTemporaryObject(otherWindow, null)
        other.requestActivate()
        tryVerify(() => other.active && !shell.active, 3000, "another window is active")
        return other
    }

    // The browser in a window of its own, its list read; that window active.
    function floatBrowser(shell) {
        shell.docks.browser.isFloating = true
        tryVerify(() => browser(shell).Window.window && browser(shell).Window.window !== shell
                  && browser(shell).Window.window.visible, 5000, "the browser floats")
        const b = showBrowser(shell)
        const win = b.Window.window
        tryVerify(() => win.active, 3000, "its window is active")
        return b
    }

    function test_a_late_answer_leaves_a_floated_panels_focus() { // spec: APP-019, P4a-R21
        const shell = makeShell()
        const b = floatBrowser(shell)
        focusHome(shell)
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        // The user goes into the floated browser's search field.
        const win = b.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 3000)
        b.toolbar.searchField.forceActiveFocus()
        tryVerify(() => b.toolbar.searchField.activeFocus, 2000)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), key, "the asset is selected")
        wait(50)
        verify(b.toolbar.searchField.activeFocus, "the search field keeps the keyboard")
        verify(!b.grid.activeFocus)
        const before = marks().length
        keyClick(Qt.Key_3)
        wait(50)
        compare(marks().length, before, "the digit marks nothing")
    }

    function test_a_late_answer_never_takes_the_keyboard_from_a_text_entry() { // spec: APP-019
        const shell = makeShell()
        const b = showBrowser(shell)
        const field = b.toolbar.searchField
        field.forceActiveFocus()
        verify(field.activeFocus)
        fake.applyState({connection: "connecting"})
        launch(shell, {kind: "ref", target: sealed})
        // The user types on in the same field: the focus stayed, but it is a text entry.
        keyClick(Qt.Key_A)
        keyClick(Qt.Key_B)
        fake.applyState({connection: "ready"})
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), key, "the asset is selected")
        compare(inspector(shell).opened.key, key, "and shown with its note")
        wait(50)
        verify(field.activeFocus, "the field keeps the keyboard")
        const before = marks().length
        keyClick(Qt.Key_3)
        wait(50)
        compare(marks().length, before, "the digit goes into the field")
    }

    function test_a_late_answer_never_takes_the_keyboard_from_a_combo_box() { // spec: APP-019
        const shell = makeShell()
        const b = showBrowser(shell)
        const box = findChild(b.toolbar, "sortBox")
        verify(box, "the sort box")
        box.forceActiveFocus()
        verify(box.activeFocus)
        fake.applyState({connection: "connecting"})
        launch(shell, {kind: "ref", target: sealed})
        fake.applyState({connection: "ready"})
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), key, "the asset is selected")
        wait(50)
        verify(box.activeFocus, "the combo box keeps the keyboard: a letter typed there chooses an entry")
        verify(!b.grid.activeFocus)
    }

    function test_the_focus_rule_reads_the_last_focus_while_another_window_is_active() { // spec: APP-019
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        const b = showBrowser(shell)
        // A1: accepted with Home holding the keyboard; answered while another window is active,
        // where the shell's focus item reads none. The last one is still Home's: the focus stayed.
        const holder = focusHome(shell)
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        const other = activateOther(shell)
        compare(shell.activeFocusItem, null, "Qt says none while the window isn't active")
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), key)
        shell.requestActivate()
        tryVerify(() => shell.active, 3000)
        tryVerify(() => b.grid.activeFocus, 2000, "the grid has the keyboard once the window is active again")
        // A2: the grid holds the keyboard on the lamp; an agent's event while another window is
        // active keeps the selection.
        b.grid.selectRow(b.assets.rowOf(lamp), "only")
        tryVerify(() => b.grid.currentRef === lamp && b.grid.activeFocus, 2000)
        const other2 = activateOther(shell)
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), lamp, "the selection is kept")
        compare(noteOf(shell).keptText, "Your selection was kept.")
        shell.requestActivate()
        tryVerify(() => shell.active && b.grid.activeFocus, 3000, "the grid again, on the lamp")
        compare(b.grid.currentRef, lamp)
    }

    function test_an_agents_event_keeps_the_selection_in_a_floated_browser() { // spec: APP-019
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        const b = floatBrowser(shell)
        // Home's the main window's last focus; the user then works in the floated browser's grid.
        focusHome(shell)
        const win = b.Window.window
        win.requestActivate()
        tryVerify(() => win.active, 3000)
        b.grid.selectRow(b.assets.rowOf(lamp), "only")
        b.grid.forceActiveFocus()
        tryVerify(() => b.grid.currentRef === lamp && b.grid.activeFocus, 2000)
        agentEvent(sealed)
        answerResolve(Shapes.resolvedSealedRef(wsId, "sketchbook", "chr_paper_crane", "1.0.0", [], true))
        compare(inspector(shell).keyOf(b.selection.active), lamp, "the selection is kept")
        compare(b.grid.currentRef, lamp)
        verify(b.grid.activeFocus)
        compare(noteOf(shell).keptText, "Your selection was kept.")
    }

    // ---- the queue, the case of a ref, the log line (audit L1, L3, L4) ------------------------

    function test_an_event_behind_an_unreachable_answer_waits_for_the_core() { // spec: APP-019, APP-065
        const shell = makeShell()
        tryVerify(() => fake.subscriberCount("open_requests:image") === 1, 2000)
        launch(shell, {kind: "ref", target: sealed})
        tryVerify(() => resolves().length === 1, 2000)
        agentEvent("C:\\agent.png")
        wait(50)
        // The core is gone before the connection says so.
        answerResolve(Shapes.refusal("core.unreachable", "The core isn't running."))
        wait(100)
        compare(allResolves().length, 1, "the event isn't sent on a session that is gone")
        fake.applyState({connection: "reconnecting"})
        fake.applyState({connection: "ready"})
        tryVerify(() => allResolves().length === 2, 2000, "sent when the core is back")
        compare(allResolves()[1].args, {path: "C:\\agent.png"})
        wait(100)
        compare(allResolves().length, 2, "once")
    }

    function test_an_upper_case_ref_is_sent_as_a_ref() { // spec: APP-019
        const shell = makeShell()
        const upper = "LIL://" + wsId + "/sketchbook/chr_paper_crane@1.0.0"
        launch(shell, {kind: "ref", target: upper})
        tryVerify(() => resolves().length === 1, 2000)
        compare(resolves()[0].args, {ref: upper})
    }

    function test_the_log_line_holds_only_the_outcome() { // spec: APP-019
        const shell = makeShell()
        const token = "00112233445566778899aabbccddeeff"
        const target = "C:\\art\\" + token + "\\crane_b.png"
        TestFiles.captureMessages()
        openWith(shell, "target", target, Shapes.resolvedSealedPath(wsId, "sketchbook", "chr_paper_crane", "1.0.0", "crane_b.png"))
        launch(shell, {kind: "target", target: target})
        answerResolve(Shapes.assetUnknownName("sketchbook", "chr_paper_crane"))
        const lines = TestFiles.capturedMessages().filter(m => m.indexOf("open request:") >= 0)
        TestFiles.stopCapture()
        compare(lines.length, 2, "one line per request: " + JSON.stringify(lines))
        for (const line of lines) {
            const lower = line.toLowerCase()
            verify(line.indexOf(target) < 0 && lower.indexOf("crane_b") < 0 && lower.indexOf("art\\") < 0
                   && lower.indexOf(token.slice(0, 16)) < 0 && lower.indexOf(token.slice(16)) < 0, line)
        }
        compare(lines.map(l => l.slice(l.indexOf("open request:"))), ["open request: sealed", "open request: asset.unknown"])
    }

    // ---- accessibility ------------------------------------------------------------------------

    function test_a11y_walk_over_the_inspector_with_the_note() { // spec: APP-156
        const shell = makeShell()
        openWith(shell, "ref", sealed, Shapes.assetTrashed("te_0123456789abcdef"), {intent: "edit"})
        const insp = inspector(shell)
        tryVerify(() => insp.visible && noteOf(shell).visible, 2000)
        compare(walk.problems(insp), [])
        openWith(shell, "target", "C:\\x.png", Shapes.resolvedOutside())
        compare(walk.problems(insp), [])
        openWith(shell, "target", root + "inbox/a.png", Shapes.resolvedInbox("inbox/a.png"))
        compare(walk.problems(insp), [])
        const note = noteOf(shell)
        compare(note.Accessible.name, "Opened")
        compare(note.dismissButton.Accessible.name, "Dismiss")
    }
}
