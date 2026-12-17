// The Point and note panel (plan 4e, Task 9; QA-092, QA-096; Panels.js id `notes`): every note
// of every app in this channel's store, newest first, filtered by app and by state, with the
// selected note's details below. A note's state is live: the shell polls while this panel or a
// note marker is on the screen (P4e-R8), and the list follows the bridge's reads.
//
// The selected note shows its text, pointed part, kind, size and state, and by its state:
//   - running: its progress, the last lines of run/log.jsonl in words (the file read, the file
//     edited, the search made), read again every 2 s while it is on the screen;
//   - proposed: the run's summary and the files it changed, then the change itself in a
//     scrollable monospace view, read first (P4e-R13): exactly the code that will run, read whole
//     from git each time it shows (NotesBridge.changeDiff, never run/diff.patch and never
//     scrubbed), each hidden or direction-changing character shown by its code (⟨U+202E⟩) under a
//     line that says the change holds some, and in words why when it can't be shown whole (too
//     large, or not readable), never a part of it; "Run checks", which asks the worker for its
//     suites and before and after pictures, with one status line that follows run/checks.json
//     (read again every 2 s while they run); its before and after (BeforeAfter), and for each
//     changed part no grab test covers, a line saying it has no picture; "Approve", "Reject",
//     "Reply" and "Make it big", none of which waits for the checks; and "Try this build"
//     (P4e-R10), shown only while the runner's build is this note's: it opens that build beside
//     this app, on the note's own test channel with an empty test root, and stops nothing
//     (lil_qt::notes_try);
//   - refused: the plain reason and "Resend with pictures masked";
//   - a big note: the orchestrator's state and link;
//   - a draft: "Edit" opens it in the note box (the shell's).
// When the note runner couldn't start (its lil.exe isn't beside the app, or the start failed), a
// line under the filters says that small notes stay queued and what to do (the bridge's
// `workerProblem`, lil_qt::notes_worker).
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

    // The filters: "" for every app or state.
    property string appFilter
    property string stateFilter
    property string selectedId
    // Bumped each time the bridge reads its list again, and after each move.
    property int revision: 0
    // Bumped every 2 s while a running note's progress is on the screen.
    property int progressRevision: 0
    // Bumped every 2 s while the selected note's checks are asked for or running.
    property int checksRevision: 0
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
    readonly property var pictures: readPictures(selectedId, selectedState, revision + checksRevision)
    // The change the owner reads, {text, hidden, why} (NotesBridge.changeDiff), or null; its
    // text ("" when it can't be shown); and where its checks are: {state, words, files,
    // grabsLeftOut} (NotesBridge.checksStatus), or null.
    readonly property var change: readChange(selectedId, selectedState, revision)
    readonly property string diffText: change ? change.text : ""
    readonly property var checks: readChecks(selectedId, selectedState, revision + checksRevision)
    readonly property bool checksRunning: !!checks && (checks.state === "requested" || checks.state === "running")
    readonly property bool checksEnded: !!checks && (checks.state === "passed" || checks.state === "failed")
    // Whether the runner's build folder holds this note's build (H-1): "Try this build" shows
    // only then.
    readonly property bool buildHeld: readBuildHeld(selectedId, selectedState, revision)

    // Whether the runner has a build at all (L-13): without one, the line says there is none
    // yet, never that it is another note's.
    readonly property bool anyBuild: readAnyBuild(selectedId, selectedState, revision)

    function readBuildHeld(id, state, _revision) {
        return !!notes && id !== "" && state === "proposed" && notes.buildHolds(id)
    }

    function readAnyBuild(id, state, _revision) {
        return !!notes && id !== "" && state === "proposed" && notes.hasBuild()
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

    function readChange(id, state, _revision) {
        if (!notes || state !== "proposed")
            return null
        const text = notes.changeDiff(id)
        return text === "" ? null : JSON.parse(text)
    }

    function readChecks(id, state, _revision) {
        if (!notes || state !== "proposed")
            return null
        const text = notes.checksStatus(id)
        return text === "" ? null : JSON.parse(text)
    }

    readonly property alias list: list
    readonly property alias appBox: appBox
    readonly property alias stateBox: stateBox
    readonly property alias beforeAfter: beforeAfter
    readonly property alias approveButton: approveButton
    readonly property alias rejectButton: rejectButton
    readonly property alias makeBigButton: makeBigButton
    readonly property alias tryButton: tryButton
    readonly property alias runChecksButton: runChecksButton
    readonly property alias checksLine: checksLine
    readonly property alias diffView: diffView
    readonly property alias hiddenBanner: hiddenBanner
    readonly property alias changeUnread: changeUnread
    readonly property alias noPictureParts: noPictureParts
    readonly property alias resendButton: resendButton
    readonly property alias editButton: editButton
    readonly property alias replyField: replyField
    readonly property alias replyButton: replyButton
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
        // How "Try this build" went, once its thread is done (L-14).
        function onTried(ok) {
            if (!ok)
                root.message = root.notes.error
        }
    }

    onSelectedIdChanged: {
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

    Timer {
        interval: 2000
        repeat: true
        running: root.visible && root.checksRunning
        onTriggered: root.checksRevision++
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
    // "Run checks": the suites and pictures, asked for once the change is read (P4e-R13).
    function runChecks() { done(notes.runChecks(selectedId)) }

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

    // "Try this build": the runner's build opens beside this app; this app stays as it is.
    function tryBuild() {
        message = notes.tryBuild(selectedId) ? "" : notes.error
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

        // Why small notes stay queued, and what to do (P4e-R9).
        Text {
            id: workerLine
            visible: text !== ""
            width: parent.width
            text: root.notes ? root.notes.workerProblem : ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.danger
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
        // Not "Notes": that word is the region notes' (Inspector, Review).
        Accessible.name: "Point and note notes"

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

            // Why the change can't be shown, in words: it is shown whole or not at all.
            Text {
                id: changeUnread
                objectName: "changeUnread"
                width: parent.width
                visible: text !== ""
                text: root.change && root.change.why ? root.change.why : ""
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.danger
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            // Above the change, when it holds a character that hides text or changes its
            // direction: each is shown by its code in the change.
            Text {
                id: hiddenBanner
                objectName: "hiddenBanner"
                width: parent.width
                visible: !!root.change && root.change.hidden === true && root.diffText !== ""
                text: "This change holds hidden or direction-changing characters. Each is shown "
                      + "by its code, such as \u27E8U+202E\u27E9."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.danger
                font.bold: true
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            // The change itself, read before anything of it runs (P4e-R13): read only and
            // selectable, monospace, in a scrollable view of its own.
            Rectangle {
                width: parent.width
                height: Math.min(diffView.implicitHeight + 2 * Theme.spacing, 320)
                visible: root.diffText !== ""
                color: Theme.bg
                radius: Theme.radius

                Flickable {
                    id: diffBox
                    objectName: "diffBox"
                    anchors.fill: parent
                    anchors.margins: Theme.spacing
                    contentWidth: diffView.implicitWidth
                    contentHeight: diffView.implicitHeight
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds

                    TextEdit {
                        id: diffView
                        text: root.diffText
                        textFormat: TextEdit.PlainText
                        readOnly: true
                        selectByMouse: true
                        selectByKeyboard: true
                        activeFocusOnTab: true
                        wrapMode: TextEdit.NoWrap
                        color: Theme.text
                        selectionColor: Theme.accent
                        selectedTextColor: Theme.bg
                        font.family: "Consolas"
                        font.pixelSize: Theme.fontSize - 1
                        Accessible.role: Accessible.EditableText
                        Accessible.name: "The change"
                        Accessible.readOnly: true
                    }
                }
            }

            Row {
                visible: root.offers("runChecks")
                width: parent.width
                spacing: Theme.spacing

                LButton {
                    id: runChecksButton
                    text: "Run checks"
                    enabled: !root.checksRunning
                    onClicked: root.runChecks()
                }
                Text {
                    id: checksLine
                    objectName: "checksLine"
                    width: parent.width - runChecksButton.width - parent.spacing
                    anchors.verticalCenter: runChecksButton.verticalCenter
                    text: root.checks ? root.checks.words : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: !root.checks ? Theme.textMuted
                           : root.checks.state === "failed" ? Theme.danger
                           : root.checks.state === "passed" ? Theme.ok : Theme.textMuted
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }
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
                text: root.checksEnded ? "These checks made no before and after pictures."
                                       : "The before and after pictures come with the checks."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.textMuted
            }

            // A changed part that no grab test covers has no picture (Appendix K, "Run checks").
            Repeater {
                id: noPictureParts
                model: root.checksEnded && root.checks.files ? root.checks.files.filter(f => f.grabs.length === 0) : []

                Text {
                    required property var modelData
                    objectName: "noPicturePart"
                    width: detail.width
                    text: modelData.path + ": No picture for this part; use Try this build"
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: Theme.textMuted
                }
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
                    onClicked: root.tryBuild()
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
                text: root.anyBuild
                      ? "The runner's build is of another note now, so this one can't be tried."
                      : "No build of this note yet."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.textMuted
            }

            Text {
                objectName: "tryWords"
                width: parent.width
                visible: tryButton.visible
                text: "Opens beside this app on an empty test workspace. It runs the proposed change with your rights: read the change first."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.textMuted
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
