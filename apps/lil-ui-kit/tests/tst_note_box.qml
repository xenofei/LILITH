// The note box (plan 4e, Task 9; QA-092, QA-097): it opens beside the first pointed part of a
// draft the bridge captured, with the text, kind, size and reason, "Save for later" and "Send";
// a sent note is locked and only "Reply" stays; one click flips the size; a build with no source
// stamp shows no size and makes every note big. The bridge works on a folder of the test's own.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    name: "NoteBox"
    when: windowShown

    Component {
        id: stampedComponent
        FakeCore {
            sourceCommit: "0123456789abcdef0123456789abcdef01234567"
            planBranch: "plan-4e"
            sourceStamped: true
        }
    }

    Component {
        id: unstampedComponent
        FakeCore {}
    }

    Component {
        id: bridgeComponent
        NotesBridge {}
    }

    Component {
        id: hostComponent
        Window {
            width: 800
            height: 600
            visible: true
            color: Theme.bg
            property alias box: box
            property alias target: target
            Rectangle { id: target; objectName: "saveTake"; x: 40; y: 60; width: 120; height: 32; color: "#c04080" }
            NoteBox { id: box }
        }
    }

    function make(unstamped) {
        const core = createTemporaryObject(unstamped ? unstampedComponent : stampedComponent, tc)
        const dir = TestFiles.newDir("notes")
        const notes = createTemporaryObject(bridgeComponent, tc, {core: core, shim: LilShim, dir: dir})
        const host = createTemporaryObject(hostComponent, tc)
        host.box.notes = notes
        waitForRendering(host.contentItem)
        return {core: core, notes: notes, dir: dir, host: host, box: host.box}
    }

    function context(host) {
        return {visiblePanels: ["home"], workspaceId: null, selection: null, reviewView: null, filter: null,
                theme: "dark", window: {w: host.width, h: host.height, scale: 1}}
    }

    // A draft of one pointed part, `target`, opened in the box beside it.
    function openOn(t) {
        const id = t.notes.capture(JSON.stringify([LilShim.describeItem(t.host.target)]),
                                   JSON.stringify(context(t.host)), "change")
        verify(id.startsWith("dn_"), id + " " + t.notes.error)
        t.box.open(id, {x: 40, y: 60, width: 120, height: 32})
        verify(t.box.visible)
        // Laid out (its rows are placed at the next frame) before a click.
        waitForRendering(t.host.contentItem)
        return id
    }

    function saved(t, id) {
        return JSON.parse(t.notes.noteJson(id))
    }

    function test_a_sent_note_cannot_be_edited_only_replied() { // spec: QA-092, QA-096
        const t = make()
        const id = openOn(t)
        // Beside the pointed part: to its right, at its top.
        verify(t.box.x >= 40 + 120, "x " + t.box.x)
        compare(t.box.y, 60)
        compare(t.box.saveButton.text, "Save for later")
        compare(t.box.sendButton.text, "Send")
        verify(t.box.saveButton.visible && t.box.sendButton.visible)
        verify(!t.box.replyButton.visible, "no reply before sending")
        verify(!t.box.sendButton.enabled, "nothing to send yet")

        // The owner writes, through the keyboard.
        t.box.textField.forceActiveFocus()
        for (const c of "make it say keep")
            keyClick(c)
        compare(t.box.textField.text, "make it say keep")
        verify(t.box.sendButton.enabled)
        mouseClick(t.box.sendButton)
        compare(t.box.message, "")
        let both = saved(t, id)
        compare(both.state.state, "queued")
        compare(both.note.text, "make it say keep")
        verify(both.note.sent_utc !== null)

        // Locked: the text reads only, kind and size don't change, only Reply stays.
        verify(t.box.sent)
        verify(t.box.visible, "the box stays open after sending")
        verify(t.box.textField.readOnly)
        verify(!t.box.kindBox.enabled)
        verify(!t.box.sizeChip.enabled)
        verify(!t.box.saveButton.visible && !t.box.sendButton.visible)
        verify(t.box.replyButton.visible && t.box.replyField.visible)
        t.box.textField.forceActiveFocus()
        keyClick(Qt.Key_End)
        keyClick("x")
        compare(t.box.textField.text, "make it say keep", "the sent text can't be typed into")
        t.box.flipSize()
        t.box.close()
        compare(saved(t, id).note.text, "make it say keep")
        compare(saved(t, id).note.size, "small")

        // A reply is kept beside the note; note.json is never written again.
        t.box.open(id, null)
        waitForRendering(t.host.contentItem)
        verify(t.box.sent)
        compare(t.box.textField.text, "make it say keep")
        const noteFile = t.dir + "/" + id + "/note.json"
        const before = TestFiles.read(noteFile)
        t.box.replyField.text = "And the icon too"
        mouseClick(t.box.replyButton)
        compare(t.box.message, "")
        compare(t.box.replyField.text, "")
        const replies = TestFiles.read(t.dir + "/" + id + "/replies.jsonl")
        verify(replies !== null && replies.indexOf("And the icon too") >= 0, replies)
        compare(TestFiles.read(noteFile), before, "note.json is untouched by a reply")
        compare(saved(t, id).state.state, "queued", "a reply to a queued note moves nothing")
        // Close: the box goes, the note is as it was.
        mouseClick(t.box.closeButton)
        verify(!t.box.visible)
    }

    function test_size_flips_with_one_click() { // spec: QA-092, QA-096
        const t = make()
        const id = openOn(t)
        verify(t.box.sizeChip.visible)
        compare(t.box.size, "small", "one pointed part on a change suggests small")
        compare(t.box.sizeChip.text, "Small")
        verify(t.box.sizeReason.indexOf("One or two pointed parts") >= 0, t.box.sizeReason)
        mouseClick(t.box.sizeChip)
        compare(t.box.size, "big")
        compare(t.box.sizeChip.text, "Big")
        // A flipped size stays when the kind changes.
        t.box.chooseKind("broken")
        compare(t.box.size, "big")
        t.box.chooseKind("change")
        compare(t.box.size, "big", "the owner's flip is kept")
        t.box.textField.text = "Later"
        mouseClick(t.box.saveButton)
        verify(!t.box.visible, "Save for later closes the box")
        let both = saved(t, id)
        compare(both.state.state, "draft", "a draft you can still edit")
        compare(both.note.size, "big")
        compare(both.state.size, "big")
        compare(both.note.text, "Later")

        // Again: one click back to small, then sent so.
        t.box.open(id, null)
        waitForRendering(t.host.contentItem)
        compare(t.box.sizeChip.text, "Big")
        mouseClick(t.box.sizeChip)
        compare(t.box.sizeChip.text, "Small")
        mouseClick(t.box.sendButton)
        both = saved(t, id)
        compare(both.note.size, "small")
        compare(both.state.state, "queued")

        // Unflipped, a new kind brings its suggestion.
        const other = openOn(t)
        t.box.chooseKind("idea")
        compare(t.box.size, "big")
        verify(t.box.sizeReason.indexOf("idea") >= 0, t.box.sizeReason)
        t.box.chooseKind("change")
        compare(t.box.size, "small")
        t.box.close()
        compare(saved(t, other).state.state, "draft")
    }

    function test_unstamped_builds_have_no_small_size() { // spec: QA-092, QA-096
        const t = make(true)
        verify(!t.notes.stamped)
        const id = openOn(t)
        verify(!t.box.sizeChip.visible, "no size chip without a source stamp")
        compare(t.box.size, "big")
        verify(t.box.sizeReason.indexOf("no source stamp") >= 0, t.box.sizeReason)
        t.box.flipSize()
        compare(t.box.size, "big", "nothing flips it")
        t.box.chooseKind("change")
        compare(t.box.size, "big")
        t.box.textField.text = "Make it say Keep"
        mouseClick(t.box.sendButton)
        const both = saved(t, id)
        compare(both.note.size, "big")
        compare(both.state.size, "big")
        compare(both.state.state, "queued")

        // A stamped build shows it.
        const s = make()
        verify(s.notes.stamped)
        openOn(s)
        verify(s.box.sizeChip.visible)
    }

    // Esc sent to the box. keyClick delivers to the active window's focus item and waits for
    // neither, while the box's window, made for this test, becomes active when the platform says
    // so: so the window is asked to be active, and the key goes once it is and the box's text
    // holds the focus.
    function pressEscape(t) {
        t.host.requestActivate()
        tryVerify(() => t.host.active && t.box.textField.activeFocus, 2000, "the box has the focus")
        keyClick(Qt.Key_Escape)
    }

    // Esc and Close save a draft's text, kind and size; when that save fails the box stays open
    // with its words, and nothing typed is lost.
    function test_closing_keeps_the_draft_or_stays_open() { // spec: QA-092
        const t = make()
        let id = openOn(t)
        t.box.chooseKind("idea")
        pressEscape(t)
        tryVerify(() => !t.box.visible, 2000, "Esc closes it")
        compare(saved(t, id).note.kind, "idea", "a new kind alone is saved")
        t.box.open(id, null)
        verify(t.box.visible)
        const size = saved(t, id).state.size
        t.box.flipSize()
        pressEscape(t)
        tryVerify(() => !t.box.visible, 2000, "Esc closes it")
        verify(saved(t, id).state.size !== size, "a new size alone is saved")

        id = openOn(t)
        t.box.textField.text = "Make it say Keep"
        // Sent elsewhere meanwhile (here through the bridge): this box's save is refused.
        t.box.save()
        verify(t.notes.send(id), t.notes.error)
        t.box.textField.text = "Make it say Keep, in bold"
        pressEscape(t)
        tryVerify(() => t.box.unsaved, 2000, "the refused save is noticed")
        verify(t.box.visible, "the box stays open while its text isn't saved")
        compare(t.box.textField.text, "Make it say Keep, in bold")
        verify(t.box.message !== "", "and says why")
        // L-1: a way out, offered once the save was refused: the text stays to copy until then.
        compare(t.box.closeWithoutSavingButton.text, "Close without saving")
        verify(t.box.closeWithoutSavingButton.visible)
        pressEscape(t)
        tryVerify(() => !t.box.visible, 2000, "a second Esc closes it")
        compare(saved(t, id).note.text, "Make it say Keep", "what was sent stays as it was")

        // The button too; and a box opened again starts without the offer.
        id = openOn(t)
        verify(!t.box.closeWithoutSavingButton.visible)
        t.box.textField.text = "Something"
        verify(t.notes.send(id), t.notes.error)
        t.box.textField.text = "Something else"
        pressEscape(t)
        tryVerify(() => t.box.unsaved, 2000, "the refused save is noticed")
        verify(t.box.visible)
        // A click lands where the button is laid out. It turned visible with the refused save,
        // and its row places it at the window's next polish: until then it sits at the row's
        // start under "Save for later", which a click would press.
        verify(waitForPolish(t.host), "laid out")
        mouseClick(t.box.closeWithoutSavingButton)
        tryVerify(() => !t.box.visible, 2000, "the button closes it")
    }

    // A reply is sent as typed: its spaces and line breaks are kept.
    function test_a_reply_is_sent_as_typed() { // spec: QA-096
        const t = make()
        const id = openOn(t)
        t.box.textField.text = "Make it say Keep"
        mouseClick(t.box.sendButton)
        waitForRendering(t.host.contentItem)
        t.box.replyField.text = "  - one\n  - two\n"
        t.box.reply()
        const replies = TestFiles.read(t.dir + "/" + id + "/replies.jsonl")
        verify(replies.indexOf(JSON.stringify("  - one\n  - two\n")) >= 0, replies)
        t.box.replyField.text = "   "
        t.box.reply()
        compare(TestFiles.read(t.dir + "/" + id + "/replies.jsonl"), replies, "a blank reply isn't sent")
    }

    function inside(t) {
        const b = t.box
        return b.x >= 0 && b.y >= 0 && b.x + b.width <= t.host.width && b.y + b.height <= t.host.height
    }

    function overlaps(b, r) {
        return b.x < r.x + r.width && r.x < b.x + b.width && b.y < r.y + r.height && r.y < b.y + b.height
    }

    // The box stays whole inside the window beside a part at any edge, as its height changes
    // (sent, a message), and keeps off the part where there is room.
    function test_the_box_stays_inside_the_window_at_every_edge() { // spec: QA-092
        const t = make()
        const W = t.host.width, H = t.host.height
        const parts = {
            "top left": {x: 0, y: 0, width: 40, height: 20},
            "top right": {x: W - 40, y: 0, width: 40, height: 20},
            "bottom left": {x: 0, y: H - 20, width: 40, height: 20},
            "bottom right": {x: W - 40, y: H - 20, width: 40, height: 20},
            "the full width": {x: 0, y: H / 2, width: W, height: 20},
            "the full width, at the bottom": {x: 0, y: H - 20, width: W, height: 20}
        }
        for (const name in parts) {
            const id = openOn(t)
            const r = parts[name]
            t.box.open(id, r)
            waitForRendering(t.host.contentItem)
            verify(inside(t), name + ": " + [t.box.x, t.box.y, t.box.width, t.box.height])
            verify(!overlaps(t.box, r), name + ": keeps off the part")
            t.box.textField.text = "Make it say Keep"
            mouseClick(t.box.sendButton)
            waitForRendering(t.host.contentItem)
            verify(inside(t), name + ", sent: " + [t.box.x, t.box.y, t.box.width, t.box.height])
            t.box.close()
        }
    }

    // APP-156: Tab and Shift+Tab leave the note text and go through kind, size, "Save for later"
    // and "Send"; Ctrl+Enter sends, or saves when there is nothing to send.
    function test_the_box_works_from_the_keyboard() { // spec: QA-092
        const t = make()
        const id = openOn(t)
        verify(t.box.textField.activeFocus, "the text has the focus on open")
        keyClick("a")
        keyClick(Qt.Key_Tab)
        compare(t.box.textField.text, "a", "Tab is no character in the note")
        const chain = [t.box.kindBox, t.box.sizeChip, t.box.saveButton, t.box.sendButton]
        verify(t.box.kindBox.activeFocus, "Tab: kind")
        for (let i = 1; i < chain.length; ++i) {
            keyClick(Qt.Key_Tab)
            verify(chain[i].activeFocus, "Tab: " + i)
        }
        for (let i = chain.length - 2; i >= 0; --i) {
            keyClick(Qt.Key_Tab, Qt.ShiftModifier)
            verify(chain[i].activeFocus, "Shift+Tab: " + i)
        }
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(t.box.textField.activeFocus, "Shift+Tab: back in the text")
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(!t.box.textField.activeFocus, "Shift+Tab leaves the text")
        compare(t.box.textField.text, "a")

        // Ctrl+Enter with nothing to send saves the draft as it is.
        t.box.textField.forceActiveFocus()
        t.box.textField.text = ""
        t.box.chooseKind("idea")
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        compare(saved(t, id).note.kind, "idea")
        compare(saved(t, id).state.state, "draft")
        compare(t.box.textField.text, "", "no line break typed")
        // With text, Ctrl+Enter sends.
        keyClick("b")
        keyClick(Qt.Key_Enter, Qt.ControlModifier)
        compare(saved(t, id).state.state, "queued")
        compare(saved(t, id).note.text, "b")
    }

    // Esc closes a draft's box with its text saved: the text is never lost.
    function test_escape_keeps_the_text() { // spec: QA-092
        const t = make()
        const id = openOn(t)
        t.box.textField.text = "Half a thought"
        t.box.forceActiveFocus()
        keyClick(Qt.Key_Escape)
        verify(!t.box.visible)
        compare(saved(t, id).note.text, "Half a thought")
        compare(saved(t, id).state.state, "draft")
    }
}
