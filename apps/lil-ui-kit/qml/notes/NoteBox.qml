// The note box (plan 4e, Task 9; QA-092): it opens beside the first pointed part of a finished
// pick, once the bridge has saved the pick as a draft (`open(id, rect)`), with:
//   - the note's text, its kind (change, broken or idea) and its size with the reason in words.
//     The size is the bridge's suggestion until the owner flips it, which one click on the size
//     chip does; a new kind brings a new suggestion unless the size was flipped. In a build with
//     no source stamp the chip is hidden and every note is big (QA-097): the bridge's own check
//     (`stamped`) says so, and its save keeps it big whatever is asked;
//   - "Save for later" (the draft is kept, still editable, and the box closes) and "Send" (saved,
//     then sent: QA-092's lock).
// A sent note is locked: its text, kind and size can't change, and "Reply" adds a reply beside
// it (replies.jsonl). Esc closes the box; a draft's text is saved first, so it is never lost.
// From the keyboard (APP-156): Tab and Shift+Tab leave the text for kind, size, "Save for later"
// and "Send"; Ctrl+Enter sends, or saves the draft when there is nothing to send.
// Every move goes through the bridge (`notes`, NotesBridge), which refuses any other; a refusal
// shows its words.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.UiKit
import "NoteStates.js" as NoteStates

Rectangle {
    id: root

    // The NotesBridge.
    property var notes: null
    // The note shown; empty while closed.
    property string noteId
    // note.json and state.json, as the bridge last read them.
    property var note: null
    property var stateRecord: null
    property string kind: "change"
    property string size: "big"
    property string sizeReason
    // Whether the owner flipped the size: a new kind then keeps it.
    property bool sizeFlipped: false
    // The last refusal or failure, in words.
    property string message
    // The window the pointed part is in, when it isn't this one ("In a floating window: Home");
    // "" for a part of this window.
    property string where

    readonly property bool sent: !!stateRecord && stateRecord.state !== "draft"
    // A build with a source stamp offers small notes; one without makes every note big (QA-097).
    readonly property bool sizeShown: !!notes && notes.stamped
    readonly property alias textField: textField
    readonly property alias kindBox: kindBox
    readonly property alias sizeChip: sizeChip
    readonly property alias saveButton: saveButton
    readonly property alias sendButton: sendButton
    readonly property alias replyField: replyField
    readonly property alias replyButton: replyButton
    readonly property alias closeButton: closeButton
    readonly property alias closeWithoutSavingButton: closeWithoutSavingButton
    // A close was refused because the draft couldn't be saved: the box then offers to close
    // without saving ("Close without saving", or Esc again), its text left in it to copy first.
    property bool unsaved: false

    signal closed()

    readonly property var kinds: [{value: "change", text: "Change"}, {value: "broken", text: "Broken"},
                                  {value: "idea", text: "Idea"}]

    width: 380
    height: column.implicitHeight + 2 * Theme.spacing
    visible: false
    radius: Theme.radius
    color: Theme.surface
    border.color: Theme.accent
    border.width: 1

    Accessible.role: Accessible.Dialog
    Accessible.name: "Point and note"

    // Opens the box on the draft `id`, beside `rect` (logical pixels of the box's parent) when one
    // is given, else centred; `where` names the part's window when it isn't this one.
    function open(id, rect, where) {
        noteId = id
        root.where = where || ""
        sizeFlipped = false
        message = ""
        unsaved = false
        load()
        _rect = rect || null
        visible = true
        place()
        textField.forceActiveFocus(Qt.PopupFocusReason)
    }

    function load() {
        const read = notes && noteId !== "" ? notes.noteJson(noteId) : ""
        if (read === "") {
            note = null
            stateRecord = null
            return
        }
        const both = JSON.parse(read)
        note = both.note
        stateRecord = both.state
        textField.text = note.text
        kind = note.kind
        size = stateRecord.size
        sizeReason = note.size_reason
        kindBox.currentIndex = kinds.findIndex(k => k.value === kind)
    }

    // The pointed part's rect the box is placed beside (logical pixels of its parent), or null.
    property var _rect: null

    // The box's place, whole inside its parent, from its real height: placed again whenever that
    // changes (the first layout, sent, a message). Beside the part (its right, else its left) at
    // its top, moved up as far as the window needs; with no room beside it, below the part, else
    // above it, else as far as fits. Without a part (one in another window), centred.
    function place() {
        const p = parent
        if (!p)
            return
        const gap = Theme.spacing
        const clampX = v => Math.max(0, Math.min(v, p.width - width))
        const clampY = v => Math.max(0, Math.min(v, p.height - height))
        const r = _rect
        if (!r) {
            x = clampX((p.width - width) / 2)
            y = clampY((p.height - height) / 2)
        } else if (r.x + r.width + gap + width <= p.width) {
            x = r.x + r.width + gap
            y = clampY(r.y)
        } else if (r.x - gap - width >= 0) {
            x = r.x - gap - width
            y = clampY(r.y)
        } else {
            x = clampX(r.x)
            if (r.y + r.height + gap + height <= p.height)
                y = r.y + r.height + gap
            else if (r.y - gap - height >= 0)
                y = r.y - gap - height
            else
                y = clampY(r.y + r.height + gap)
        }
    }

    onHeightChanged: if (visible) place()
    onWidthChanged: if (visible) place()

    function chooseKind(value) {
        kind = value
        if (!notes || sent)
            return
        const suggested = JSON.parse(notes.suggestedSize(noteId, value) || "{}")
        sizeReason = suggested.reason || ""
        if (!sizeFlipped && suggested.size)
            size = suggested.size
    }

    function flipSize() {
        if (sent || !sizeShown)
            return
        size = size === "small" ? "big" : "small"
        sizeFlipped = true
    }

    function result(ok) {
        message = ok ? "" : notes.error
        return ok
    }

    function save() {
        return result(notes.save(noteId, textField.text, kind, sizeShown ? size : "big"))
    }

    // Whether the draft's text, kind or size differ from what is saved.
    function changed() {
        return textField.text !== note.text || kind !== note.kind
               || (sizeShown ? size : "big") !== stateRecord.size
    }

    // "Save for later": kept as a draft; the box closes.
    function saveForLater() {
        if (save())
            close()
    }

    // Ctrl+Enter: "Send" when it can, else the draft saved as it is (the box stays open).
    function sendOrSave() {
        if (sent)
            return
        if (sendButton.enabled)
            send()
        else
            save()
    }

    function send() {
        if (save() && result(notes.send(noteId)))
            load()
    }

    // A reply as typed (its spaces and line breaks kept); a blank one isn't sent.
    function reply() {
        const text = replyField.text
        if (text.trim() === "")
            return
        if (result(notes.reply(noteId, text))) {
            replyField.text = ""
            load()
        }
    }

    // Closes the box; a draft's text, kind and size are saved first. When that save fails the box
    // stays open with its words and offers "Close without saving", so nothing typed is lost
    // unless the owner says so.
    function close() {
        if (release())
            _hide()
    }

    // Whether the box may let go of its note: true when it shows none, or nothing in it is
    // unsaved, or the save worked; else false, the text kept and the refusal said, with
    // "Close without saving" offered. A new pick asks this first, as closing does (L-11).
    function release() {
        if (!visible || sent || !note || !changed() || save())
            return true
        unsaved = true
        return false
    }

    // "Close without saving" (or Esc again after a refused save): the box closes as it is.
    function closeWithoutSaving() {
        if (visible)
            _hide()
    }

    function _hide() {
        visible = false
        unsaved = false
        noteId = ""
        closed()
    }

    Keys.onEscapePressed: unsaved ? closeWithoutSaving() : close()

    Column {
        id: column
        x: Theme.spacing
        y: Theme.spacing
        width: parent.width - 2 * Theme.spacing
        spacing: Theme.spacing

        Text {
            width: parent.width
            text: "Point and note"
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize + 1
            font.bold: true
        }

        Text {
            objectName: "whereLabel"
            width: parent.width
            visible: text !== ""
            text: root.where
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.text
            font.pixelSize: Theme.fontSize - 1
        }

        Text {
            objectName: "pointedPart"
            width: parent.width
            visible: text !== ""
            text: root.note && root.note.picks.length > 0
                  ? NoteStates.label(root.note.picks[0].label_path)
                    + (root.note.picks.length > 1 ? " and " + (root.note.picks.length - 1) + " more" : "")
                  : ""
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
            elide: Text.ElideMiddle
        }

        QQC.TextArea {
            id: textField
            objectName: "noteText"
            width: parent.width
            height: Math.max(implicitHeight, 88)
            activeFocusOnTab: true
            readOnly: root.sent
            placeholderText: "What should change?"
            placeholderTextColor: Theme.textMuted
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
            color: Theme.text
            selectionColor: Theme.accent
            selectedTextColor: Theme.bg
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontSize
            Accessible.name: "Note text"
            Accessible.description: "Tab moves on; Ctrl+Enter sends."
            // APP-156: Tab and Shift+Tab move the focus on, as in any field; Ctrl+Enter sends.
            Keys.onTabPressed: event => {
                textField.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                event.accepted = true
            }
            Keys.onBacktabPressed: event => {
                textField.nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
                event.accepted = true
            }
            Keys.onPressed: event => {
                if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                        && (event.modifiers & Qt.ControlModifier)) {
                    root.sendOrSave()
                    event.accepted = true
                }
            }
            background: Rectangle {
                color: Theme.surfaceRaised
                radius: Theme.radius
                border.color: textField.activeFocus ? Theme.focus : Theme.textMuted
                border.width: textField.activeFocus ? Theme.focusWidth : 1
            }
        }

        Row {
            spacing: Theme.spacing

            LComboBox {
                id: kindBox
                label: "Kind"
                width: 120
                enabled: !root.sent
                model: root.kinds
                textRole: "text"
                valueRole: "value"
                onActivated: index => root.chooseKind(root.kinds[index].value)
            }

            LChip {
                id: sizeChip
                anchors.verticalCenter: kindBox.verticalCenter
                visible: root.sizeShown
                enabled: !root.sent
                removable: false
                text: root.size === "small" ? "Small" : "Big"
                Accessible.description: "Flips the size between small and big"
                onClicked: root.flipSize()
            }
        }

        Text {
            objectName: "sizeReason"
            width: parent.width
            visible: text !== ""
            text: root.sizeReason
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
        }

        Text {
            objectName: "sentState"
            width: parent.width
            visible: root.sent
            text: root.stateRecord ? "Sent: " + NoteStates.word(root.stateRecord.state) : ""
            textFormat: Text.PlainText
            color: root.stateRecord ? NoteStates.colour(root.stateRecord.state, Theme) : Theme.text
        }

        Row {
            visible: root.sent
            spacing: Theme.spacing
            width: parent.width

            LTextField {
                id: replyField
                width: parent.width - replyButton.width - parent.spacing
                label: "Reply"
                placeholderText: "Reply to this note"
                onAccepted: root.reply()
            }

            LButton {
                id: replyButton
                text: "Reply"
                enabled: replyField.text.trim() !== ""
                onClicked: root.reply()
            }
        }

        Text {
            objectName: "message"
            width: parent.width
            visible: text !== ""
            text: root.message
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.danger
            Accessible.role: Accessible.AlertMessage
            Accessible.name: text
        }

        Row {
            spacing: Theme.spacing
            anchors.right: parent.right

            LButton {
                id: closeWithoutSavingButton
                visible: root.unsaved && !root.sent
                text: "Close without saving"
                onClicked: root.closeWithoutSaving()
            }

            LButton {
                id: closeButton
                visible: root.sent
                text: "Close"
                onClicked: root.close()
            }

            LButton {
                id: saveButton
                visible: !root.sent
                text: "Save for later"
                onClicked: root.saveForLater()
            }

            LButton {
                id: sendButton
                visible: !root.sent
                primary: true
                text: "Send"
                enabled: textField.text.trim() !== ""
                onClicked: root.send()
            }
        }
    }
}
