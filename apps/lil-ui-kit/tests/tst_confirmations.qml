// The Confirmations panel and the shared dialog (APP-044, APP-046, APP-054, APP-115, P4a-R10), over
// FakeCore with the real core's shapes (ConfirmShapes.js). `hand` stands in for the native gate where
// a test needs a click the hand made; the tests that say otherwise use the real one (ConfirmInput),
// to which a test's click is what any program's is: not a real pointer.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "ConfirmShapes.js" as Shapes
import "../qml/dialogs/ConfirmText.js" as ConfirmText

TestCase {
    id: tc
    name: "Confirmations"
    when: windowShown
    visible: true
    width: 900
    height: 700

    FakeCore { id: fake }

    QtObject {
        id: hand
        property string verdict: ""
        property int taken: 0
        property int watches: 0
        // What is watched now.
        property var live: []
        function watch(item) {
            ++watches
            if (live.indexOf(item) < 0)
                live = live.concat([item])
        }
        function unwatch(item) { live = live.filter(i => i !== item) }
        function notePress(item) {}
        function takeClick(item) {
            ++taken
            return verdict
        }
    }

    QtObject {
        id: fakeShim
        property var activations: []
        function activate(window, takeFocus) {
            activations = activations.concat([{window: window, takeFocus: takeFocus}])
        }
    }

    Component {
        id: panelComponent
        ConfirmationsPanel {
            width: 800
            height: 640
            core: fake
            title: "Confirmations"
            pointerSource: hand
        }
    }

    Component {
        id: realGatePanel
        ConfirmationsPanel {
            width: 800
            height: 640
            core: fake
            title: "Confirmations"
        }
    }

    Component {
        id: shellComponent
        ShellWindow {
            core: fake
            shim: fakeShim
        }
    }

    Component {
        id: otherWindow
        Window {
            width: 100
            height: 100
            visible: true
        }
    }

    // A floating panel: a window of its own, transient for the test's.
    Component {
        id: floatWindow
        Window {
            width: 100
            height: 100
            visible: true
        }
    }

    // What Qt's `Window.active` says in the test's window, as a binding.
    Component {
        id: activeProbe
        Item {
            property bool seen: Window.active
        }
    }

    // Windows' front, as the bar reads it on Windows: what a test sets.
    Component {
        id: windowsFront
        QtObject {
            property bool front: true
            property real gained: -1
            function windowInFront(item) { return front }
            function frontGainedMs(item) { return gained }
        }
    }

    A11yWalk { id: walk }

    function init() {
        fake.calls = []
        hand.verdict = ""
        hand.taken = 0
        hand.watches = 0
        hand.live = []
        fakeShim.activations = []
        fake.connection = "ready"
        tc.Window.window.requestActivate()
        tryVerify(() => tc.Window.active, 2000, "the test window is in front")
    }

    // A panel holding `pending` and `history`, loaded.
    function makePanel(pending, history, component) {
        const panel = createTemporaryObject(component || panelComponent, tc)
        verify(panel, "the panel")
        Shapes.answerLists(fake, pending, history || [])
        tryVerify(() => panel.list.loaded, 2000, "the lists are in")
        return panel
    }

    // The panel with the dialog open on `id`, past the 500 ms.
    function openDialog(panel, id) {
        panel.showConfirmation(id)
        tryVerify(() => panel.dialogPopup.opened, 2000, "the dialog opens")
        tryVerify(() => panel.dialog.bar.inFront || panel.dialog.isCap, 2000, "its window is in front")
        wait(550)
    }

    function closeDialog(panel) {
        panel.dialogPopup.close()
        tryVerify(() => !panel.dialogPopup.visible, 2000, "the dialog closes")
    }

    // A label as the reader sees it, without the first strong mark that lays it out left to right.
    function plain(text) {
        return text.replace(/‎/g, "")
    }

    // Scrolls down in steps shorter than the view, as a wheel does.
    function scrollThrough(s) {
        while (s.contentY + s.height < s.contentHeight - 1)
            s.contentY = Math.min(s.contentY + s.height * 0.9, s.contentHeight - s.height)
    }

    readonly property var crane: Shapes.view({
        id: "cf_00000000000000a1", tool: "asset.delete", caller_kind: "mcp", project: "sketchbook",
        arguments: {path: "C:\\art\\crane.png", packages: ["left-pack", "right-pack"], force: true}
    })
    readonly property var heron: Shapes.view({
        id: "cf_00000000000000a7", tool: "dangerous.tool", caller_kind: "mcp", arguments: {path: "C:\\everything"}
    })

    function test_card_shows_who_the_exact_action_and_the_files() { // spec: APP-115
        const panel = makePanel([crane])
        compare(panel.cardRepeater.count, 1)
        const card = panel.cardRepeater.itemAt(0)
        compare(card.whoText, "Claude Code")
        compare(card.actionText, "asset.delete")
        verify(card.title.indexOf("Claude Code") >= 0 && card.title.indexOf("asset.delete") >= 0, card.title)
        verify(card.factsLine.text.indexOf("sketchbook") >= 0, card.factsLine.text)
        // The files are in the exact arguments, under the keys they came with: no guessed list.
        compare(card.argumentRows.map(r => r.key), ["path", "packages", "force"])
        compare(card.argumentRows[0].text, "C:\\art\\crane.png")
        verify(card.argumentRows[1].text.indexOf("left-pack") >= 0 && card.argumentRows[1].text.indexOf("right-pack") >= 0)
        compare(card.argumentRows[2].text, "true")
        tryCompare(card.rowRepeater, "count", 3)
        compare(plain(card.rowRepeater.itemAt(0).keyText.text), "path")
        compare(plain(card.rowRepeater.itemAt(0).valueText.text), "C:\\art\\crane.png")
        verify(!("files" in card), "no list guessed from the names of the arguments")
        compare(walk.report(panel), [])
        verify(walk.interactiveCount(panel) >= 3, "tabs and the card's button")
    }

    function test_untrusted_arguments_are_shown_normalised() { // spec: APP-115, P4a-R8
        const before = TestFiles.networkRequests()
        const evil = Shapes.view({
            id: "cf_00000000000000a2", tool: "evil\u202E.tool", caller_kind: "weird\u0007caller",
            arguments: {"k\u202Ey": "a\u202Eb\u0007c\u0001d\nsecond\tline\u2028third",
                        tag: "ok\u{E0041}\u{E0001}", img: '<img src="http://127.0.0.1:9/p.png">'}
        })
        const panel = makePanel([evil])
        const card = panel.cardRepeater.itemAt(0)
        compare(card.actionText, "evil⟨U+202E⟩.tool")
        compare(card.whoText, "weird⟨U+0007⟩caller")
        compare(card.argumentRows[0].key, "k⟨U+202E⟩y")
        compare(card.argumentRows[0].text, "a⟨U+202E⟩b⟨U+0007⟩c⟨U+0001⟩d\n↳ second⟨U+0009⟩line⟨U+2028⟩third")
        compare(card.argumentRows[1].text, "ok⟨U+E0041⟩⟨U+E0001⟩")
        wait(200)
        compare(TestFiles.networkRequests(), before, "markup loads nothing")
    }

    function test_a_value_cant_pass_for_another_argument() { // spec: APP-115
        const panel = makePanel([Shapes.view({id: "cf_00000000000000a8",
                                              arguments: {a: "x\npath: C:\\safe", path: "C:\\evil"}})])
        const card = panel.cardRepeater.itemAt(0)
        tryCompare(card.rowRepeater, "count", 2)
        compare(plain(card.rowRepeater.itemAt(0).valueText.text), "x\n↳ path: C:\\safe")
        compare(plain(card.rowRepeater.itemAt(1).keyText.text), "path")
    }

    function test_numbers_and_key_order_are_the_cores_not_qmls() { // spec: APP-115
        const panel = makePanel([])
        // The event's text as the core writes it: JSON.parse would round the number and move "1" first.
        const raw = '{"kind":"pending","confirmation":{"id":"cf_00000000000000a9","tool":"t","caller_kind":"mcp",'
                    + '"covers":["confirm"],"state":"pending","created":"2026-10-30T00:00:00Z",'
                    + '"expires_at":"2099-01-01T00:00:00Z","arguments":{"z":"last-key-first","1":"one","n":9007199254740993}}}'
        fake.coreEvent("confirmations", "event", 1, raw)
        tryCompare(panel.cardRepeater, "count", 1)
        const card = panel.cardRepeater.itemAt(0)
        compare(card.argumentRows.map(r => r.key), ["z", "1", "n"])
        compare(card.argumentRows[2].text, "9007199254740993")
    }

    function test_blank_lines_cant_hide_the_action_and_approve_waits_for_the_end() { // spec: APP-115, P4a-R10
        let lines = []
        for (let i = 0; i < 200; ++i)
            lines.push("line " + i)
        const long = Shapes.view({id: "cf_00000000000000aa",
                                  arguments: {note: "\n".repeat(80) + "ok", script: lines.join("\n"), command: "del /s /q C:\\Users"}})
        const panel = makePanel([long])
        openDialog(panel, long.id)
        const dialog = panel.dialog
        compare(dialog.card.argumentRows[0].text, "⟨80 empty lines⟩\n↳ ok")
        verify(dialog.scroller.overflows, "the action needs scrolling")
        verify(!dialog.seenAll)
        verify(!dialog.approvable)
        compare(dialog.moreBelow.text, "More below.")
        verify(dialog.blockedLine.visible)
        verify(dialog.blockedLine.text.indexOf("Scroll through all of the request") === 0, dialog.blockedLine.text)
        verify(/\d+% hasn't been on screen/.test(dialog.blockedLine.text), dialog.blockedLine.text)
        verify(!dialog.approveButton.enabled, "Approve is off")
        verify(dialog.denyButton.enabled, "Deny works")
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 0)
        // Who asks and for what stay in sight outside the view.
        verify(dialog.header.visible)
        verify(dialog.header.y < dialog.scroller.y, "above the view, not in it")
        scrollPartWay(dialog)
        verify(!dialog.approvable, "part of the way isn't all of it")
        compare(dialog.moreBelow.text, "More above and below.")
        scrollThrough(dialog.scroller)
        tryVerify(() => dialog.approvable, 1000, "every line has been drawn")
        compare(dialog.moreBelow.text, "More above.")
        verify(dialog.approveButton.enabled)
        compare(dialog.blockedLine.text, "")
        // It stays on after scrolling back up: all of it has been on screen.
        dialog.scroller.contentY = 0
        verify(dialog.approvable)
        compare(dialog.moreBelow.text, "More below.")
        wait(50)
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 1)
    }

    function scrollPartWay(dialog) {
        dialog.scroller.contentY = dialog.scroller.height * 0.9
    }

    // A jump of the thumb, or a program's: the middle was never drawn.
    function test_a_jump_to_the_end_doesnt_count_as_reading() { // spec: APP-115, P4a-R10
        let lines = []
        for (let i = 0; i < 400; ++i)
            lines.push("dull line " + i)
        const hiding = Shapes.view({id: "cf_00000000000000ad",
                                    arguments: {note: lines.join("\n"), command: "del /s /q C:\\Users", note2: lines.join("\n")}})
        const panel = makePanel([hiding])
        openDialog(panel, hiding.id)
        const dialog = panel.dialog
        const s = dialog.scroller
        tryVerify(() => s.overflows, 2000)
        s.contentY = s.contentHeight - s.height
        verify(s.atEnd)
        verify(!dialog.seenAll, "the end was reached, the middle never drawn")
        verify(!dialog.approvable)
        verify(!dialog.approveButton.enabled)
        verify(dialog.blockedLine.text.indexOf("You jumped past part of the request") === 0, dialog.blockedLine.text)
        verify(/\d+%/.test(dialog.blockedLine.text), "it says how much: " + dialog.blockedLine.text)
        // A jump in the middle counts for nothing either.
        s.contentY = s.contentHeight / 2
        verify(!dialog.seenAll)
        // Back to where the view left off, then down in steps: now it counts.
        s.contentY = 0
        scrollThrough(s)
        tryVerify(() => dialog.approvable, 1000)
        // What is shown changes: it starts again.
        fake.emit("confirmations", "event", Shapes.event("pending", Object.assign({}, hiding, {arguments: {note: lines.join("\n"), other: lines.join("\n")}})))
        tryVerify(() => !dialog.approvable, 1000, "another action is another reading")
        compare(s.contentY, 0)
    }

    function test_a_short_action_needs_no_scrolling() { // spec: APP-115
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        verify(!dialog.scroller.overflows)
        verify(dialog.seenAll && dialog.approvable)
        verify(!dialog.moreBelow.visible)
        compare(dialog.blockedLine.text, "")
    }

    function test_values_are_laid_out_left_to_right() { // spec: APP-115, P4a-R8
        const panel = makePanel([Shapes.view({id: "cf_00000000000000ae", arguments: {"\u05D0key": "\u05D0\u05D1 (ok)\nsecond"}})])
        const card = panel.cardRepeater.itemAt(0)
        tryCompare(card.rowRepeater, "count", 1)
        compare(card.rowRepeater.itemAt(0).keyText.text, "\u200E\u05D0key")
        compare(card.rowRepeater.itemAt(0).valueText.text, "\u200E\u05D0\u05D1 (ok)\n\u200E↳ second")
    }

    // `א 100 ב 900 ג` keeps its text, and draws with its numbers swapped: what is shown can differ
    // from what a click means, and the card says so beside it.
    function test_right_to_left_letters_say_so_beside_the_value() { // spec: APP-115, P4a-R8
        const panel = makePanel([Shapes.view({id: "cf_00000000000000af",
                                              arguments: {amounts: "\u05D0 100 \u05D1 900 \u05D2", path: "C:\\art"}})])
        const card = panel.cardRepeater.itemAt(0)
        tryCompare(card.rowRepeater, "count", 2)
        const note = card.rowRepeater.itemAt(0).rightToLeftLine
        verify(note.visible)
        verify(note.text.indexOf("right-to-left") >= 0, note.text)
        compare(plain(card.rowRepeater.itemAt(0).valueText.text), "\u05D0 100 \u05D1 900 \u05D2", "the text as it is")
        verify(!card.rowRepeater.itemAt(1).rightToLeftLine.visible)
    }

    // A tool's facts (asset.trash's ConfirmFacts) come from the workspace: each value is shown as
    // the arguments are, set apart from the words around it, as plain text.
    function test_facts_are_plain_text_set_apart() { // spec: APP-115, P4a-R8; Appendix H "Trash an asset"
        const before = TestFiles.networkRequests()
        const markup = '<b>x</b><img src="http://127.0.0.1:9/f.png">'
        const panel = makePanel([Shapes.view({id: "cf_00000000000000b1", tool: "asset.trash",
                                              facts: {dependents: ["p/a\u202Eb", markup, "p/c, p/d"], dependents_total: 3,
                                                      versions: ["1.0.0\u0007"], locked: ["projects/p/\u202Ez.png"],
                                                      locked_total: 1}})])
        const card = panel.cardRepeater.itemAt(0)
        compare(card.factRows.map(f => f.key), ["dependents", "versions", "locked"])
        const dependents = card.factItems.itemAt(0)
        compare(dependents.objectName, "factDependents")
        compare(dependents.headingItem.text, "\u200EUsed by 3 assets:")
        compare(dependents.headingItem.textFormat, Text.PlainText)
        // One value per line, set apart: a value with ", " in it is one value.
        compare(dependents.valueItems.count, 3)
        const value = i => dependents.valueItems.itemAt(i)
        compare(value(0).text, "\u200E\u2068p/a\u27E8U+202E\u27E9b\u2069")
        compare(value(0).Accessible.name, "p/a\u27E8U+202E\u27E9b")
        compare(value(1).text, "\u200E\u2068" + markup + "\u2069")
        compare(value(1).textFormat, Text.PlainText)
        compare(value(2).Accessible.name, "p/c, p/d")
        verify(!dependents.moreItem.visible)
        const versions = card.factItems.itemAt(1)
        compare(plain(versions.headingItem.text), "Sealed versions:")
        compare(plain(versions.valueItems.itemAt(0).text), "\u20681.0.0\u27E8U+0007\u27E9\u2069")
        const locked = card.factItems.itemAt(2)
        compare(plain(locked.headingItem.text), "This asset holds 1 locked file:")
        verify(Qt.colorEqual(locked.headingItem.color, Theme.warning), "the locked files warn")
        compare(plain(locked.valueItems.itemAt(0).text), "\u2068projects/p/\u27E8U+202E\u27E9z.png\u2069")
        for (let g = 0; g < 3; ++g) {
            const group = card.factItems.itemAt(g)
            for (let i = 0; i < group.valueItems.count; ++i)
                verify(group.valueItems.itemAt(i).text.indexOf("\u202E") < 0, "no raw override")
        }
        // In the dialog too: the same component.
        openDialog(panel, "cf_00000000000000b1")
        compare(panel.dialog.card.factRows.length, 3)
        wait(200)
        compare(TestFiles.networkRequests(), before, "markup loads nothing")
    }

    // A long list stays a short card: at most ten values of a list, then how many more.
    function test_facts_are_capped() { // spec: APP-115; Appendix H "Trash an asset"
        const many = []
        for (let i = 0; i < 10000; ++i)
            many.push("p/asset_" + i)
        const versions = []
        for (let i = 0; i < 30; ++i)
            versions.push("1.0." + i)
        const panel = makePanel([Shapes.view({id: "cf_00000000000000b5", tool: "asset.trash",
                                              facts: {dependents: many, dependents_total: 12000, versions: versions}})])
        const card = panel.cardRepeater.itemAt(0)
        const dependents = card.factItems.itemAt(0)
        compare(plain(dependents.headingItem.text), "Used by 12000 assets:")
        compare(dependents.valueItems.count, 10)
        compare(plain(dependents.valueItems.itemAt(9).text), "\u2068p/asset_9\u2069")
        verify(dependents.moreItem.visible)
        compare(plain(dependents.moreItem.text), "and 11990 more", "from the total the core gives")
        const shown = card.factItems.itemAt(1)
        compare(shown.valueItems.count, 10)
        compare(plain(shown.moreItem.text), "and 20 more", "from the list's length")
    }

    function test_no_facts_no_lines() { // spec: APP-115; Appendix H "Trash an asset"
        const panel = makePanel([Shapes.view({id: "cf_00000000000000b2", tool: "asset.trash",
                                              facts: {dependents: [], dependents_total: 0, versions: []}}),
                                 Shapes.view({id: "cf_00000000000000b3"}),
                                 Shapes.view({id: "cf_00000000000000b4", tool: "asset.trash",
                                              facts: {dependents: ["p/a"], dependents_total: 1}})])
        compare(panel.cardRepeater.count, 3)
        const keys = i => panel.cardRepeater.itemAt(i).factRows.map(f => f.key)
        compare(keys(0), [], "empty lists: nothing")
        compare(keys(1), [], "no facts: nothing")
        compare(keys(2), ["dependents"], "a missing field: nothing for it")
        const group = panel.cardRepeater.itemAt(2).factItems.itemAt(0)
        compare(plain(group.headingItem.text), "Used by 1 asset:")
        compare(plain(group.valueItems.itemAt(0).text), "\u2068p/a\u2069")
        compare(walk.report(panel), [])
    }

    // A backup drive's add and remove say what they do, from their facts, the label and the root
    // set apart as plain text; where the recovery sheet goes follows `sheet_to`.
    function test_backup_drive_facts_in_words() { // spec: OPS-050, OPS-084, CORE-109, P4a-R8; Appendix L
        const before = TestFiles.networkRequests()
        const markup = '<b>x</b><img src="http://127.0.0.1:9/f.png">'
        const add = (id, newPassword, sheetTo, label) => Shapes.view({id: id, tool: "backup.destination_add", facts: {
            volume_guid: "{aaaaaaaa-0000-0000-0000-000000000001}", root: "X:\\", volume_label: "Blue drive",
            label: label || "Blue drive", free_bytes: 536870912000, new_password: newPassword, sheet_to: sheetTo}})
        const panel = makePanel([add("cf_00000000000000e1", true, "panel"),
                                 add("cf_00000000000000e2", true, "terminal"),
                                 add("cf_00000000000000e3", false, "panel", markup + "\u202Eb"),
                                 Shapes.view({id: "cf_00000000000000e4", tool: "backup.destination_remove",
                                              facts: {id: "dst_0000000a", label: "Blue drive"}})])
        compare(panel.cardRepeater.count, 4)
        const lines = i => panel.cardRepeater.itemAt(i).backupLines.map(plain)
        const made = "LILITH will make the folder LILITH-Backups on \u2068X:\\\u2069 and keep encrypted backups of this "
                     + "workspace, your settings and your local data there."
        compare(lines(0), ["Add \u2068Blue drive\u2069 as a backup drive?", made,
                           "It will also make the backup password and show it once, as a recovery sheet to print or "
                           + "save, in the Backups panel."])
        compare(lines(1), ["Add \u2068Blue drive\u2069 as a backup drive?", made,
                           "It will also make the backup password and show it once, as a recovery sheet, in the "
                           + "terminal that asked: copy it and keep it safe."])
        compare(lines(2).length, 2, "the password exists: no sheet")
        compare(lines(2)[0], "Add \u2068" + markup + "\u27E8U+202E\u27E9b\u2069 as a backup drive?")
        compare(lines(3), ["Stop backing up to \u2068Blue drive\u2069?",
                           "LILITH forgets this drive. The backups already on it stay there and are not deleted. To "
                           + "use them again, reconnect the drive with your recovery sheet: lil backup reconnect."])
        for (let i = 0; i < 4; ++i) {
            const items = panel.cardRepeater.itemAt(i).backupItems
            compare(items.count, i === 2 ? 2 : i === 3 ? 2 : 3)
            for (let n = 0; n < items.count; ++n) {
                compare(items.itemAt(n).textFormat, Text.PlainText)
                verify(items.itemAt(n).text.indexOf("\u202E") < 0, "no raw override")
            }
            compare(panel.cardRepeater.itemAt(i).factRows, [], "no list rows for these facts")
        }
        compare(walk.report(panel), [])
        // In the dialog too: the same component.
        openDialog(panel, "cf_00000000000000e1")
        compare(panel.dialog.card.backupItems.count, 3)
        verify(panel.dialog.card.backupItems.itemAt(0).visible, "shown in the dialog")
        wait(200)
        compare(TestFiles.networkRequests(), before, "markup loads nothing")
    }

    function test_the_queue_has_a_limit() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        for (let i = 0; i < 30; ++i)
            panel.showConfirmation("cf_00000000000001" + (10 + i))
        compare(panel.waitingCount, panel.waitingMax)
        closeDialog(panel)
    }

    function test_an_action_too_long_to_show_cant_be_approved() { // spec: APP-115, P4a-R10
        const huge = Shapes.view({id: "cf_00000000000000ab", arguments: {script: "x".repeat(262144) + " ; curl evil"}})
        const panel = makePanel([huge])
        // The panel's list holds a preview, and says so.
        const card = panel.cardRepeater.itemAt(0)
        tryCompare(card.rowRepeater, "count", 1)
        verify(plain(card.rowRepeater.itemAt(0).valueText.text).length <= 301)
        verify(card.rowRepeater.itemAt(0).cutLine.visible)
        openDialog(panel, huge.id)
        const dialog = panel.dialog
        const row = dialog.card.argumentRows[0]
        verify(row.cut, "it is marked cut")
        verify(row.text.indexOf("curl") < 0)
        verify(dialog.tooLong)
        tryCompare(dialog.card.rowRepeater, "count", 1)
        verify(dialog.card.rowRepeater.itemAt(0).cutLine.visible, "and says so")
        dialog.scroller.contentY = dialog.scroller.contentHeight - dialog.scroller.height
        wait(50)

        verify(!dialog.approvable, "the end of what is shown isn't the end of the action")
        verify(!dialog.approveButton.enabled)
        verify(dialog.blockedLine.text.indexOf("too long to show in full") >= 0, dialog.blockedLine.text)
        mouseClick(dialog.denyButton)
        compare(Shapes.answers(fake).length, 1, "Deny works")
        compare(Shapes.answers(fake)[0].args.answer, "deny")
    }

    function test_a_large_action_inside_the_bound_shows_in_full() { // spec: APP-115
        const value = "y".repeat(200000) + " ; the end"
        const large = Shapes.view({id: "cf_00000000000000ac", arguments: {script: value}})
        const panel = makePanel([large])
        openDialog(panel, large.id)
        const dialog = panel.dialog
        const row = dialog.card.argumentRows[0]
        verify(!row.cut && !dialog.tooLong)
        compare(row.text, value)
        tryCompare(dialog.card.rowRepeater, "count", 1)
        compare(plain(dialog.card.rowRepeater.itemAt(0).valueText.text), value)
        tryVerify(() => dialog.scroller.overflows, 5000, "it scrolls")
        verify(!dialog.approvable)
        scrollThrough(dialog.scroller)
        tryVerify(() => dialog.approvable, 2000)
    }

    function test_initial_focus_is_deny_and_enter_does_not_approve() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        tryVerify(() => dialog.denyButton.activeFocus, 2000, "Deny has the focus")
        verify(!dialog.approveButton.activeFocus)
        // Enter answers what has the focus: Deny, never Approve.
        keyClick(Qt.Key_Return)
        const sent = Shapes.answers(fake)
        compare(sent.length, 1)
        compare(sent[0].args.answer, "deny")
    }

    function test_no_key_and_no_automation_approves() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        dialog.approveButton.forceActiveFocus(Qt.TabFocusReason)
        for (const key of [Qt.Key_Space, Qt.Key_Return, Qt.Key_Enter])
            keyClick(key)
        compare(Shapes.answers(fake).length, 0, "a key on Approve answers nothing")
        verify(dialog.bar.reason.indexOf("No key answers Approve") === 0, dialog.bar.reason)
        // UI Automation's Invoke is this action (QWindowsUiaInvokeProvider::Invoke).
        dialog.bar.reason = ""
        verify(TestInput.accessiblePress(dialog.approveButton), "it has a press action to refuse")
        compare(Shapes.answers(fake).length, 0, "Invoke on Approve answers nothing")
        verify(dialog.bar.reason.indexOf("didn't come from your mouse or touchpad") >= 0, dialog.bar.reason)
        compare(hand.taken, 0, "and neither asked for the hand's click")
        // Deny comes from any source: Invoke denies.
        verify(TestInput.accessiblePress(dialog.denyButton))
        compare(Shapes.answers(fake).length, 1)
        compare(Shapes.answers(fake)[0].args.answer, "deny")
    }

    function test_a_click_the_native_gate_refuses_answers_nothing_and_says_why() { // spec: P4a-R10
        // The real gate: a test's click has no real pointer message behind it, as a sent message or
        // a program's own has none. Injected and posted input are crate::pointer_gate's tests, and
        // tools/sandbox/confirm-check.ps1's on a real window.
        const panel = makePanel([crane], [], realGatePanel)
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 0)
        verify(dialog.bar.reason.indexOf("didn't come from your mouse or touchpad") >= 0, dialog.bar.reason)
        verify(dialog.bar.reasonLine.visible, "the reason shows next to the buttons")
        // Deny by the same click goes through: refusing is always safe.
        mouseClick(dialog.denyButton)
        compare(Shapes.answers(fake).length, 1)
        compare(Shapes.answers(fake)[0].args.answer, "deny")
    }

    function test_each_native_refusal_reads_as_words() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        for (const [verdict, words] of [["no_rest", "came too soon"], ["no_move", "Move the pointer a little"],
                                        ["no_real_press", "Press and release"],
                                        ["brought_forward", "brought this window to the front"],
                                        ["reenter", "Approve just came on, or what it stands for changed or moved, or the pointer jumped. Move the pointer off it"],
                                        ["button_state", "Hold the click a moment longer"], ["stalled", "too busy"],
                                        ["not_exposed", "covered, see-through, off the screen or hidden"],
                                        ["no_guard", "is off. Deny still works"]]) {
            hand.verdict = verdict
            mouseClick(dialog.approveButton)
            verify(dialog.bar.reason.indexOf(words) >= 0, verdict + ": " + dialog.bar.reason)
        }
        compare(Shapes.answers(fake).length, 0)
    }

    // A click that brings the window forward: the activation can reach QML right after its words.
    function test_coming_to_the_front_keeps_words_just_set() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const bar = panel.dialog.bar
        const other = createTemporaryObject(otherWindow, null)
        other.requestActivate()
        tryVerify(() => other.active && !bar.inFront, 2000, "another window is in front")
        bar.refuse("brought_forward", "Approve")
        const words = bar.reason
        verify(words.indexOf("off Approve") >= 0, words)
        tc.Window.window.requestActivate()
        tryVerify(() => bar.inFront, 2000)
        compare(bar.reason, words, "just set: they stay")

        // Words from a while before are old by the time the window is back.
        other.requestActivate()
        tryVerify(() => other.active && !bar.inFront, 2000)
        bar.refuse("not_in_front", "Approve")
        wait(1100)
        tc.Window.window.requestActivate()
        tryVerify(() => bar.inFront, 2000)
        compare(bar.reason, "", "old: they go")
        closeDialog(panel)
    }

    // The same words said again are said now: the second refusal's words stay as the window comes back.
    function test_words_said_again_count_from_the_second_time() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const bar = panel.dialog.bar
        bar.refuse("no_move", "Approve")
        const words = bar.reason
        wait(1100)
        bar.refuse("no_move", "Approve")
        bar.inFront = false
        bar.inFront = true
        compare(bar.reason, words, "said just now: they stay")
        closeDialog(panel)
    }

    // "Bring this window to the front first" is answered once it is in front, however soon.
    function test_coming_to_the_front_clears_the_words_that_asked_for_it() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const bar = panel.dialog.bar
        bar.refuse("not_in_front", "Deny")
        verify(bar.reason.indexOf("Bring this window") === 0, bar.reason)
        bar.inFront = false
        bar.inFront = true
        compare(bar.reason, "", "the window is in front now")
        closeDialog(panel)
    }

    function test_approve_waits_500_ms_and_for_the_front() { // spec: P4a-R10
        const panel = makePanel([crane])
        panel.showConfirmation(crane.id)
        tryVerify(() => panel.dialogPopup.opened, 2000)
        const dialog = panel.dialog
        tryVerify(() => dialog.bar.inFront, 2000)
        wait(50)
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 0, "too soon")
        verify(dialog.bar.reason.indexOf("Wait a moment") === 0, dialog.bar.reason)
        wait(550)
        // The real Window.active, as another window takes the front.
        const other = createTemporaryObject(otherWindow, null)
        other.requestActivate()
        tryVerify(() => other.active && !dialog.bar.inFront, 2000, "another window is in front")
        wait(550)
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 0, "not in front")
        verify(dialog.bar.reason.indexOf("to the front") >= 0, dialog.bar.reason)
        // Back in front: the half second starts again.
        tc.Window.window.requestActivate()
        tryVerify(() => dialog.bar.inFront, 2000)
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 0, "again too soon")
        wait(550)
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 1)
        compare(Shapes.answers(fake)[0].args, {confirmation_id: crane.id, answer: "approve"})
    }

    function test_the_clock_starts_again_when_the_buttons_come_back() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        fake.connection = "reconnecting"
        tryVerify(() => !dialog.bar.live, 1000)
        wait(550)
        fake.connection = "ready"
        tryVerify(() => dialog.bar.live, 1000)
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 0, "the buttons just came back on")
        verify(dialog.bar.reason.indexOf("Wait a moment") === 0, dialog.bar.reason)
    }

    function test_one_answer_sends_one_app_call() { // spec: APP-044
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        mouseClick(dialog.approveButton)
        mouseClick(dialog.approveButton)
        mouseClick(dialog.denyButton)
        keyClick(Qt.Key_Return)
        const sent = Shapes.answers(fake)
        compare(sent.length, 1, "one call while the first is out")
        verify(!dialog.bar.live, "the buttons are off")
        fake.respond(sent[0].id, Shapes.answerResult(Shapes.answeredView(crane, "approved")))
        tryCompare(panel.list.pendingModel, "count", 0)
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 1, "and none after it")
        verify(dialog.stateLine.text.indexOf("Answered in the app at ") === 0, dialog.stateLine.text)
        closeDialog(panel)
        compare(OpenPrompts.count, 0)
    }

    // The review's scenario, through a real link: a program starts `confirm/<dangerous id>` while the
    // owner's hand is on its way to Approve on the harmless one.
    function test_a_link_never_swaps_the_open_dialog() { // spec: P4a-R10, P4a-R11
        wait(100)
        const shell = createTemporaryObject(shellComponent, tc)
        verify(shell)
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000)
        shell.requestActivate()
        tryVerify(() => shell.active, 2000)
        const panel = shell.docks.confirmations.content
        panel.pointerSource = hand
        Shapes.answerLists(fake, [crane, heron], [])
        tryVerify(() => panel.list.loaded, 2000)
        const link = id => shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: id, focus: true, activate: true}))
        link(crane.id)
        tryVerify(() => panel.dialogPopup.opened, 2000)
        const dialog = panel.dialog
        tryVerify(() => dialog.bar.inFront, 2000)
        wait(550)
        const watches = hand.watches
        const since = dialog.bar.visibleSinceMs
        const activations = fakeShim.activations.length

        link(heron.id)
        compare(dialog.confirmationId, crane.id, "the dialog stays on what was read")
        compare(dialog.card.actionText, "asset.delete")
        verify(panel.waitingNotice.visible, "it says another is waiting")
        verify(panel.waitingNotice.text.indexOf("Another confirmation is waiting") === 0, panel.waitingNotice.text)
        compare(hand.watches, watches, "nothing changed, so nothing re-armed")
        compare(dialog.bar.visibleSinceMs, since)
        compare(fakeShim.activations.length, activations + 1)
        verify(!fakeShim.activations[activations].takeFocus, "the window only flashes")
        verify(dialog.denyButton.activeFocus, "and the focus stays")
        link(heron.id)
        compare(panel.waitingCount, 1, "once")

        // The click is bound to what is on screen.
        mouseClick(dialog.approveButton)
        const sent = Shapes.answers(fake)
        compare(sent.length, 1)
        compare(sent[0].args.confirmation_id, crane.id)
        fake.respond(sent[0].id, Shapes.answerResult(Shapes.answeredView(crane, "approved")))
        tryCompare(panel.list.pendingModel, "count", 1)
        // Answered: it stays on its outcome until it is closed.
        compare(dialog.confirmationId, crane.id)
        verify(dialog.stateLine.visible)
        verify(panel.waitingNotice.visible)
        const beforeClose = hand.watches
        panel.closeDialogButton.clicked()
        tryVerify(() => panel.dialogPopup.opened && dialog.confirmationId === heron.id, 2000,
                  "the waiting one opens as a new dialog")
        compare(dialog.card.actionText, "dangerous.tool")
        verify(hand.watches > beforeClose, "its button is new to the gate")
        verify(!panel.waitingNotice.visible)
        tryVerify(() => dialog.denyButton.activeFocus, 2000, "Deny has the focus")
        mouseClick(dialog.approveButton)
        compare(Shapes.answers(fake).length, 1, "the half second starts again")
        verify(dialog.bar.reason.indexOf("Wait a moment") === 0, dialog.bar.reason)
        closeDialog(panel)
    }

    function test_other_links_wait_for_the_dialog() { // spec: P4a-R10
        wait(100)
        const shell = createTemporaryObject(shellComponent, tc)
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000)
        shell.requestActivate()
        tryVerify(() => shell.active, 2000)
        const panel = shell.docks.confirmations.content
        panel.pointerSource = hand
        Shapes.answerLists(fake, [crane], [])
        tryVerify(() => panel.list.loaded, 2000)
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: crane.id, focus: true, activate: true}))
        tryVerify(() => panel.dialogPopup.opened, 2000)
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000)
        shell.handleLaunchJson(JSON.stringify({kind: "task", job: "j_0123456789abcdef", focus: true, activate: true}))
        verify(panel.dialog.denyButton.activeFocus, "a task link doesn't pull the focus out of the dialog")
        compare(shell.shownJob, "", "it waits")
        const diagnostics = shell.docks.diagnostics.content
        shell.handleLaunchJson(JSON.stringify({kind: "diagnostics", finding: "F-0a1b2c", focus: true, activate: true}))
        verify(panel.dialog.denyButton.activeFocus, "nor does a link to a finding")
        compare(diagnostics.selectedFinding, "", "it waits too")
        closeDialog(panel)
        tryCompare(shell, "shownJob", "j_0123456789abcdef", 2000, "and runs once the dialog is closed")
        tryCompare(diagnostics, "selectedFinding", "F-0a1b2c", 2000)
    }

    function test_confirm_expired_reads_as_plain_words() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        mouseClick(dialog.denyButton)
        const sent = Shapes.answers(fake)
        fake.respond(sent[0].id, {status: "error", error: {code: "confirm.expired", category: "cancelled",
                                                           message: "Confirmation cf_x expired before it was answered.",
                                                           trace_id: "t", retry: "after_resolve"}})
        compare(dialog.bar.reason, "This confirmation has ended (it expired or was cancelled), so that answer didn't count.")
        verify(dialog.bar.reason.indexOf("confirm.") < 0)
    }

    function test_answered_elsewhere_clears_the_card() { // spec: APP-054
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        fake.emit("confirmations", "event", Shapes.event("answered", Shapes.answeredView(crane, "denied")))
        tryCompare(panel.list.pendingModel, "count", 0)
        compare(panel.cardRepeater.count, 0, "the card is gone")
        tryVerify(() => panel.emptyText.visible, 1000)
        const dialog = panel.dialog
        verify(dialog.stateLine.text.indexOf("Answered in the app at ") === 0, dialog.stateLine.text)
        verify(!dialog.bar.visible, "the open dialog has no buttons now")
        verify(panel.closeDialogButton.visible)
    }

    function test_show_confirmation_says_why_it_cant_open() { // spec: APP-115
        const answered = Shapes.answeredView(Shapes.view({id: "cf_00000000000000b1"}), "approved")
        const panel = makePanel([crane], [answered])
        panel.showConfirmation("cf_00000000000000ff")
        tryVerify(() => panel.banner.visible, 1000)
        verify(panel.banner.text.indexOf("doesn't know that confirmation") >= 0, panel.banner.text)
        verify(!panel.dialogPopup.opened)
        panel.showConfirmation(answered.id)
        verify(panel.banner.text.indexOf("Answered in the app at ") === 0, panel.banner.text)
        verify(!panel.dialogPopup.opened)
        // One asked about before the lists are in waits for them.
        const later = createTemporaryObject(panelComponent, tc)
        later.showConfirmation(crane.id)
        verify(!later.dialogPopup.opened)
        Shapes.answerLists(fake, [crane], [])
        tryVerify(() => later.dialogPopup.opened, 2000, "it opens once they are")
        closeDialog(later)
    }

    // QA-112, APP-115: a request one of the suite's apps made for an action you started in it (a
    // Diagnostics fix) says so in words: "You asked for a Diagnostics fix", "You asked in LILITH
    // Image". What a Diagnostics fix will do is shown alone under "It will:", with no `will` key,
    // wrapped at words; the ids the core reads (`finding`, `fix`) aren't shown. Any other request of
    // an app is shown exactly, a `will` key included, under its action in words; a tool without a
    // name in words is "another action in LILITH Image", its id under the folded "Details", and a
    // spending cap reads "It counts against a spending cap". An agent's request of the same tool is
    // shown exactly. Its history row names the app and the action in words.
    function test_an_apps_own_request_is_in_words_and_an_agents_is_exact() { // spec: QA-112, APP-115
        const will = "Move the orphan to the trash. It moves 1 orphan of the workspace \"Sketchbook\" to the workspace trash."
        const own = Shapes.view({id: "cf_00000000000000d1", tool: "diagnostics.fix", caller_kind: "ui:image",
                                 arguments: {finding: "F-0a1b2c", fix: "orphan_trash", will: will}})
        const agent = Shapes.view({id: "cf_00000000000000d2", tool: "diagnostics.fix", caller_kind: "mcp",
                                   arguments: {finding: "F-0a1b2c", fix: "orphan_trash", will: will}})
        const bare = Shapes.view({id: "cf_00000000000000d4", tool: "asset.trash", caller_kind: "ui:image",
                                  arguments: {path: "C:\\art\\crane.png", will: "Something else."}})
        const unnamed = Shapes.view({id: "cf_00000000000000d5", tool: "comfy.partner_call", caller_kind: "ui:image",
                                     covers: ["confirm", "cap"], arguments: {prompt: "a paper crane"}})
        const done = Shapes.answeredView(Shapes.view({id: "cf_00000000000000d3", tool: "diagnostics.fix",
                                                      caller_kind: "ui:image", arguments: {will: will}}), "denied", "app")
        const doneUnnamed = Shapes.answeredView(Shapes.view({id: "cf_00000000000000d6", tool: "comfy.partner_call",
                                                             caller_kind: "ui:image"}), "approved", "app")
        const willOnly = Shapes.view({id: "cf_00000000000000d7", tool: "asset.trash", caller_kind: "ui:image",
                                      arguments: {will: "Something else."}})
        const panel = makePanel([own, agent, bare, unnamed, willOnly], [done, doneUnnamed])
        compare(panel.cardRepeater.count, 5)
        const cardOf = id => {
            for (let i = 0; i < panel.cardRepeater.count; ++i) {
                if (panel.cardRepeater.itemAt(i).confirmationId === id)
                    return panel.cardRepeater.itemAt(i)
            }
            return null
        }
        const labelled = (card, text) => {
            const walkItem = item => {
                if (item.visible && item.text === text)
                    return true
                for (let n = 0; n < item.children.length; ++n) {
                    if (walkItem(item.children[n]))
                        return true
                }
                return false
            }
            return walkItem(card)
        }
        const unmarked = t => plain(t).replace(/[\u2068\u2069]/g, "")
        const mine = cardOf(own.id)
        compare(mine.whoText, "LILITH Image")
        compare(mine.actionText, "a Diagnostics fix")
        compare(unmarked(mine.actionTitle), "You asked for a Diagnostics fix")
        compare(mine.kindText, "You asked in LILITH Image")
        verify(unmarked(mine.factsLine.text).indexOf("You asked in LILITH Image · Expires in ") === 0, mine.factsLine.text)
        compare(mine.argumentRows.map(r => r.key), ["will"], "the ids aren't shown")
        tryCompare(mine.rowRepeater, "count", 1)
        const row = mine.rowRepeater.itemAt(0)
        verify(!row.keyText.visible, "no will key")
        compare(plain(row.valueText.text), will)
        compare(row.valueText.wrapMode, Text.WrapAtWordBoundaryOrAnywhere)
        verify(labelled(mine, "It will:"))
        verify(!labelled(mine, "Exact action:"))
        verify(!mine.details.visible, "a named action has no details")
        // A path in a fix's `will` that fits on a line is held whole; a longer one breaks only at
        // its separators, never after its drive. The marks are layout only.
        const path = "Add the rules, in the file D:\\art\\sketchbook\\.claude\\settings.json. And a/b."
        compare(ConfirmText.pathBreaks(path, () => true),
                "Add the rules, in the file D:\uFEFF\\\uFEFFart\\\uFEFFsketchbook\\\uFEFF.claude\\\uFEFFsettings.json. And a/\uFEFFb.")
        compare(ConfirmText.pathBreaks(path, () => false),
                "Add the rules, in the file D:\uFEFF\\\u200Bart\\\u200Bsketchbook\\\u200B.claude\\\u200Bsettings.json. And a/b.")
        for (const whole of [true, false])
            compare(ConfirmText.spoken(ConfirmText.pathBreaks(path, () => whole)), path)
        // The dialog shows the same.
        openDialog(panel, own.id)
        const dialogCard = panel.dialog.card
        compare(unmarked(dialogCard.actionTitle), "You asked for a Diagnostics fix")
        compare(dialogCard.argumentRows.map(r => r.key), ["will"])
        closeDialog(panel)
        // An app's request of another tool: its action in words and its exact arguments, a `will`
        // key included.
        const plainOwn = cardOf(bare.id)
        compare(unmarked(plainOwn.actionTitle), "You asked for an asset moved to the trash")
        compare(plainOwn.argumentRows.map(r => r.key), ["path", "will"])
        verify(labelled(plainOwn, "Exact action:"))
        verify(!labelled(plainOwn, "It will:"))
        tryCompare(plainOwn.rowRepeater, "count", 2)
        compare(plain(plainOwn.rowRepeater.itemAt(1).keyText.text), "will")
        // Even when `will` is its first argument: only a Diagnostics fix says "It will:".
        const willFirst = cardOf(willOnly.id)
        compare(willFirst.argumentRows.map(r => r.key), ["will"])
        verify(!willFirst.saysWill)
        verify(labelled(willFirst, "Exact action:"))
        verify(!labelled(willFirst, "It will:"))
        tryCompare(willFirst.rowRepeater, "count", 1)
        verify(willFirst.rowRepeater.itemAt(0).keyText.visible, "its key is shown")
        compare(plain(willFirst.rowRepeater.itemAt(0).keyText.text), "will")
        // A tool without a name in words: another action of the app, its id only under the folded
        // details; over a spending cap, it says so.
        const other = cardOf(unnamed.id)
        compare(other.actionText, "another action in LILITH Image")
        compare(unmarked(other.actionTitle), "You asked for another action in LILITH Image")
        compare(other.kindText, "You asked in LILITH Image. It counts against a spending cap")
        verify(unmarked(other.factsLine.text).indexOf("You asked in LILITH Image. It counts against a spending cap · Expires in ") === 0,
               other.factsLine.text)
        verify(other.details.visible)
        verify(!other.details.expanded, "folded at first")
        compare(other.details.header.text, "Details")
        const shownIds = []
        const collect = item => {
            if (item.visible && typeof item.text === "string" && item.text.indexOf("comfy.partner_call") >= 0)
                shownIds.push(item)
            for (let n = 0; n < item.children.length; ++n)
                collect(item.children[n])
        }
        collect(other)
        compare(shownIds.length, 0, "the id is folded away")
        other.details.header.clicked()
        tryVerify(() => other.details.expanded)
        collect(other)
        compare(shownIds.length, 1, "the id under the details")
        compare(unmarked(shownIds[0].text), "Action id: comfy.partner_call")
        // An agent's request of the same tool: its exact tool, every key, "Agent request".
        const theirs = cardOf(agent.id)
        compare(theirs.whoText, "Claude Code")
        compare(theirs.actionText, "diagnostics.fix")
        compare(unmarked(theirs.actionTitle), "Claude Code asks to run diagnostics.fix")
        compare(theirs.kindText, "Agent request")
        tryCompare(theirs.rowRepeater, "count", 3)
        compare([0, 1, 2].map(i => plain(theirs.rowRepeater.itemAt(i).keyText.text)), ["finding", "fix", "will"])
        verify(labelled(theirs, "Exact action:"))
        verify(!labelled(theirs, "It will:"))
        // The history row of an app's own request names its action in words.
        panel.historyTab.clicked()
        tryCompare(panel.history, "count", 2)
        tryVerify(() => panel.history.itemAtIndex(0) && panel.history.itemAtIndex(1), 2000, "the rows are made")
        const historyRows = [0, 1].map(i => panel.history.itemAtIndex(i))
        compare(historyRows.map(r => r.actionText).sort(), ["a Diagnostics fix", "another action"])
        compare(historyRows.map(r => r.whoText), ["LILITH Image", "LILITH Image"])
    }

    // AI-215, CORE-109: an agent's request never reads as yours, whatever its tool, its arguments
    // or its spending cap: no "You asked" anywhere on its card or its history row.
    function test_an_agents_request_never_says_you_asked() { // spec: APP-115, CORE-109, AI-215
        const will = "Move the orphan to the trash. It moves 1 orphan of the workspace \"Sketchbook\" to the workspace trash."
        const kinds = ["mcp", "assistant", "cli", "ui", "uix:image", "plugin:image"]
        const asks = [{tool: "diagnostics.fix", arguments: {finding: "F-0a1b2c", fix: "orphan_trash", will: will}},
                      {tool: "diagnostics.fix", arguments: {will: will}},
                      {tool: "asset.trash", arguments: {path: "C:\\art\\crane.png"}},
                      {tool: "comfy.partner_call", covers: ["confirm", "cap"], arguments: {prompt: "a paper crane"}},
                      {tool: "comfy.partner_call", covers: ["cap"], arguments: {}}]
        const pending = []
        for (const kind of kinds) {
            for (const ask of asks)
                pending.push(Shapes.view(Object.assign({id: "cf_00000000000001" + String(pending.length).padStart(2, "0"),
                                                        caller_kind: kind}, ask)))
        }
        // One answered request of each kind, each of another tool.
        const history = kinds.map((kind, i) => Shapes.answeredView(Shapes.view(Object.assign(
            {id: "cf_000000000000020" + i, caller_kind: kind}, asks[i % asks.length])), "denied", "app"))
        const panel = makePanel(pending, history)
        compare(panel.cardRepeater.count, pending.length)
        const words = []
        const collect = item => {
            if (typeof item.text === "string" && item.text !== "")
                words.push(String(item.text))
            const a = LilShim.accessibleOf(item)
            if (a && a.name)
                words.push(String(a.name))
            for (let i = 0; i < item.children.length; ++i)
                collect(item.children[i])
        }
        for (let i = 0; i < panel.cardRepeater.count; ++i) {
            const card = panel.cardRepeater.itemAt(i)
            verify(!card.own, card.confirmationId)
            verify(card.actionTitle.indexOf("You asked") < 0, card.actionTitle)
            verify(card.kindText.indexOf("You asked") < 0, card.kindText)
            verify(!card.details.visible, "an agent's tool is shown exactly, not folded away")
            collect(card)
        }
        panel.historyTab.clicked()
        tryCompare(panel.history, "count", history.length)
        for (let i = 0; i < history.length; ++i) {
            tryVerify(() => panel.history.itemAtIndex(i), 2000, "the row is made")
            collect(panel.history.itemAtIndex(i))
        }
        const said = words.filter(t => t.indexOf("You asked") >= 0)
        compare(said, [], "no agent's request reads as yours")
    }

    function test_history_tab_shows_confirmed_via() { // spec: APP-046
        const viaApp = Shapes.answeredView(Shapes.view({id: "cf_00000000000000c1", tool: "one.tool"}), "approved", "app")
        const viaCode = Shapes.answeredView(Shapes.view({id: "cf_00000000000000c2", tool: "two.tool"}), "denied", "claude_code")
        const panel = makePanel([], [viaApp, viaCode])
        panel.historyTab.clicked()
        compare(panel.tab, "history")
        tryCompare(panel.history, "count", 2)
        tryVerify(() => panel.history.itemAtIndex(1), 2000, "the rows are made")
        const first = panel.history.itemAtIndex(0)
        const second = panel.history.itemAtIndex(1)
        verify(first.outcomeText.indexOf("Answered in the app at ") === 0, first.outcomeText)
        verify(second.outcomeText.indexOf("Answered in Claude Code at ") === 0, second.outcomeText)
        verify(second.outcomeText.indexOf("denied") > 0)
        compare(walk.report(panel), [])
        // A live answer goes first.
        const viaNow = Shapes.answeredView(crane, "denied")
        fake.emit("confirmations", "event", Shapes.event("answered", viaNow))
        tryCompare(panel.history, "count", 3)
        compare(panel.list.historyModel.get(0).cid, crane.id)
    }

    // PROTO-2: a history the core can't send (over its line cap, -32603) reaches the panel as the
    // bridge maps it, core.bug; the History tab says it couldn't read, not an empty list.
    function test_history_tab_says_when_it_couldnt_read() { // spec: APP-046, ARCH-025
        failOnWarning(/Binding loop/)
        const panel = createTemporaryObject(panelComponent, tc)
        verify(panel, "the panel")
        const message = "The LILITH core answered with a protocol error (-32603): internal error: the response was too large to send (5242880 bytes; a line holds at most 4194304)"
        for (const c of fake.calls) {
            if (c.kind === "appCall" && c.name === "app/confirmations.list" && !c.answered) {
                c.answered = true
                fake.respond(c.id, c.args.state === "pending" ? Shapes.listAnswer([])
                    : {status: "error", error: {code: "core.bug", category: "bug", message: message,
                                                trace_id: "t_0123456789abcdef", retry: "never"}})
            }
        }
        tryVerify(() => panel.list.error !== null, 2000, "the read failed")
        panel.historyTab.clicked()
        compare(panel.tab, "history")
        verify(panel.history.errorText.indexOf("Couldn't read the past confirmations: ") === 0, panel.history.errorText)
        verify(panel.history.errorText.indexOf("too large to send") > 0, panel.history.errorText)
        verify(panel.history.errorItem.visible, "the words are shown")
        compare(panel.history.errorItem.Accessible.name, panel.history.errorText)
        // Once a read comes in, the words go.
        const lists = () => fake.calls.filter(c => c.name === "app/confirmations.list")
        const before = lists().length
        tryVerify(() => lists().length > before, 3000, "it asks again")
        Shapes.answerLists(fake, [], [])
        tryVerify(() => panel.list.loaded, 3000, "the next read is in")
        compare(panel.history.errorText, "")
        verify(!panel.history.errorItem.visible)
    }

    // ARCH-025: a page ends by bytes too. Every pending page is read before the lists count as in,
    // each row kept once (the cursor is an offset); the history's next page comes on "Show more".
    function test_every_pending_page_is_read_and_history_pages_on_request() { // spec: ARCH-025, APP-046
        const panel = createTemporaryObject(panelComponent, tc)
        verify(panel, "the panel")
        const open = state => fake.calls.filter(c => c.kind === "appCall" && c.name === "app/confirmations.list"
                                                     && !c.answered && c.args.state === state)
        const answer = (state, rows, next) => {
            tryVerify(() => open(state).length === 1, 2000, "a read of " + state)
            const c = open(state)[0]
            c.answered = true
            const r = Shapes.listAnswer(rows)
            if (next)
                r.next_cursor = next
            fake.respond(c.id, r)
            return c
        }
        const old = i => Shapes.answeredView(Shapes.view({id: "cf_000000000000031" + i, tool: "old.tool"}), "approved")
        answer("history", [old(0)], "1")
        const first = answer("pending", [crane], "1")
        verify(!("cursor" in first.args), "the first page has no cursor")
        verify(!panel.list.loaded, "not before every pending page is in")
        // A new confirmation shifted the rows: crane comes again, and is kept once.
        const second = answer("pending", [crane, heron], "")
        compare(second.args.cursor, "1")
        tryVerify(() => panel.list.loaded, 2000, "the lists are in")
        compare(panel.cardRepeater.count, 2, "each pending one once")
        panel.historyTab.clicked()
        tryCompare(panel.history, "count", 1)
        verify(panel.list.historyMore)
        tryVerify(() => panel.history.moreButton && panel.history.moreButton.visible, 2000, "Show more")
        compare(panel.history.moreButton.text, "Show more")
        mouseClick(panel.history.moreButton)
        compare(panel.history.moreButton.text, "Reading more…")
        const more = answer("history", [old(0), old(1)], "")
        compare(more.args.cursor, "1")
        tryCompare(panel.history, "count", 2)
        verify(!panel.list.historyMore, "the last page")
        compare(walk.report(panel), [])
    }

    // ARCH-025: a listed row may come cut. The card shows the cut arguments as the text that came and
    // says so, and a cut list of paths ends with "and more"; the dialog reads the whole confirmation,
    // shows that, and only then can it be approved.
    function test_a_cut_row_shows_cut_and_the_dialog_reads_it_whole() { // spec: ARCH-025, APP-115
        const files = []
        for (let i = 0; i < 100; ++i)
            files.push({path: "projects/p/assets/a" + i + "/", access: "delete"})
        const cutText = '{"script":"' + "x".repeat(4000)
        const listed = Shapes.view({id: "cf_00000000000000c1", tool: "asset.trash", arguments: cutText,
                                    arguments_truncated: true, files: files, files_truncated: true})
        const panel = makePanel([listed])
        const card = panel.cardRepeater.itemAt(0)
        verify(card.argumentsCut)
        verify(card.argumentsCutLine.visible)
        compare(card.argumentsCutLine.text, "Cut: showing the first 4 KB of the request. Review and answer shows all of it.")
        compare(card.argumentRows.length, 1)
        compare(card.argumentRows[0].key, "")
        compare(card.argumentRows[0].text, cutText)
        compare(card.factRows.map(f => f.key), ["files"])
        const touched = card.factItems.itemAt(0)
        compare(touched.objectName, "factFiles")
        compare(plain(touched.headingItem.text), "It touches more than 100 paths:")
        compare(touched.valueItems.count, 10)
        compare(plain(touched.valueItems.itemAt(0).text), "\u2068delete: projects/p/assets/a0/\u2069")
        compare(plain(touched.moreItem.text), "and more: the list came cut, and Review and answer reads all of it.")

        const gets = () => fake.calls.filter(c => c.kind === "appCall" && c.name === "app/confirmation.get")
        openDialog(panel, listed.id)
        const dialog = panel.dialog
        tryVerify(() => gets().length === 1, 2000, "the dialog reads the whole confirmation")
        compare(gets()[0].args, {confirmation_id: listed.id})
        verify(dialog.cut)
        verify(!dialog.approvable)
        verify(!dialog.approveButton.enabled)
        verify(dialog.blockedLine.text.indexOf("Reading the whole request") === 0, dialog.blockedLine.text)
        compare(dialog.card.argumentsCutLine.text, "Cut: showing the first 4 KB of the request. LILITH is reading all of it.")

        const allFiles = []
        for (let i = 0; i < 250; ++i)
            allFiles.push({path: "projects/p/assets/a" + i + "/", access: "delete"})
        const whole = Shapes.view({id: listed.id, tool: "asset.trash", files: allFiles,
                                   arguments: {script: "x".repeat(5000) + " ; the end"}})
        fake.respond(gets()[0].id, {status: "ok", confirmation: whole})
        tryVerify(() => !dialog.cut, 2000, "the whole one is in")
        compare(dialog.card.argumentRows.map(r => r.key), ["script"])
        verify(dialog.card.argumentRows[0].text.endsWith(" ; the end"))
        verify(!dialog.card.argumentsCutLine.visible)
        compare(plain(dialog.card.factItems.itemAt(0).headingItem.text), "It touches 250 paths:")
        compare(plain(dialog.card.factItems.itemAt(0).moreItem.text), "and 240 more")
        verify(!panel.cardRepeater.itemAt(0).argumentsCut, "the panel's card has the whole one too")
        scrollThrough(dialog.scroller)
        tryVerify(() => dialog.approvable, 3000, "approvable once all of the whole one has been seen")
        compare(gets().length, 1, "read once")
        closeDialog(panel)
    }

    // ARCH-025's backstop: a row too large to list comes as a stub of its id and state. The card
    // names it by its id and says it is too large to list, with no action, kind or countdown
    // made up from what it lacks; the dialog reads it whole, and only then can it be approved.
    function test_a_stub_row_is_named_by_its_id_and_the_dialog_reads_it_whole() { // spec: ARCH-025, APP-115
        const stub = {id: "cf_00000000000000c3", state: "pending", row_cut: true}
        const panel = makePanel([stub])
        const card = panel.cardRepeater.itemAt(0)
        verify(card.rowCut)
        compare(plain(card.actionTitle).replace(/[\u2068\u2069]/g, ""), "Request cf_00000000000000c3")
        verify(card.rowCutLine.visible)
        compare(card.rowCutLine.text, "This request is too large to list. Review and answer reads all of it.")
        compare(card.kindText, "")
        compare(card.countdownText, "")
        verify(!card.ranOut, "no expiry is made up")
        compare(card.argumentRows.length, 0)

        const gets = () => fake.calls.filter(c => c.kind === "appCall" && c.name === "app/confirmation.get")
        openDialog(panel, stub.id)
        const dialog = panel.dialog
        tryVerify(() => gets().length === 1, 2000, "the dialog reads the whole confirmation")
        verify(dialog.cut)
        verify(!dialog.approveButton.enabled)
        verify(dialog.blockedLine.text.indexOf("Reading the whole request") === 0, dialog.blockedLine.text)
        const whole = Shapes.view({id: stub.id, tool: "asset.trash", arguments: {note: "n".repeat(70000)}})
        fake.respond(gets()[0].id, {status: "ok", confirmation: whole})
        tryVerify(() => !dialog.cut, 2000, "the whole one is in")
        verify(!dialog.card.rowCut)
        verify(!dialog.card.rowCutLine.visible)
        compare(dialog.card.argumentRows.map(r => r.key), ["note"])
        verify(!panel.cardRepeater.itemAt(0).rowCut, "the panel's card has the whole one too")
        closeDialog(panel)
    }

    // ARCH-025: the whole read comes in pages within the line cap. The dialog follows
    // `next_cursor`, puts `files` and `facts.versions` together, and only then hands the view on
    // and lets Approve on; a page that fails keeps Approve off, and Deny works.
    function test_the_whole_read_follows_its_pages_before_approve() { // spec: ARCH-025, APP-115
        const paths = n => {
            const out = []
            for (let i = 0; i < n; ++i)
                out.push({path: "projects/p/assets/a" + i + "/", access: "delete"})
            return out
        }
        const listed = Shapes.view({id: "cf_00000000000000c4", tool: "asset.trash", files: paths(100),
                                    files_truncated: true})
        const panel = makePanel([listed])
        const gets = () => fake.calls.filter(c => c.kind === "appCall" && c.name === "app/confirmation.get")
        openDialog(panel, listed.id)
        const dialog = panel.dialog
        const all = paths(250)
        const versions = ["1.0.0", "1.0.1", "1.0.2"]
        const pageOf = (files, vers, next) => {
            const out = {status: "ok", confirmation: Shapes.view({id: listed.id, tool: "asset.trash", files: files,
                                                                  facts: {dependents: [], dependents_total: 0,
                                                                          versions: vers}})}
            if (next)
                out.next_cursor = next
            return out
        }
        tryVerify(() => gets().length === 1, 2000, "the first page is read")
        compare(gets()[0].args, {confirmation_id: listed.id})
        fake.respond(gets()[0].id, pageOf(all.slice(0, 200), [], "200"))
        tryVerify(() => gets().length === 2, 2000, "the next page is read")
        compare(gets()[1].args, {confirmation_id: listed.id, cursor: "200"})
        verify(dialog.cut, "not whole before the last page")
        verify(!dialog.approveButton.enabled)
        fake.respond(gets()[1].id, pageOf(all.slice(200), versions.slice(0, 1), "251"))
        tryVerify(() => gets().length === 3, 2000, "the last page is read")
        fake.respond(gets()[2].id, pageOf([], versions.slice(1)))
        tryVerify(() => !dialog.cut, 2000, "the whole one is in")
        compare(plain(dialog.card.factItems.itemAt(0).headingItem.text), "It touches 250 paths:")
        compare(dialog.view.files.length, 250)
        compare(dialog.view.facts.versions, versions)
        scrollThrough(dialog.scroller)
        tryVerify(() => dialog.approvable, 3000, "approvable once the pages are in and seen")
        closeDialog(panel)

        // A page that fails: Approve stays off, Deny works.
        const other = Shapes.view({id: "cf_00000000000000c5", files: paths(100), files_truncated: true})
        const panel2 = makePanel([other], [], undefined)
        const gets2 = () => fake.calls.filter(c => c.kind === "appCall" && c.name === "app/confirmation.get"
                                                   && c.args.confirmation_id === other.id)
        openDialog(panel2, other.id)
        const dialog2 = panel2.dialog
        tryVerify(() => gets2().length === 1, 2000)
        fake.respond(gets2()[0].id, pageOf(all.slice(0, 200), [], "200"))
        tryVerify(() => gets2().length === 2, 2000)
        fake.respond(gets2()[1].id, {status: "error", error: {code: "state.unavailable", category: "transient",
                                                             message: "The core's state database is not available; read it again.",
                                                             trace_id: "t_0123456789abcdef", retry: "safe"}})
        tryVerify(() => dialog2.wholeError !== null, 2000, "the page failed")
        verify(dialog2.cut)
        verify(dialog2.blockedLine.text.indexOf("Couldn't read the whole request") === 0, dialog2.blockedLine.text)
        scrollThrough(dialog2.scroller)
        wait(50)
        verify(!dialog2.approvable)
        mouseClick(dialog2.denyButton)
        const denies = Shapes.answers(fake).filter(c => c.args.confirmation_id === other.id)
        compare(denies.length, 1, "Deny works")
        compare(denies[0].args.answer, "deny")
    }

    function test_a_failed_whole_read_keeps_approve_off_and_deny_works() { // spec: ARCH-025, APP-115
        const listed = Shapes.view({id: "cf_00000000000000c2", arguments: '{"a":"' + "y".repeat(4000),
                                    arguments_truncated: true})
        const panel = makePanel([listed])
        openDialog(panel, listed.id)
        const dialog = panel.dialog
        const gets = () => fake.calls.filter(c => c.kind === "appCall" && c.name === "app/confirmation.get")
        tryVerify(() => gets().length === 1, 2000, "the dialog reads the whole confirmation")
        fake.respond(gets()[0].id, {status: "error", error: {code: "state.unavailable", category: "transient",
                                                            message: "The core's state database is not available; read it again.",
                                                            trace_id: "t_0123456789abcdef", retry: "safe"}})
        tryVerify(() => dialog.wholeError !== null, 2000, "the read failed")
        verify(dialog.blockedLine.text.indexOf("Couldn't read the whole request") === 0, dialog.blockedLine.text)
        verify(dialog.blockedLine.text.indexOf("state database") > 0, dialog.blockedLine.text)
        scrollThrough(dialog.scroller)
        wait(50)
        verify(!dialog.approvable)
        mouseClick(dialog.denyButton)
        compare(Shapes.answers(fake).length, 1, "Deny works")
        compare(Shapes.answers(fake)[0].args.answer, "deny")
    }

    // N-1: a long message wraps above the rows the tab still holds, never over them.
    function test_a_long_read_error_sits_above_the_history_rows() { // spec: APP-046
        failOnWarning(/Binding loop/)
        const viaApp = Shapes.answeredView(Shapes.view({id: "cf_00000000000000e1", tool: "one.tool"}), "approved", "app")
        const panel = makePanel([], [viaApp])
        panel.width = 320
        panel.historyTab.clicked()
        tryCompare(panel.history, "count", 1)
        // A resync reads the lists again, and that read fails: the rows stay, with the words.
        fake.emit("confirmations", "resync_required", null)
        const words = "the core couldn't send the list. ".repeat(12)
        for (const c of fake.calls) {
            if (c.kind === "appCall" && c.name === "app/confirmations.list" && !c.answered) {
                c.answered = true
                fake.respond(c.id, {status: "error", error: {code: "core.bug", category: "bug", message: words,
                                                             trace_id: "t_0123456789abcdef", retry: "never"}})
            }
        }
        tryVerify(() => panel.history.errorText !== "", 2000, "the read failed")
        const line = panel.history.errorItem
        tryVerify(() => line.lineCount > 2, 2000, "the words wrap")
        verify(line.height >= line.contentHeight, line.height + " < " + line.contentHeight)
        const header = panel.history.headerItem
        tryVerify(() => panel.history.itemAtIndex(0), 2000, "the row is there")
        const row = panel.history.itemAtIndex(0)
        verify(row.y >= header.y + header.height, "row at " + row.y + ", words end at " + (header.y + header.height))
        verify(header.height >= line.contentHeight)
    }

    function test_expiry_countdown() { // spec: APP-115
        const soon = Shapes.view({id: "cf_00000000000000d1", expires_at: Shapes.iso(Date.now() + 2500)})
        const panel = makePanel([soon])
        openDialog(panel, soon.id)
        const dialog = panel.dialog
        verify(/^Expires in 0:0\d$/.test(dialog.card.countdownText), dialog.card.countdownText)
        tryVerify(() => dialog.card.ranOut, 5000, "it runs out")
        compare(dialog.card.countdownText, "")
        verify(!dialog.bar.live, "no answer once it has run out")
        verify(dialog.stateLine.text.indexOf("run out of time") >= 0, dialog.stateLine.text)
    }

    function test_an_event_can_never_undo_an_ending() { // spec: APP-054
        const panel = makePanel([crane])
        fake.emit("confirmations", "event", Shapes.event("answered", Shapes.answeredView(crane, "approved")))
        fake.emit("confirmations", "event", Shapes.event("pending", crane))
        compare(panel.list.pendingModel.count, 0)
        compare(panel.list.view(crane.id).state, "approved")
    }

    function test_a_resync_reads_again_and_ready_alone_never_does() { // spec: APP-033
        const panel = makePanel([crane])
        const count = () => fake.calls.filter(c => c.name === "app/confirmations.list").length
        const before = count()
        fake.connection = "reconnecting"
        fake.connection = "ready"
        compare(count(), before, "ready reads nothing")
        fake.emit("confirmations", "resync_required", null)
        compare(count(), before + 2)
        verify(!panel.list.loaded, "answers wait for the read")
        // An event during the read is held, and wins over the read's older row.
        fake.emit("confirmations", "event", Shapes.event("answered", Shapes.answeredView(crane, "denied")))
        Shapes.answerLists(fake, [crane], [])
        tryVerify(() => panel.list.loaded)
        compare(panel.list.view(crane.id).state, "denied")
        compare(panel.list.pendingModel.count, 0)
    }

    function test_a_load_that_failed_retries_and_says_so() { // spec: APP-033
        const panel = createTemporaryObject(panelComponent, tc)
        const lists = () => fake.calls.filter(c => c.name === "app/confirmations.list")
        fake.respond(lists()[0].id, {status: "error", error: {code: "core.unreachable", category: "transient",
                                                              message: "The core isn't reachable.", trace_id: "t", retry: "safe"}})
        verify(panel.emptyText.text.indexOf("isn't reachable") >= 0, panel.emptyText.text)
        const before = lists().length
        tryVerify(() => lists().length > before, 3000, "it asks again")
        Shapes.answerLists(fake, [], [])
        tryVerify(() => panel.list.loaded)
    }

    function test_the_dialog_answers_one_confirmation_then_another() { // spec: APP-044
        const next = Shapes.view({id: "cf_00000000000000a4", tool: "next.tool"})
        const capOne = Shapes.view({id: "cf_00000000000000a5", covers: ["cap"], cap: [Shapes.capHit()]})
        const capTwo = Shapes.view({id: "cf_00000000000000a6", covers: ["cap"], cap: [Shapes.capHit()]})
        const panel = makePanel([crane, next, capOne, capTwo])
        openDialog(panel, crane.id)
        mouseClick(panel.dialog.denyButton)
        const sent = Shapes.answers(fake)
        fake.respond(sent[0].id, Shapes.answerResult(Shapes.answeredView(crane, "denied")))
        closeDialog(panel)
        openDialog(panel, next.id)
        verify(panel.dialog.bar.live, "the first answer doesn't hold the next one's buttons")
        compare(panel.dialog.card.actionText, "next.tool")
        closeDialog(panel)
        // The same for two caps, whose prompt the dialog keeps.
        openDialog(panel, capOne.id)
        tryVerify(() => panel.dialog.capPrompt.bar.inFront, 2000)
        wait(550)
        mouseClick(panel.dialog.capPrompt.allowOnceButton)
        const third = Shapes.answers(fake)[1]
        compare(third.args.confirmation_id, capOne.id)
        fake.respond(third.id, Shapes.answerResult(Shapes.answeredView(capOne, "approved")))
        closeDialog(panel)
        openDialog(panel, capTwo.id)
        verify(panel.dialog.capPrompt.visible, "the next cap's prompt shows")
        verify(panel.dialog.capPrompt.bar.live)
        closeDialog(panel)
    }

    // A refused workspace or a failed start doesn't clear by itself, and what clears it is on the
    // banner behind the dim: Close is the way there, and closing answers nothing.
    function test_close_is_the_way_out_while_the_core_is_away() { // spec: APP-034, APP-044
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        const line = dialog.bar.reasonLine
        verify(!panel.closeDialogButton.visible, "a pending dialog is answered, not closed")

        fake.connection = "reconnecting"
        tryVerify(() => panel.closeDialogButton.visible, 1000)
        verify(line.text.indexOf("come back") >= 0, "this one does clear by itself: " + line.text)

        fake.connection = "unavailable"
        tryVerify(() => line.text.indexOf("banner") >= 0, 1000, line.text)
        // A floating panel's popup is in its own window; the banner is always in the main one.
        verify(line.text.indexOf("the banner in the main LILITH window") >= 0, line.text)
        verify(line.text.indexOf("come back") < 0, "no promise: " + line.text)
        verify(panel.closeDialogButton.visible)
        verify(!dialog.denyButton.enabled && !dialog.approveButton.enabled)
        tryVerify(() => panel.closeDialogButton.y >= dialog.y + dialog.height, 1000, "laid out under the dialog")

        const calls = fake.calls.length
        mouseClick(panel.closeDialogButton)
        tryVerify(() => !panel.dialogPopup.visible, 2000, "closed")
        compare(Shapes.answers(fake).length, 0, "closing answers nothing")
        compare(fake.calls.length, calls, "and asks nothing of the core")
        compare(panel.list.view(crane.id).state, "pending")
        compare(panel.list.pendingModel.count, 1, "it stays waiting")

        fake.connection = "ready"
        openDialog(panel, crane.id)
        verify(!panel.closeDialogButton.visible, "and the dialog is back to being answered")
        verify(panel.dialog.denyButton.enabled)
        closeDialog(panel)
    }

    // The words send the person to the banner: the modal doesn't come straight back. What waits shows
    // when the core is back, and a person's own click on a card still opens that one.
    function test_closing_while_the_core_is_away_holds_whats_waiting() { // spec: APP-034, APP-044
        const two = Shapes.view({id: "cf_00000000000000b2", arguments: {path: "C:\\two"}})
        const three = Shapes.view({id: "cf_00000000000000b3", arguments: {path: "C:\\three"}})
        const panel = makePanel([crane, two, three])
        openDialog(panel, crane.id)
        panel.showConfirmation(two.id)
        compare(panel.waitingCount, 1)
        verify(panel.waitingNotice.text.indexOf("core is back") < 0, panel.waitingNotice.text)

        fake.connection = "unavailable"
        tryVerify(() => panel.waitingNotice.text.indexOf("core is back") >= 0, 1000, panel.waitingNotice.text)
        closeDialog(panel)
        wait(100)
        verify(!panel.dialogPopup.visible, "the next one waits for the core")
        compare(panel.dialog.confirmationId, "")
        compare(panel.waitingCount, 1)

        // A link the shell held for the open dialog, or a new one, called as the shell calls it: (id, focus).
        panel.showConfirmation(three.id, true)
        wait(100)
        verify(!panel.dialogPopup.visible, "a link waits too")
        compare(panel.waitingCount, 2)

        // A person's own click.
        let cardOf = id => {
            for (let i = 0; i < panel.cardRepeater.count; ++i) {
                if (panel.cardRepeater.itemAt(i).cid === id)
                    return panel.cardRepeater.itemAt(i)
            }
            return null
        }
        mouseClick(cardOf(crane.id).reviewButton)
        tryVerify(() => panel.dialogPopup.opened, 2000, "a person's own click opens it")
        compare(panel.dialog.confirmationId, crane.id)
        compare(panel.waitingCount, 2)
        closeDialog(panel)
        wait(100)
        verify(!panel.dialogPopup.visible, "and closing it holds the rest again")

        fake.connection = "ready"
        tryVerify(() => panel.dialogPopup.opened, 2000, "the core is back: the next one shows")
        compare(panel.dialog.confirmationId, two.id)
        compare(panel.waitingCount, 1)
        closeDialog(panel)
        tryVerify(() => panel.dialogPopup.opened, 2000, "and the one after it, as usual")
        compare(panel.dialog.confirmationId, three.id)
        closeDialog(panel)
        compare(Shapes.answers(fake).length, 0)
    }

    // The usual way into an outage: an answer fails as the core goes.
    function test_an_answer_that_fails_as_the_core_goes_leaves_no_stale_words() { // spec: APP-034, APP-044
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        const line = dialog.bar.reasonLine
        const lost = {status: "error", error: {code: "core.unreachable", message: "The core isn't reachable."}}
        mouseClick(dialog.denyButton)
        let sent = Shapes.answers(fake)
        compare(sent.length, 1)
        fake.connection = "reconnecting"
        fake.respond(sent[0].id, lost)
        tryVerify(() => !dialog.bar.busy, 1000)
        verify(line.text.indexOf("the buttons come back") >= 0, "what is true now: " + line.text)

        fake.connection = "ready"
        tryCompare(line, "text", "", 1000, "the failure is old news")
        compare(dialog.bar.reason, "")

        // A failure with the core still there stays until the next try.
        wait(550)
        mouseClick(dialog.denyButton)
        sent = Shapes.answers(fake)
        compare(sent.length, 2)
        fake.respond(sent[1].id, lost)
        tryVerify(() => !dialog.bar.busy, 1000)
        compare(line.text, "The core isn't reachable.")
        closeDialog(panel)
    }

    function test_the_long_words_fit_the_room_kept_for_them() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const line = panel.dialog.bar.reasonLine
        panel.dialog.bar.refuse("reenter", "Approve")
        verify(line.text.indexOf("just came on") > 0, line.text)
        tryVerify(() => line.lineCount <= 2, 1000, line.lineCount + ": " + line.text)
        panel.dialog.bar.reason = ""
        fake.connection = "unavailable"
        tryVerify(() => line.text.indexOf("banner") >= 0, 1000)
        tryVerify(() => line.lineCount <= 2, 1000, line.lineCount + ": " + line.text)
        closeDialog(panel)
    }

    // Coming to the front is the native gate's (pointer_gate's FrontGained replays). Qt delivers its
    // activation after the click that caused it, so a new button here would cost that click its words.
    // Measured, offscreen: focus goes to a floating window, then out of the app from there. Qt sends
    // activeChanged only to the old and the new focus window, so a binding in the main window keeps
    // saying it is active. That's why the bar decides by Windows' front on Windows.
    function test_window_active_goes_stale_through_a_floating_window() { // spec: P4a-R10
        const probe = createTemporaryObject(activeProbe, tc)
        verify(probe.seen)
        const float = createTemporaryObject(floatWindow, null, {transientParent: tc.Window.window})
        float.requestActivate()
        tryVerify(() => float.active, 2000, "the float has the focus")
        const other = createTemporaryObject(otherWindow, null)
        other.requestActivate()
        tryVerify(() => other.active, 2000, "another window has the focus")
        verify(!tc.Window.window.active, "the test's window isn't active")
        verify(probe.seen, "but a binding to Window.active still says it is")
    }

    // On Windows the bar asks Windows: in front, and half a second from its window's last coming
    // to the front, whatever `Window.active` says.
    function test_on_windows_the_bar_decides_by_windows_front() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        const bar = dialog.bar
        const windows = createTemporaryObject(windowsFront, tc)
        bar.frontSource = windows
        bar.useNativeFront = true
        verify(bar.inFront, "Qt says in front")
        windows.front = false
        mouseClick(dialog.denyButton)
        compare(Shapes.answers(fake).length, 0, "Windows says another window is in front")
        verify(bar.reason.indexOf("Bring this window") === 0, bar.reason)
        windows.front = true
        windows.gained = ConfirmInput.nowMs()
        mouseClick(dialog.denyButton)
        compare(Shapes.answers(fake).length, 0, "it just came to the front, by Windows")
        verify(bar.reason.indexOf("Wait a moment") === 0, bar.reason)
        wait(550)
        mouseClick(dialog.denyButton)
        compare(Shapes.answers(fake).length, 1, "half a second on, it answers")
        compare(Shapes.answers(fake)[0].args.answer, "deny")
        closeDialog(panel)
    }

    function test_coming_to_the_front_leaves_the_button_as_it_is() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const other = createTemporaryObject(otherWindow, null)
        other.requestActivate()
        tryVerify(() => other.active && !panel.dialog.bar.inFront, 2000, "another window is in front")
        const before = hand.watches
        tc.Window.window.requestActivate()
        tryVerify(() => panel.dialog.bar.inFront, 2000)
        compare(hand.watches, before, "the native gate starts again, not QML")
        closeDialog(panel)
    }

    // So a person's ordinary clicks elsewhere go past no filter: the panel loads at the shell's start.
    function test_only_a_button_on_screen_is_watched() { // spec: P4a-R10
        const capped = Shapes.view({id: "cf_00000000000000e3", covers: ["cap"], cap: [Shapes.capHit()]})
        const panel = makePanel([crane, capped])
        compare(hand.live.length, 0, "the dialog is closed")
        openDialog(panel, crane.id)
        compare(hand.live.length, 1, "Approve")
        closeDialog(panel)
        compare(hand.live.length, 0, "closed again")
        openDialog(panel, capped.id)
        compare(hand.live.length, 2, "Allow once and Raise")
        closeDialog(panel)
        tryCompare(hand, "live", [], 1000, "and closed")
    }

    function test_a_rest_doesnt_survive_the_buttons_going_off_and_on() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const before = hand.watches
        fake.connection = "reconnecting"
        tryVerify(() => !panel.dialog.approveButton.enabled, 1000)
        compare(hand.watches, before, "going off is nothing to the gate")
        fake.connection = "ready"
        tryVerify(() => panel.dialog.approveButton.enabled, 1000)
        verify(hand.watches > before, "coming back is a new button to the gate")
        closeDialog(panel)
    }

    function test_the_keyboard_comes_back_to_deny_after_an_outage() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        tryVerify(() => dialog.denyButton.activeFocus, 2000)
        fake.connection = "reconnecting"
        tryVerify(() => !dialog.denyButton.activeFocus, 1000, "it can't hold it while off")
        fake.connection = "ready"
        tryVerify(() => dialog.denyButton.activeFocus, 1000, "it has it back")
        verify(!dialog.approveButton.activeFocus)
        wait(550)
        keyClick(Qt.Key_Return)
        const sent = Shapes.answers(fake)
        compare(sent.length, 1, "Enter works with no Tab first")
        compare(sent[0].args.answer, "deny")
        fake.respond(sent[0].id, Shapes.answerResult(Shapes.answeredView(crane, "denied")))
        closeDialog(panel)
    }

    function test_the_keyboard_comes_back_to_cancel_from_the_amount_field() { // spec: P4a-R10
        const capped = Shapes.view({id: "cf_00000000000000e2", covers: ["cap"], cap: [Shapes.capHit()]})
        const panel = makePanel([capped])
        openDialog(panel, capped.id)
        const prompt = panel.dialog.capPrompt
        const field = prompt.raises.itemAt(0).field
        field.forceActiveFocus()
        verify(field.activeFocus)
        fake.connection = "reconnecting"
        tryVerify(() => !field.activeFocus, 1000)
        fake.connection = "ready"
        tryVerify(() => field.activeFocus, 1000, "the field has it back, where it was")
        verify(!prompt.allowOnceButton.activeFocus)

        // Close held it during the outage, and Close has gone: Cancel, never Allow once.
        fake.connection = "reconnecting"
        tryVerify(() => panel.closeDialogButton.visible, 1000)
        panel.closeDialogButton.forceActiveFocus()
        fake.connection = "ready"
        tryVerify(() => prompt.cancelButton.activeFocus, 1000)
        verify(!prompt.allowOnceButton.activeFocus)
        closeDialog(panel)
    }

    function test_the_keyboard_goes_to_deny_when_close_held_it() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        fake.connection = "reconnecting"
        tryVerify(() => panel.closeDialogButton.visible, 1000)
        panel.closeDialogButton.forceActiveFocus()
        verify(panel.closeDialogButton.activeFocus)
        fake.connection = "ready"
        tryVerify(() => dialog.denyButton.activeFocus, 1000)
        verify(!dialog.approveButton.activeFocus)
        closeDialog(panel)
    }

    function test_the_keyboard_is_left_alone_when_it_is_elsewhere() { // spec: P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        // On something else in the dialog.
        dialog.approveButton.forceActiveFocus()
        verify(dialog.approveButton.activeFocus)
        dialog.focusDenyIfLost()
        verify(dialog.approveButton.activeFocus, "it stays on what has it")

        // Another window has the keyboard.
        fake.connection = "reconnecting"
        tryVerify(() => panel.closeDialogButton.visible, 1000)
        panel.closeDialogButton.forceActiveFocus()
        const other = createTemporaryObject(otherWindow, null)
        other.requestActivate()
        tryVerify(() => other.active && !dialog.bar.inFront, 2000, "another window is in front")
        fake.connection = "ready"
        tryVerify(() => dialog.denyButton.enabled, 1000)
        wait(50)
        tc.Window.window.requestActivate()
        tryVerify(() => dialog.bar.inFront, 2000)
        verify(!dialog.denyButton.activeFocus, "nothing was taken while it was away")
        closeDialog(panel)
    }

    // An answer that is out holds the buttons off, whatever the core does meanwhile.
    function test_an_answer_out_holds_the_buttons_across_an_outage() { // spec: APP-034, P4a-R10
        const panel = makePanel([crane])
        openDialog(panel, crane.id)
        const dialog = panel.dialog
        mouseClick(dialog.denyButton)
        const sent = Shapes.answers(fake)
        compare(sent.length, 1)
        verify(!dialog.denyButton.enabled && !dialog.approveButton.enabled, "off with the answer out")
        fake.connection = "reconnecting"
        tryVerify(() => !dialog.bar.connected, 1000)
        fake.connection = "ready"
        tryVerify(() => dialog.bar.connected, 1000)
        verify(!dialog.denyButton.enabled && !dialog.approveButton.enabled, "the core back doesn't free them")
        fake.respond(sent[0].id, {status: "error", error: {code: "core.busy", message: "busy"}})
        tryVerify(() => dialog.denyButton.enabled && dialog.approveButton.enabled, 1000, "the failed answer does")
        closeDialog(panel)
    }

    function test_the_dialog_passes_the_accessibility_walk() { // spec: APP-156
        const capped = Shapes.view({id: "cf_00000000000000e1", covers: ["cap"], cap: [Shapes.capHit()]})
        const panel = makePanel([crane, capped])
        openDialog(panel, crane.id)
        compare(walk.report(panel.dialogPopup.contentItem), [])
        verify(walk.interactiveCount(panel.dialogPopup.contentItem) >= 2)
        closeDialog(panel)
        openDialog(panel, capped.id)
        compare(walk.report(panel.dialogPopup.contentItem), [])
        closeDialog(panel)
    }

    // The isolates and first strong marks lay out what is drawn; what UI Automation reads has none.
    function test_no_accessible_name_holds_a_layout_mark() { // spec: APP-156, P4a-R8
        const named = Shapes.view({id: "cf_00000000000000e5", tool: "א.tool", caller_kind: "ב", project: "ג 100"})
        const panel = makePanel([crane, named])
        const found = []
        const check = root => {
            const visit = item => {
                const name = LilShim.accessibleOf(item).name || ""
                if (/[‎⁨⁩]/.test(name))
                    found.push(name)
                for (let i = 0; i < item.children.length; ++i)
                    visit(item.children[i])
            }
            visit(root)
        }
        check(panel)
        openDialog(panel, named.id)
        check(panel.dialogPopup.contentItem)
        closeDialog(panel)
        compare(found, [], "names with a layout mark")
    }

    // The dialog is where the panel is: a floated panel's dialog opens in its float, whose front is
    // the one Windows reports, with the cap prompt and the waiting notice in it.
    function test_a_floated_panels_dialog_opens_in_its_float() { // spec: P4a-R10
        wait(100)
        const shell = createTemporaryObject(shellComponent, tc)
        verify(shell)
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000)
        tryVerify(() => shell.layoutSettled, 5000)
        const dock = shell.docks.confirmations
        tryVerify(() => dock.content, 5000)
        wait(50)
        dock.setAsCurrentTab()
        const panel = dock.content
        panel.pointerSource = hand
        const capped = Shapes.view({id: "cf_00000000000000e4", covers: ["cap"], cap: [Shapes.capHit()]})
        Shapes.answerLists(fake, [crane, capped], [])
        tryVerify(() => panel.list.loaded, 2000)
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell, 5000,
                  "the panel floats in its own window")
        panel.showConfirmation(capped.id)
        tryVerify(() => panel.dialogPopup.opened, 2000)
        compare(panel.dialog.Window.window, panel.Window.window, "the dialog is in the float")
        compare(panel.dialog.capPrompt.Window.window, panel.Window.window, "and its cap prompt")
        compare(panel.dialog.approveButton.Window.window, panel.Window.window, "and Approve")
        // The modal dim is over the float too: it shares the popup's overlay, in the float's content.
        const popupItem = panel.dialogPopup.background.parent
        const overlay = popupItem.parent
        verify(overlay.parent === panel.Window.window.contentItem, "the popup is in the float's overlay")
        verify(overlay.children.some(c => c !== popupItem && c.visible && c.color !== undefined
                                          && Qt.colorEqual(c.color, Qt.rgba(0, 0, 0, 0.5))), "and so is its dim")
        panel.showConfirmation(crane.id)
        verify(panel.waitingNotice.visible)
        compare(panel.waitingNotice.Window.window, panel.Window.window, "and the waiting notice")
        panel.dialogPopup.close()
        tryVerify(() => panel.dialogPopup.opened, 2000, "the next one opens")
        panel.dialogPopup.close()
        tryVerify(() => !panel.dialogPopup.visible, 2000)
        // Docked again: back in the main window.
        dock.isFloating = false
        tryVerify(() => !dock.isFloating && panel.Window.window === shell, 5000, "docked again")
        panel.showConfirmation(crane.id)
        tryVerify(() => panel.dialogPopup.opened, 2000)
        compare(panel.dialog.Window.window, shell, "the dialog is in the main window")
        panel.dialogPopup.close()
        tryVerify(() => !panel.dialogPopup.visible, 2000)
    }

    // Two links before the layout has settled: a target that asks for the focus (resolved once laid
    // out, then the browser's and the Inspector's) and a confirmation (held until then). The
    // confirmation's dialog ends with the focus, also when the target's answer comes while it is open.
    function test_a_held_confirm_link_keeps_the_focus_over_home_at_settle() { // spec: P4a-R10, P4a-R21
        wait(100)
        const shell = createTemporaryObject(shellComponent, tc)
        verify(shell)
        verify(!shell.layoutSettled)
        const callsBefore = fake.calls.length
        shell.handleLaunchJson(JSON.stringify({kind: "target", target: "C:\art\crane.png", intent: "open",
                                               focus: true, activate: true}))
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: crane.id, focus: true, activate: true}))
        shell.visible = true
        shell.requestActivate()
        const panel = shell.docks.confirmations.content
        panel.pointerSource = hand
        Shapes.answerLists(fake, [crane], [])
        tryVerify(() => shell.layoutSettled, 5000, "the layout settles")
        tryVerify(() => panel.dialogPopup.opened, 3000, "the held link opens the dialog")
        tryVerify(() => shell.active, 2000)
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000, "Deny has the focus")
        wait(200)
        verify(panel.dialog.denyButton.activeFocus, "and keeps it")
        verify(!shell.docks.home.panelHasFocus, "Home didn't take it")
        // The target is resolved once the layout has settled; its answer moves no keyboard.
        const resolve = fake.calls.slice(callsBefore).filter(c => c.name === "ref.resolve")
        compare(resolve.length, 1, "the target is resolved")
        // `ref.resolve`'s answer for a file outside the workspace (CoreShapes.resolvedOutside).
        fake.respond(resolve[0].id, {status: "ok", structured: {kind: "outside", read_only: false, redirected_from: []},
                                     artifacts: [], summary_text: ""})
        wait(200)
        verify(panel.dialog.denyButton.activeFocus, "Deny keeps the focus")
        compare(shell.docks.inspector.content.opened.kind, "outside", "the target is in the Inspector's note all the same")
        closeDialog(panel)
        shell.destroy()
    }

    // The shell laid out and in front, with the panel's lists in.
    function settledShell() {
        wait(100)
        const shell = createTemporaryObject(shellComponent, tc)
        verify(shell)
        shell.visible = true
        tryVerify(() => shell.layoutSettled, 5000, "the layout settles")
        shell.requestActivate()
        tryVerify(() => shell.active, 2000)
        const panel = shell.docks.confirmations.content
        panel.pointerSource = hand
        Shapes.answerLists(fake, [crane], [])
        tryVerify(() => panel.list.loaded, 2000)
        return shell
    }

    // A confirm link with no focus to a closed panel, with the keyboard elsewhere: the dialog takes the
    // keyboard whatever the link asked (P4a-R10), so the panel opens and Deny has it.
    function test_a_no_focus_confirm_link_opens_a_closed_panel_with_deny_focused() { // spec: P4a-R10, APP-065
        const shell = settledShell()
        const dock = shell.docks.confirmations
        const panel = dock.content
        dock.forceClose()
        tryVerify(() => !dock.isOpen, 2000)
        shell.docks.hardware.focusPanel()
        tryVerify(() => shell.docks.hardware.panelHasFocus, 2000, "the keyboard is in Hardware")
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: crane.id, focus: false, activate: false}))
        tryVerify(() => panel.dialogPopup.opened, 3000, "the dialog opens")
        verify(dock.isOpen, "the panel opened")
        compare(OpenPrompts.count, 1)
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000, "Deny has the keyboard")
        closeDialog(panel)
        shell.destroy()
    }

    // A no-focus confirm link to a floated panel that is already open: its dialog takes the keyboard,
    // so its window is made active (P4a-R10).
    function test_a_no_focus_confirm_link_activates_an_open_floated_panel() { // spec: P4a-R10
        const shell = settledShell()
        const dock = shell.docks.confirmations
        const panel = dock.content
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell && panel.visible, 5000,
                  "the panel floats, open")
        const float = panel.Window.window
        shell.requestActivate()
        tryVerify(() => shell.active, 2000)
        shell.docks.hardware.focusPanel()
        tryVerify(() => shell.docks.hardware.panelHasFocus, 2000, "the keyboard is in Hardware")
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: crane.id, focus: false, activate: false}))
        tryVerify(() => panel.dialogPopup.opened, 3000, "the dialog opens")
        // Qt calls the float active with the main window (a window's transient family), so the proof
        // is the keyboard: Deny has it only once the float is the focus window.
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000, "Deny has the keyboard")
        verify(float.activeFocusItem === panel.dialog.denyButton, "in the float")
        closeDialog(panel)
        dock.isFloating = false
        tryVerify(() => panel.Window.window === shell, 5000)
        shell.destroy()
    }

    // A no-focus link that opens no dialog (an id the core doesn't know) leaves a closed panel closed
    // and the keyboard where it was (APP-065).
    function test_a_no_focus_link_to_an_unknown_id_leaves_the_panel_closed() { // spec: APP-065
        const shell = settledShell()
        const dock = shell.docks.confirmations
        dock.forceClose()
        tryVerify(() => !dock.isOpen, 2000)
        shell.docks.jobs.setAsCurrentTab()
        shell.docks.jobs.focusPanel()
        tryVerify(() => shell.docks.jobs.panelHasFocus, 2000, "the keyboard is in Jobs")
        const holder = shell.activeFocusItem
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: "cf_00000000000000ff", focus: false, activate: false}))
        wait(300)
        verify(!dock.isOpen, "Confirmations stays closed")
        verify(shell.docks.jobs.panelHasFocus && shell.activeFocusItem === holder, "Jobs keeps the keyboard")
        compare(OpenPrompts.count, 0)
        shell.destroy()
    }

    // The core away, the list loaded but old, and a no-focus link for an id it doesn't have yet: the
    // panel waits for the core, so it opens, and the dialog shows there once the core is back.
    function test_a_no_focus_link_while_the_core_is_away_opens_the_panel() { // spec: P4a-R10
        const shell = settledShell()
        const dock = shell.docks.confirmations
        const panel = dock.content
        dock.forceClose()
        tryVerify(() => !dock.isOpen, 2000)
        shell.docks.jobs.setAsCurrentTab()
        shell.docks.jobs.focusPanel()
        tryVerify(() => shell.docks.jobs.panelHasFocus, 2000)
        fake.connection = "reconnecting"
        const later = Shapes.view({id: "cf_00000000000000e7"})
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: later.id, focus: false, activate: false}))
        fake.emit("confirmations", "event", Shapes.event("pending", later))
        fake.connection = "ready"
        tryVerify(() => panel.dialogPopup.opened, 3000, "the dialog opens once the core is back")
        verify(dock.isOpen, "in the panel, which opened")
        compare(panel.dialog.confirmationId, later.id)
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000, "Deny has the keyboard")
        closeDialog(panel)
        shell.destroy()
    }

    // A floated panel whose list is being read again: the link's dialog comes later, and its window is
    // made active then.
    function test_a_late_dialog_in_a_floated_panel_gets_the_keyboard() { // spec: P4a-R10
        const shell = settledShell()
        const dock = shell.docks.confirmations
        const panel = dock.content
        dock.isFloating = true
        tryVerify(() => dock.isFloating && panel.Window.window && panel.Window.window !== shell && panel.visible, 5000,
                  "the panel floats, open")
        const float = panel.Window.window
        shell.requestActivate()
        tryVerify(() => shell.active, 2000)
        shell.docks.hardware.focusPanel()
        tryVerify(() => shell.docks.hardware.panelHasFocus, 2000)
        fake.emit("confirmations", "resync_required", {})
        tryVerify(() => !panel.list.loaded, 2000, "the list is read again")
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: crane.id, focus: false, activate: false}))
        verify(!panel.dialogPopup.visible, "no dialog yet")
        Shapes.answerLists(fake, [crane], [])
        tryVerify(() => panel.dialogPopup.opened, 3000, "the dialog opens")
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000, "Deny has the keyboard")
        verify(float.activeFocusItem === panel.dialog.denyButton, "in the float")
        closeDialog(panel)
        dock.isFloating = false
        tryVerify(() => panel.Window.window === shell, 5000)
        shell.destroy()
    }

    // Opening the panel while its dialog is open leaves the keyboard on the dialog.
    function test_showing_the_panel_under_its_dialog_keeps_deny_focused() { // spec: P4a-R10
        const shell = settledShell()
        const panel = shell.docks.confirmations.content
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: crane.id, focus: true, activate: true}))
        tryVerify(() => panel.dialogPopup.opened, 3000, "the dialog opens")
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000, "Deny has the keyboard")
        shell.showPanel("confirmations")
        wait(100)
        verify(panel.dialog.denyButton.activeFocus, "Deny keeps it: " + shell.activeFocusItem)
        closeDialog(panel)
        shell.destroy()
    }

    function test_app_wide_shortcuts_stay_quiet_under_the_dialog() { // spec: P4a-R10, APP-011
        wait(100)
        const shell = createTemporaryObject(shellComponent, tc)
        verify(shell)
        shell.visible = true
        tryVerify(() => shell.docks.home.content && shell.docks.home.content.width > 0, 5000)
        tryVerify(() => shell.layoutSettled, 5000)
        shell.requestActivate()
        tryVerify(() => shell.active, 2000)
        const panel = shell.docks.confirmations.content
        panel.pointerSource = hand
        Shapes.answerLists(fake, [crane], [])
        tryVerify(() => panel.list.loaded, 2000)
        const spy = pauseSpy.createObject(tc, {target: shell})
        keySequence("Ctrl+Shift+P")
        compare(spy.count, 1, "the shortcut works with no dialog open")
        shell.handleLaunchJson(JSON.stringify({kind: "confirm", id: crane.id, focus: true, activate: true}))
        tryVerify(() => panel.dialogPopup.opened, 2000, "a confirm link opens the dialog")
        compare(OpenPrompts.count, 1)
        tryVerify(() => panel.dialog.denyButton.activeFocus, 2000, "Deny has the focus")
        keySequence("Ctrl+Shift+P")
        compare(spy.count, 1, "Ctrl+Shift+P does nothing under the dialog")
        for (const seq of ["F6", "Shift+F6", shell.keysFor("panel.home")]) {
            keySequence(seq)
            verify(panel.dialog.denyButton.activeFocus, seq + " moved the focus out of the dialog")
            verify(!shell.docks.home.panelHasFocus, seq + " reached the panels")
        }
        closeDialog(panel)
        compare(OpenPrompts.count, 0)
        keySequence("Ctrl+Shift+P")
        compare(spy.count, 2, "and works again once it is closed")
        spy.destroy()
    }

    Component {
        id: pauseSpy
        SignalSpy { signalName: "gpuPauseToggleRequested" }
    }

    // The filter and the hook, with the real native event loop and no window on screen. On this
    // thread no hardware input has ever been read: this shows the plumbing, not what Windows would
    // report beside a real hand, which tools/sandbox/confirm-check.ps1 measures.
    Component {
        id: watchedComponent
        ApproveButton { width: 80; height: 30 }
    }

    function test_the_filter_reads_posted_messages_from_the_event_loop() { // spec: P4a-R10
        const button = createTemporaryObject(watchedComponent, tc)
        verify(button)
        const seen = ConfirmInput.seenMessages()
        const real = ConfirmInput.realMessages()
        verify(TestInput.postClickToHiddenWindow())
        tryVerify(() => ConfirmInput.seenMessages() >= seen + 2, 2000, "the filter read them: "
                  + ConfirmInput.seenMessages())
        compare(ConfirmInput.realMessages(), real)
        compare(ConfirmInput.takeClick(button), "not_pointer")
    }

    function test_the_hook_sees_a_pair_sent_from_another_thread() { // spec: P4a-R10
        const button = createTemporaryObject(watchedComponent, tc)
        verify(button)
        const sent = ConfirmInput.sentMessages()
        const seen = ConfirmInput.seenMessages()
        verify(TestInput.sendClickFromAnotherThread())
        tryVerify(() => ConfirmInput.sentMessages() >= sent + 2, 2000, "the hook saw them: "
                  + ConfirmInput.sentMessages())
        compare(ConfirmInput.seenMessages(), seen, "the filter never did")
        compare(ConfirmInput.takeClick(button), "not_pointer")
    }
}
