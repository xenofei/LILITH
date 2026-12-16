// The Point and note panel (plan 4e, Task 9; QA-092, QA-096; Panels.js id `notes`): every note
// of every app in this channel's store, newest first, filtered by app and by state, with the
// selected note's details below. A note's state is live: the shell polls while this panel or a
// note marker is on the screen (P4e-R8), and the list follows the bridge's reads.
//
// The selected note shows its text, pointed part, kind, size and state, and by its state:
//   - running: its progress, the last lines of run/log.jsonl in words (the file read, the file
//     edited, the search made), read again every 2 s while it is on the screen;
//   - proposed: the run's summary, the files it changed and its before and after (BeforeAfter),
//     with "Approve", "Reject", "Reply" and "Make it big", and "Try this build" (P4e-R10): the
//     panel says the running app must close first and offers to close it; only then does the
//     bridge record the runner's build, and the app quits; the app's exit path starts the build
//     on this channel once the app has closed (lil_qt::notes_try);
//   - refused: the plain reason and "Resend with pictures masked";
//   - a big note: the orchestrator's state and link;
//   - a draft: "Edit" opens it in the note box (the shell's).
// Each button shows only where the note's state offers its move (NoteStates.offers, which mirrors
// lil-notes' APP_MOVES); every move goes through the bridge, which checks it again, and a refusal
// shows its words. Notes are read through the bridge only (`notes`, the shell's NotesBridge).
//
// Known limit (M1): note markers and the note box beside a pointed part are the main shell
// window's. A part pointed at in a floating dock window or the confirmation window gets its note
// box centred in the main window, with a header naming that window ("In a floating window:
// Home"), and its note gets no note marker; the note itself is whole and listed here.
import QtQuick
import Lilith.UiKit
import "NoteStates.js" as NoteStates

Rectangle {
    id: root

    required property var core
    required property string title
    // The shell (ShellWindow), which DockedPanel sets: its NotesBridge and its note box.
    property var shell: null
    // The NotesBridge.
    property var notes: shell ? shell.notes : null
    // What quits the app after "Try this build" has started the runner's build: Qt.quit when null,
    // else a test's function.
    property var quitHandler: null

    // The filters: "" for every app or state.
    property string appFilter
    property string stateFilter
    property string selectedId
    // Bumped each time the bridge reads its list again, and after each move.
    property int revision: 0
    // Bumped every 2 s while a running note's progress is on the screen.
    property int progressRevision: 0
    // Whether the panel asks the owner to close the app for "Try this build".
    property bool confirmingTry: false
    // The last refusal or failure, in words.
    property string message

    // The reads below take `revision` (or `progressRevision`) as an argument, so their bindings
    // depend on it: a bare `revision;` statement in a binding is compiled away.
    // The notes, newest first: the bridge's rows ({noteId, app, kind, size, state, createdUtc}).
    readonly property var rows: readRows(revision)
    readonly property var shownRows: rows.filter(r => (appFilter === "" || r.app === appFilter)
                                                      && (stateFilter === "" || r.state === stateFilter))
    // The selected note: {note, state}, or null.
    readonly property var selected: readNote(selectedId, revision)
    readonly property string selectedState: selected ? selected.state.state : ""
    readonly property string selectedSize: selected ? selected.state.size : ""
    readonly property var progressLines: readProgress(selectedId, selectedState, progressRevision)
    readonly property var report: readReport(selectedId, selectedState, revision)
    readonly property var pictures: readPictures(selectedId, selectedState, revision)
    // Whether the runner's build folder holds this note's build (H-1): "Try this build" shows
    // only then.
    readonly property bool buildHeld: readBuildHeld(selectedId, selectedState, revision)

    function readBuildHeld(id, state, _revision) {
        return !!notes && id !== "" && state === "proposed" && notes.buildHolds(id)
    }

    function readRows(_revision) {
        const out = []
        if (!notes)
            return out
        const n = notes.rowCount()
        for (let i = n - 1; i >= 0; --i)
            out.push(notes.get(i))
        return out
    }

    // {note, state} of the note `id`, or null.
    function readNote(id, _revision) {
        if (!notes || id === "")
            return null
        const read = notes.noteJson(id)
        return read === "" ? null : JSON.parse(read)
    }

    function readProgress(id, state, _revision) {
        return notes && state === "running" ? JSON.parse(notes.progress(id, 8)) : []
    }

    function readReport(id, state, _revision) {
        if (!notes || state !== "proposed")
            return null
        const text = notes.runReport(id)
        return text === "" ? null : JSON.parse(text)
    }

    function readPictures(id, state, _revision) {
        return notes && state === "proposed" ? JSON.parse(notes.runPictures(id)) : []
    }

    readonly property alias list: list
    readonly property alias appBox: appBox
    readonly property alias stateBox: stateBox
    readonly property alias beforeAfter: beforeAfter
    readonly property alias approveButton: approveButton
    readonly property alias rejectButton: rejectButton
    readonly property alias makeBigButton: makeBigButton
    readonly property alias tryButton: tryButton
    readonly property alias resendButton: resendButton
    readonly property alias editButton: editButton
    readonly property alias replyField: replyField
    readonly property alias replyButton: replyButton
    readonly property alias closeAndTryButton: closeAndTryButton
    readonly property alias cancelTryButton: cancelTryButton
    readonly property alias tryCard: tryCard
    readonly property alias reason: reason
    readonly property alias progress: progress

    color: Theme.surface
    Accessible.role: Accessible.Pane
    Accessible.name: title

    Connections {
        target: root.notes
        ignoreUnknownSignals: true
        function onModelReset() {
            root.revision++
        }
    }

    onSelectedIdChanged: {
        confirmingTry = false
        message = ""
        Qt.callLater(followSelection)
    }

    onShownRowsChanged: Qt.callLater(followSelection)

    function followSelection() {
        list.currentIndex = shownRows.findIndex(r => r.noteId === selectedId)
    }

    function selectRow(i) {
        if (i < 0 || i >= shownRows.length)
            return
        selectedId = shownRows[i].noteId
        list.currentIndex = i
    }

    Timer {
        interval: 2000
        repeat: true
        running: root.visible && root.selectedState === "running"
        onTriggered: root.progressRevision++
    }

    function offers(action) {
        return !!selected && NoteStates.offers(action, selectedSize, selectedState)
    }

    function done(ok) {
        message = ok ? "" : notes.error
        revision++
        return ok
    }

    function approve() { done(notes.approve(selectedId)) }
    function reject() { done(notes.reject(selectedId)) }
    function makeBig() { done(notes.makeBig(selectedId)) }
    function resendMasked() { done(notes.resendMasked(selectedId)) }

    // A reply as typed (its spaces and line breaks kept); a blank one isn't sent.
    function reply() {
        const text = replyField.text
        if (text.trim() !== "" && done(notes.reply(selectedId, text)))
            replyField.text = ""
    }

    function edit() {
        if (shell && shell.openNoteBox)
            shell.openNoteBox(selectedId)
    }

    // "Try this build": first the question, then, once the owner agrees, the start and the quit.
    function askTry() {
        message = ""
        confirmingTry = true
    }

    function closeAndTry() {
        if (!notes.tryBuild(selectedId)) {
            message = notes.error
            return
        }
        confirmingTry = false
        if (quitHandler)
            quitHandler()
        else
            Qt.quit()
    }

    function choices(values, all, word) {
        return [{value: "", text: all}].concat(values.map(v => ({value: v, text: word(v)})))
    }

    function distinct(key) {
        const seen = []
        for (const r of rows) {
            if (seen.indexOf(r[key]) < 0)
                seen.push(r[key])
        }
        return seen.sort()
    }

    Column {
        id: header
        x: Theme.spacing
        y: Theme.spacing
        width: parent.width - 2 * Theme.spacing
        spacing: Theme.spacing

        Row {
            spacing: Theme.spacing

            LComboBox {
                id: appBox
                label: "App"
                width: (header.width - Theme.spacing) / 2
                model: root.choices(root.distinct("app"), "All apps", v => v)
                textRole: "text"
                valueRole: "value"
                onActivated: index => root.appFilter = model[index].value
            }

            LComboBox {
                id: stateBox
                label: "State"
                width: (header.width - Theme.spacing) / 2
                model: root.choices(root.distinct("state"), "All states", NoteStates.word)
                textRole: "text"
                valueRole: "value"
                onActivated: index => root.stateFilter = model[index].value
            }
        }

        Text {
            visible: root.rows.length === 0
            width: parent.width
            text: "No notes yet. The Point and note button in the top bar"
                  + (root.shell && root.shell.keysFor && root.shell.keysFor("notes.pick") !== ""
                     ? ", or " + root.shell.keysFor("notes.pick") + "," : "")
                  + " starts one."
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.textMuted
        }
    }

    ListView {
        id: list
        anchors.top: header.bottom
        anchors.topMargin: Theme.spacing
        x: Theme.spacing
        width: parent.width - 2 * Theme.spacing
        height: Math.max(80, Math.min(contentHeight, (root.height - header.height) * 0.4))
        clip: true
        model: root.shownRows
        activeFocusOnTab: true
        // The selection is the note's id: Up and Down move it; a new list (after each read)
        // keeps it, and the current row follows it.
        keyNavigationEnabled: false
        Keys.onUpPressed: root.selectRow(Math.max(0, currentIndex - 1))
        Keys.onDownPressed: root.selectRow(Math.min(root.shownRows.length - 1, currentIndex + 1))
        Accessible.role: Accessible.List
        Accessible.name: "Notes"

        delegate: Rectangle {
            id: row
            objectName: "noteRow"
            required property var modelData
            required property int index
            readonly property var read: {
                const both = root.readNote(modelData.noteId, root.revision)
                return both ? both.note : null
            }
            width: ListView.view.width
            height: 44
            radius: Theme.radius
            color: modelData.noteId === root.selectedId ? Theme.surfaceRaised : "transparent"
            border.color: list.activeFocus && ListView.isCurrentItem ? Theme.focus : "transparent"
            border.width: Theme.focusWidth

            Accessible.role: Accessible.ListItem
            Accessible.name: NoteStates.word(modelData.state) + ": " + (read ? read.text : "")

            Rectangle {
                x: Theme.spacing
                anchors.verticalCenter: parent.verticalCenter
                width: 10
                height: 10
                radius: 5
                color: NoteStates.colour(row.modelData.state, Theme)
            }

            Column {
                x: Theme.spacing * 2 + 10
                anchors.verticalCenter: parent.verticalCenter
                width: parent.width - x - Theme.spacing

                Text {
                    width: parent.width
                    text: row.read && row.read.text !== "" ? row.read.text.split("\n")[0] : "(no text yet)"
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.text
                }

                Text {
                    width: parent.width
                    text: NoteStates.word(row.modelData.state) + " · " + row.modelData.kind + " · "
                          + row.modelData.size + " · " + row.modelData.app
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: NoteStates.colour(row.modelData.state, Theme)
                    font.pixelSize: Theme.fontSize - 1
                }
            }

            TapHandler {
                onTapped: {
                    root.selectRow(row.index)
                    list.forceActiveFocus(Qt.MouseFocusReason)
                }
            }
        }
    }

    Flickable {
        id: detailView
        objectName: "detailView"
        anchors.top: list.bottom
        anchors.topMargin: Theme.spacing
        anchors.bottom: parent.bottom
        x: Theme.spacing
        width: parent.width - 2 * Theme.spacing
        contentHeight: detail.implicitHeight + Theme.spacing
        clip: true
        visible: root.selected !== null
        boundsBehavior: Flickable.StopAtBounds

        Column {
            id: detail
            width: detailView.width
            spacing: Theme.spacing

            Text {
                objectName: "detailText"
                width: parent.width
                text: root.selected ? root.selected.note.text : ""
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.text
            }

            Text {
                width: parent.width
                visible: text !== ""
                text: root.selected && root.selected.note.picks.length > 0
                      ? "Pointed part: " + NoteStates.label(root.selected.note.picks[0].label_path) : ""
                textFormat: Text.PlainText
                elide: Text.ElideMiddle
                color: Theme.textMuted
            }

            Text {
                objectName: "detailState"
                width: parent.width
                text: root.selected
                      ? NoteStates.word(root.selectedState) + " · " + root.selected.note.kind + " · " + root.selectedSize
                        + " · " + root.selected.note.app
                      : ""
                textFormat: Text.PlainText
                color: root.selected ? NoteStates.colour(root.selectedState, Theme) : Theme.text
            }

            // A reason or detail in words: the worker's (why a run was refused, failed or made big)
            // or the orchestrator's.
            Text {
                id: reason
                objectName: "detailReason"
                width: parent.width
                visible: text !== ""
                text: root.selected && root.selected.state.detail ? root.selected.state.detail : ""
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.text
            }

            // A big note: the orchestrator's state and link, read only and selectable, so the link
            // can be copied.
            TextEdit {
                objectName: "orchestrator"
                width: parent.width
                visible: root.selected !== null && root.selectedSize === "big" && root.selectedState !== "draft"
                text: "The orchestrator's state: " + NoteStates.word(root.selectedState)
                      + (root.selected && root.selected.state.link ? "\nLink: " + root.selected.state.link : "")
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.Wrap
                readOnly: true
                selectByMouse: true
                color: Theme.textMuted
                selectionColor: Theme.accent
            }

            Column {
                id: progress
                objectName: "progress"
                width: parent.width
                visible: root.selectedState === "running"
                spacing: 2

                Text {
                    text: root.progressLines.length > 0 ? "Progress" : "Starting…"
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                }

                Repeater {
                    model: root.progressLines

                    Text {
                        required property var modelData
                        width: progress.width
                        text: modelData
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: Theme.text
                        font.pixelSize: Theme.fontSize - 1
                    }
                }
            }

            Text {
                objectName: "summary"
                width: parent.width
                visible: text !== ""
                text: {
                    const r = root.report
                    if (!r)
                        return ""
                    const summary = r.model_report && r.model_report.summary ? r.model_report.summary : ""
                    // A binary file has no line counts (null): it is named as one.
                    const counts = f => typeof f.added === "number" && typeof f.deleted === "number"
                                        ? "+" + f.added + " −" + f.deleted : "binary"
                    const files = r.diff && r.diff.files ? r.diff.files.map(f => f.path + " (" + counts(f) + ")") : []
                    return summary + (files.length > 0 ? (summary !== "" ? "\n" : "") + "Changed: " + files.join(", ") : "")
                }
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.text
            }

            BeforeAfter {
                id: beforeAfter
                width: parent.width
                visible: root.selectedState === "proposed"
                pictures: root.pictures
            }

            Text {
                objectName: "noPictures"
                width: parent.width
                visible: root.selectedState === "proposed" && root.pictures.length === 0
                text: "This run has no before and after pictures."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.textMuted
            }

            Flow {
                width: parent.width
                spacing: Theme.spacing

                LButton {
                    id: editButton
                    visible: root.selectedState === "draft"
                    text: "Edit"
                    onClicked: root.edit()
                }
                LButton {
                    id: approveButton
                    visible: root.offers("approve")
                    primary: true
                    text: "Approve"
                    onClicked: root.approve()
                }
                LButton {
                    id: rejectButton
                    visible: root.offers("reject")
                    text: "Reject"
                    onClicked: root.reject()
                }
                LButton {
                    id: makeBigButton
                    visible: root.offers("makeBig")
                    text: "Make it big"
                    onClicked: root.makeBig()
                }
                LButton {
                    id: tryButton
                    visible: root.offers("tryBuild") && root.buildHeld
                    text: "Try this build"
                    onClicked: root.askTry()
                }
                LButton {
                    id: resendButton
                    visible: root.offers("resendMasked")
                    text: "Resend with pictures masked"
                    onClicked: root.resendMasked()
                }
            }

            Text {
                objectName: "buildNotHeld"
                width: parent.width
                visible: root.offers("tryBuild") && !root.buildHeld
                text: "The runner's build is of another note now, so this one can't be tried."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.textMuted
            }

            // P4e-R10: the running app closes before the runner's build starts.
            LCard {
                id: tryCard
                width: parent.width
                visible: root.confirmingTry
                title: "Try this build"

                Column {
                    width: parent.width
                    spacing: Theme.spacing

                    Text {
                        objectName: "tryWords"
                        width: parent.width
                        text: "LILITH has to close before this build can start. Close LILITH now? The build "
                              + "starts once LILITH has closed."
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        color: Theme.text
                    }

                    Row {
                        spacing: Theme.spacing

                        LButton {
                            id: closeAndTryButton
                            primary: true
                            text: "Close and try this build"
                            onClicked: root.closeAndTry()
                        }
                        LButton {
                            id: cancelTryButton
                            text: "Cancel"
                            onClicked: root.confirmingTry = false
                        }
                    }
                }
            }

            Row {
                visible: root.offers("reply")
                width: parent.width
                spacing: Theme.spacing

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
        }
    }
}
