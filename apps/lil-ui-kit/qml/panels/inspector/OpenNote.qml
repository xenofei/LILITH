// The Inspector's open note (Task 20; APP-019, APP-020, SP-08; P4c-R26): how the last open request
// came out, at the top of the Inspector in every mode. The shell builds the note
// (ShellWindow.openTarget) and hands it to InspectorPanel.showOpened, which keeps it in `opened`;
// this shows `panel.opened` and nothing else. The note is a plain object:
//   {state: "resolving" | "shown" | "failed", target, title, intent, workspace, kind, key, version,
//    file, readOnly, redirectedFrom, code, message, entryId, selectionKept, keptRef}, the fields
//    that don't apply absent.
//
// It shows, as plain text: a heading (the `.lilref`'s title, else "Opened"); the target; one
// line for the outcome; "Opened through its old name <name>." after a redirect; the intent when it
// isn't `open` (nothing acts on it before documents exist); and its actions:
//   - `asset.trashed`: "Restore from trash" (`trash.restore {entry_id}`); success sends the same
//     open request once more, a refusal shows the core's text here. It is off while the restore is
//     out (a long call, PDF-R22); after `slowWaitMs` (CoreCall.SLOW_WAIT_MS) with no answer the
//     note says "This is taking longer than usual." with "Hide" (SlowWaitLine, PDF-R23), which
//     hides that line only: the answer is still taken. A restore never replaces what is at the
//     asset's place now (`trash.restore_conflict`), so nothing made there meanwhile is lost. A
//     lost connection (`core.unreachable` that may have been sent) says "The connection was lost
//     before the answer came, so the asset may or may not be back. Opening it again will show
//     it." The same open request is then sent once more, which shows what the restore came to
//     (the asset, or "This asset is in the trash."), as soon as one of these says it ended: the
//     asset's topic (its `lil://` name, from the note's `key` or its target; a `.lilref` file's
//     target names none, so it settles only at a restart), followed from the lost connection
//     until then, sends `untrashed` with the note's entry, or a snapshot of the asset that isn't
//     an error (it is back; a snapshot comes for a topic first subscribed while the core was
//     away, and a reconnect to the same core replays the events missed meanwhile); or the core
//     is ready again in the same workspace from another instance (it restarted, so the restore
//     ended with it). From the same core, which may still be at it, the line stays until then:
//     a trash restore that fails, or never reached the core, publishes nothing, so it settles
//     only at a restart. No timer;
//   - an Inbox file: "Show the Inbox" (the Asset browser on its Inbox source);
//   - a file outside the workspace: "Copy path" (the target as it came, to the clipboard);
//   - an agent's asset the shell didn't select because the user works where the selection acts
//     (`selectionKept`): the quiet line "Your selection was kept." and "Show in browser"
//     (ShellWindow.showKeptInBrowser with the note: what a person's request for it does now);
//   - always: "Dismiss", which clears the note; the keyboard stays in the Inspector.
// A refusal's text is the core's, in the warning colour. Everything it shows (the title, the
// target, the core's words, a file name, a version, a redirect's names) goes through
// Core.shownLinkText, so no token reaches the screen however it is spelled (P4a-R9): the core
// repeats parts of the target in several of its answers.
//
// A note about an asset (`key`) goes away by itself when the Inspector comes to show another
// asset; one without stays until it is dismissed or the next request replaces it. It never writes
// to an asset, and takes no keyboard focus when it appears.
import QtQuick
import Lilith.Core
import Lilith.UiKit

Rectangle {
    id: root

    // The Inspector: its `opened` (the note), `core`, `shell`, `assetRef` and `keyOf`.
    required property var panel
    readonly property var note: panel ? panel.opened : null

    // What it shows (plain text, already cut), for the tests and the accessible names.
    readonly property string heading: note && note.title ? shown(note.title, 200) : "Opened"
    readonly property string shownTarget: note && note.target ? shown(note.target, 300) : ""
    readonly property string outcomeText: outcomeOf(note)
    readonly property bool warns: !!note && (note.state === "failed" || !!note.code)
    readonly property string redirectText: {
        const from = note && Array.isArray(note.redirectedFrom) ? note.redirectedFrom : []
        return from.length > 0 ? "Opened through its old name " + shown(from[0], 200) + "." : ""
    }
    readonly property string keptText: note && note.selectionKept ? "Your selection was kept." : ""
    readonly property string intentText: !note ? ""
                                        : note.intent === "edit" ? "Intent: Edit"
                                        : note.intent === "use_as_input" ? "Intent: Use as input" : ""
    // A restore is out, and the core's words when one was refused.
    readonly property bool restoring: _restoreCall !== null
    property string restoreError
    // The restore out has waited `slowWaitMs` and its line wasn't hidden.
    property bool restoreSlow: false
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS

    readonly property alias restoreButton: restoreButton
    readonly property alias inboxButton: inboxButton
    readonly property alias copyButton: copyButton
    readonly property alias showInBrowserButton: showInBrowserButton
    readonly property alias dismissButton: dismissButton
    readonly property alias slowLine: slowLine

    // A control of the note that held the keyboard went: the Inspector takes it.
    signal focusLeft()

    property var _restoreCall: null
    // A restore whose connection was lost, to open again once it ended: {note, instance, sub}.
    property var _reopen: null

    // lil_qt::args::shown_outside (P4a-R8, P4a-R9): what came from outside, and what the core
    // repeats of it.
    function shown(text, max) {
        return Core.shownLinkText(text === undefined || text === null ? "" : String(text), max)
    }

    // A workspace-relative path's last name.
    function fileName(path) {
        const parts = String(path || "").split("/").filter(p => p !== "")
        return parts.length > 0 ? parts[parts.length - 1] : ""
    }

    function outcomeOf(n) {
        if (!n)
            return ""
        if (n.code === "ref.hash_mismatch")
            return "This file changed since the link was made."
        if (n.code === "asset.trashed")
            return "This asset is in the trash."
        if (n.state === "resolving" || n.state === "failed")
            return shown(n.message, 2000)
        if (n.kind === "sealed") {
            const name = fileName(n.file)
            return (n.version ? "Version " + shown(n.version, 40) + ", read-only." : "Read-only.")
                   + (name !== "" ? " File: " + shown(name, 200) + "." : "")
        }
        if (n.kind === "candidate") {
            const name = fileName(n.file)
            return name !== "" ? "A take's file: " + shown(name, 200) + "." : ""
        }
        if (n.kind === "inbox")
            return "This file is in the Inbox."
        if (n.kind === "outside")
            return "This file isn't in the workspace."
        return ""
    }

    function dismiss() {
        const hadFocus = _holdsFocus()
        _clear()
        if (hadFocus)
            focusLeft()
    }

    function restore() {
        const n = note
        if (!n || !n.entryId || _restoreCall || !panel.core)
            return
        // Never into another workspace's trash.
        const ws = panel.core.workspace ? String(panel.core.workspace.id) : ""
        if (!n.workspace || n.workspace !== ws)
            return
        restoreError = ""
        restoreSlow = false
        _dropReopen()
        const instance = String(panel.core.coreInstance || "")
        _restoreCall = CoreCall.call(panel.core, "trash.restore", {entry_id: n.entryId}, {
            owner: root,
            slowAfterMs: root.slowWaitMs,
            slow: () => root.restoreSlow = true,
            ok: () => {
                root._restoreCall = null
                root.restoreSlow = false
                if (root.note !== n)
                    return
                const hadFocus = root._holdsFocus()
                if (root.panel.shell)
                    root.panel.shell.openTarget({target: n.target, title: n.title, intent: n.intent, focus: false})
                if (hadFocus)
                    root.focusLeft()
            },
            error: e => {
                root._restoreCall = null
                root.restoreSlow = false
                if (root.note !== n)
                    return
                if (e && e.code === "core.unreachable" && !(e.data && e.data.sent === false)) {
                    root.restoreError = "The connection was lost before the answer came, so the asset may or may not "
                                        + "be back. Opening it again will show it."
                    root._reopen = {note: n, instance: instance, sub: root._followUntrash(n)}
                    root._reopenWhenBack()
                    return
                }
                root.restoreError = root.shown(e && (e.message || e.code) || "the core didn't answer.", 2000)
            }
        })
    }

    // The note's restore lost its connection: once the core is ready again in its workspace from
    // another instance, its open request is sent once more (see the header).
    function _reopenWhenBack() {
        const r = _reopen
        const core = panel ? panel.core : null
        if (!r || !core || core.connection !== "ready" || note !== r.note)
            return
        const ws = core.workspace ? String(core.workspace.id) : ""
        const now = String(core.coreInstance || "")
        if (ws !== r.note.workspace || r.instance === "" || now === "" || now === r.instance)
            return
        _openAgain()
    }

    // Follows the note's asset's topic for its restore's end (see the header); null without one.
    function _followUntrash(n) {
        const key = n.key || panel.keyOf(n.target)
        if (!key || !panel.core)
            return null
        return CoreCall.subscribe(panel.core, "asset:" + key, root, (kind, seq, data) => {
            const r = root._reopen
            if (!r || root.note !== r.note)
                return
            const ws = root.panel.core.workspace ? String(root.panel.core.workspace.id) : ""
            if (ws !== r.note.workspace)
                return
            const ended = kind === "event" ? !!data && data.kind === "untrashed" && data.entry_id === r.note.entryId
                        : kind === "snapshot" && !!data && typeof data === "object" && !data.error
            if (ended)
                root._openAgain()
        })
    }

    // The restore ended: its open request once more, and nothing is followed for it any more.
    function _openAgain() {
        const r = _reopen
        _dropReopen()
        if (r && panel.shell)
            panel.shell.openTarget({target: r.note.target, title: r.note.title, intent: r.note.intent, focus: false})
    }

    function _dropReopen() {
        if (_reopen && _reopen.sub)
            _reopen.sub.unsubscribe()
        _reopen = null
    }

    Connections {
        target: root.panel ? root.panel.core : null
        ignoreUnknownSignals: true
        function onConnectionChanged() {
            root._reopenWhenBack()
        }
    }

    function showInbox() {
        if (panel.shell)
            panel.shell.openPanelOn("browser", "chooseSource", "inbox", true)
    }

    // The keyboard goes on to the browser's grid with the asset.
    function showInBrowser() {
        if (note && panel.shell)
            panel.shell.showKeptInBrowser(note)
    }

    function copyPath() {
        if (!note || !note.target)
            return
        clip.text = String(note.target)
        clip.selectAll()
        clip.copy()
        clip.text = ""
    }

    function _clear() {
        if (panel)
            panel.opened = null
    }

    function _holdsFocus() {
        for (const b of [restoreButton, slowLine.button, inboxButton, copyButton, showInBrowserButton, dismissButton]) {
            if (b.activeFocus)
                return true
        }
        return false
    }

    // A new note, or none: what the last one waited for is dropped.
    onNoteChanged: {
        restoreError = ""
        restoreSlow = false
        _dropReopen()
        if (_restoreCall) {
            _restoreCall.cancel()
            _restoreCall = null
        }
    }

    // The asset the Inspector shows: another one than the note's ends the note.
    readonly property string _shownKey: panel && panel.assetRef ? panel.keyOf(panel.assetRef) : ""
    on_ShownKeyChanged: {
        if (note && note.key && _shownKey !== "" && _shownKey !== note.key)
            _clear()
    }

    objectName: "openNote"
    visible: note !== null
    implicitHeight: visible ? column.implicitHeight + 2 * Theme.spacing : 0
    height: implicitHeight
    color: Theme.surfaceRaised
    radius: Theme.radius

    Accessible.role: Accessible.Grouping
    Accessible.name: heading

    Column {
        id: column
        x: Theme.spacing
        y: Theme.spacing
        width: Math.max(0, root.width - 2 * Theme.spacing)
        spacing: Theme.spacing / 2

        Text {
            objectName: "openNoteHeading"
            width: parent.width
            text: root.heading
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.text
            font.pixelSize: Theme.fontSize
            font.bold: true
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        Text {
            objectName: "openNoteTarget"
            width: parent.width
            visible: text !== ""
            text: root.shownTarget
            textFormat: Text.PlainText
            wrapMode: Text.WrapAnywhere
            maximumLineCount: 3
            elide: Text.ElideRight
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            objectName: "openNoteText"
            width: parent.width
            visible: text !== ""
            text: root.outcomeText
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 4
            elide: Text.ElideRight
            color: root.warns ? Theme.warning : Theme.text
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            objectName: "openNoteRedirect"
            width: parent.width
            visible: text !== ""
            text: root.redirectText
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            color: Theme.text
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            objectName: "openNoteKept"
            width: parent.width
            visible: text !== ""
            text: root.keptText
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            objectName: "openNoteRestoreError"
            width: parent.width
            visible: text !== ""
            text: root.restoreError
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 3
            elide: Text.ElideRight
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        SlowWaitLine {
            id: slowLine
            objectName: "openNoteSlowLine"
            kind: "hide"
            shown: root.restoring && root.restoreSlow
            buttonDescription: "Hides this line. The restore goes on, and the asset opens when it is back."
            onChosen: {
                // The button goes with the line: the keyboard stays in the note.
                const had = slowLine.button.activeFocus
                root.restoreSlow = false
                if (had)
                    dismissButton.forceActiveFocus(Qt.OtherFocusReason)
            }
        }

        Text {
            objectName: "openNoteIntent"
            width: parent.width
            visible: text !== ""
            text: root.intentText
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Flow {
            width: parent.width
            spacing: Theme.spacing

            LButton {
                id: restoreButton
                objectName: "openNoteRestore"
                visible: !!root.note && root.note.code === "asset.trashed" && !!root.note.entryId
                text: "Restore from trash"
                core: root.panel ? root.panel.core : null
                requiresCore: true
                enabled: !root.restoring
                Accessible.description: "Restores the asset from the trash and opens it again"
                onClicked: root.restore()
            }

            LButton {
                id: inboxButton
                objectName: "openNoteShowInbox"
                visible: !!root.note && root.note.kind === "inbox"
                text: "Show the Inbox"
                Accessible.description: "Opens the Asset browser on the Inbox"
                onClicked: root.showInbox()
            }

            LButton {
                id: copyButton
                objectName: "openNoteCopyPath"
                visible: !!root.note && root.note.kind === "outside" && !!root.note.target
                text: "Copy path"
                Accessible.description: "Copies the file's path to the clipboard"
                onClicked: root.copyPath()
            }

            LButton {
                id: showInBrowserButton
                objectName: "openNoteShowInBrowser"
                visible: !!root.note && !!root.note.selectionKept && !!root.note.keptRef
                text: "Show in browser"
                Accessible.description: "Selects the asset in the Asset browser"
                onClicked: root.showInBrowser()
            }

            LButton {
                id: dismissButton
                objectName: "openNoteDismiss"
                text: "Dismiss"
                Accessible.description: "Hides this note"
                onClicked: root.dismiss()
            }
        }
    }

    // The clipboard's way in: QML has no clipboard of its own.
    TextEdit {
        id: clip
        visible: false
    }
}
