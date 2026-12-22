// "Add a backup drive" (OPS-051, OPS-084; Appendix L "Adding a drive"): the drives that could hold
// backups (`backup.destinations`' `candidates`), each "<volume label, or Unnamed drive> (<root>),
// <size> free", the ones that can't with their reason in words; the field "Name"; "Add"; and, with
// no drive listed, "Look again". A drive that can hold backups is a toggle button: picking one
// unpicks the others. Under a drive that already holds LILITH backups no destination here names
// (`has_backups`, usable or not, after any reason line), a line says `lil backup reconnect` takes
// them back; adding it still works. An older core sends no `has_backups`, and nothing shows.
//
// "Add" calls `backup.destination_add`, which asks a confirmation of every caller: the shared dialog
// shows it (`confirmationAsked`, which the panel hands to the shell's Confirmations panel), and the
// call stays open until it is answered. Its answer goes to `added(destination, sheetText)`: the
// recovery sheet's text when this call made the password, else "". The answer is read once in the
// handler and kept nowhere here. A refusal, a denial and an expiry are said in the core's words.
//
// While the add is out a line says so: "Waiting for your answer in Confirmations." while its
// confirmation is pending (from the call's `pending` until the `confirmations` topic says that
// confirmation was answered, expired or cancelled), else "Adding <name>…" (the name typed, else
// the drive's volume label, else "Unnamed drive"). A `snapshot` or `resync_required` on that topic
// (events may have been missed) reads the confirmation again (`app/confirmation.get`): the wait
// ends only when it answers a state other than `pending`; any error, `confirm.unknown` included,
// keeps it (as the app's Core keeps waiting on an unknown one), and the call settling ends it.
//
// An add that takes 15 s past its confirmation says so (SlowWait), with no button of its own:
// "Back", there all along, goes back to the panel. The add is never stopped (its answer carries
// the recovery sheet, and a sheet that isn't shown undoes the add): its answer still comes here,
// and the panel shows the sheet when it does.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.UiKit
import "BackupWords.js" as Words

Column {
    id: root

    required property var core

    signal confirmationAsked(string confirmationId)
    signal added(var destination, string sheetText)
    signal back()

    // How long the add is waited on before it is said to be slow (SlowWait).
    property int slowAfter: 15000

    // `backup.destinations`' answer, null until it is read.
    property var answer: null
    property var readError: null
    property bool reading: false
    // The candidate picked (its volume GUID), "" for none.
    property string picked: ""
    // The add that is out.
    property var _call: null
    readonly property bool adding: _call !== null
    // The name the add that is out shows, as shown text.
    property string addingName: ""
    // The confirmation the add that is out waits for, "" for none (or once it was answered).
    property string awaitedConfirmation: ""
    property var _confirmations: null
    readonly property string addingText: !adding ? ""
                                         : awaitedConfirmation !== "" ? "Waiting for your answer in Confirmations."
                                         : "Adding " + addingName + "\u2026"
    // The last add's refusal, in the core's words, and the error it came from (its `detail`
    // shows under it, collapsed).
    property string problem: ""
    property var problemError: null
    readonly property alias problemDetails: problemDetails
    readonly property alias readDetails: readDetails

    readonly property var candidates: answer && answer.candidates ? answer.candidates : []
    readonly property alias candidateRepeater: candidateRepeater
    readonly property alias nameField: nameField
    readonly property alias addButton: addButton
    readonly property alias lookAgainButton: lookAgainButton
    readonly property alias backButton: backButton
    readonly property alias problemText: problemText
    readonly property alias addingLine: addingLine
    readonly property alias addWait: addWait

    spacing: Theme.spacing

    // Reads the drives again, and forgets the pick and the last refusal.
    function open() {
        picked = ""
        problem = ""
        nameField.text = ""
        read()
    }

    function read() {
        reading = true
        readError = null
        CoreCall.call(core, "backup.destinations", {}, {
            owner: root,
            ok: r => {
                root.reading = false
                root.answer = r.structured || null
                if (!root.candidates.some(c => c.volume_guid === root.picked && !c.why_not))
                    root.picked = ""
            },
            error: e => {
                root.reading = false
                root.readError = e
            }
        })
    }

    function add() {
        if (picked === "" || adding)
            return
        problem = ""
        const args = {kind: "drive", volume_guid: picked}
        if (nameField.text.trim() !== "")
            args.label = nameField.text
        const drive = candidates.find(c => c.volume_guid === picked)
        addingName = args.label ? Words.shown(core, args.label, 64)
                   : drive && drive.label ? Words.shown(core, drive.label, 64) : "Unnamed drive"
        _call = CoreCall.call(core, "backup.destination_add", args, {
            owner: root,
            pending: p => {
                if (p && typeof p.confirmation_id === "string") {
                    root.awaitConfirmation(p.confirmation_id)
                    root.confirmationAsked(p.confirmation_id)
                }
            },
            ok: r => {
                root.addEnded()
                const s = r.structured || {}
                root.added(s.destination || null, s.recovery_sheet ? String(s.recovery_sheet.text) : "")
            },
            error: e => {
                root.addEnded()
                root.problemError = e || null
                root.problem = Words.shown(root.core, e && e.message ? e.message : "The core didn't answer.", 400)
            }
        })
    }

    // Follows the `confirmations` topic until confirmation `id` is answered, expires or is cancelled.
    function awaitConfirmation(id) {
        awaitedConfirmation = id
        if (!_confirmations)
            _confirmations = CoreCall.subscribe(core, "confirmations", root, (kind, seq, data) => {
                if (kind === "snapshot" || kind === "resync_required") {
                    root.readWait()
                    return
                }
                const c = kind === "event" && data ? data.confirmation : null
                if (c && c.id === root.awaitedConfirmation && data.kind !== "pending")
                    root.endWait()
            })
    }

    // Whether the confirmation waited for is still pending, read again.
    function readWait() {
        const id = awaitedConfirmation
        if (id === "")
            return
        CoreCall.appCall(core, "app/confirmation.get", {confirmation_id: id}, {
            owner: root,
            ok: r => {
                const state = r && r.confirmation ? r.confirmation.state : undefined
                if (id === root.awaitedConfirmation && typeof state === "string" && state !== "pending")
                    root.endWait()
            }
        })
    }

    function endWait() {
        awaitedConfirmation = ""
        if (_confirmations) {
            _confirmations.unsubscribe()
            _confirmations = null
        }
    }

    function addEnded() {
        endWait()
        _call = null
        addingName = ""
    }

    Text {
        width: parent.width
        text: "Add a backup drive"
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize + 2
        font.bold: true
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    Text {
        width: parent.width
        text: "Pick a drive for your backups. LILITH keeps them in a folder named LILITH-Backups on it."
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Text {
        width: parent.width
        visible: !!root.readError
        text: root.readError ? Words.shown(root.core, root.readError.message || "", 400) : ""
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    ErrorDetails {
        id: readDetails
        width: parent.width
        core: root.core
        detail: root.readError && root.readError.detail ? root.readError.detail.text : ""
    }

    Repeater {
        id: candidateRepeater
        model: root.candidates
        delegate: Column {
            id: candidate
            required property var modelData
            readonly property bool usable: !modelData.why_not
            readonly property string driveText: Words.candidateText(root.core, modelData)
            readonly property string reasonText: Words.candidateReason(root.core, modelData)
            readonly property alias pickButton: pickButton
            readonly property alias driveLine: driveLine
            readonly property alias reasonLine: reasonLine
            readonly property alias backupsLine: backupsLine
            width: root.width
            spacing: 2

            LButton {
                id: pickButton
                visible: candidate.usable
                width: Math.min(implicitWidth, parent.width)
                text: candidate.driveText
                checkable: true
                checked: root.picked === candidate.modelData.volume_guid
                // Picked shows as the accent fill.
                primary: checked
                onClicked: {
                    const guid = candidate.modelData.volume_guid
                    root.picked = root.picked === guid ? "" : guid
                    // The click toggled `checked` itself: the pick decides it again.
                    checked = Qt.binding(() => root.picked === candidate.modelData.volume_guid)
                }
            }

            Text {
                id: driveLine
                visible: !candidate.usable
                width: parent.width
                text: candidate.driveText
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                id: reasonLine
                visible: !candidate.usable
                x: Theme.spacing
                width: parent.width - x
                text: candidate.reasonText
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                id: backupsLine
                visible: candidate.modelData.has_backups === true
                x: Theme.spacing
                width: parent.width - x
                text: "This drive already holds LILITH backups. To use them on this PC, run "
                      + "lil backup reconnect in a terminal instead of adding the drive. It asks for "
                      + "the password on your recovery sheet."
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
    }

    Text {
        width: parent.width
        visible: !!root.answer && root.candidates.length === 0
        text: "No other drive is connected. Connect an external drive, then press Look again."
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Text {
        text: "Name"
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }
    LTextField {
        id: nameField
        width: Math.min(parent.width, 360)
        label: "Name"
        maximumLength: 64
    }

    Text {
        id: addingLine
        width: parent.width
        visible: root.adding
        text: root.addingText
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    SlowWait {
        id: addWait
        width: parent.width
        waiting: root.adding && root.awaitedConfirmation === ""
        after: root.slowAfter
    }

    Text {
        id: problemText
        width: parent.width
        visible: text !== ""
        text: root.problem
        textFormat: Text.PlainText
        color: Theme.warning
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    ErrorDetails {
        id: problemDetails
        width: parent.width
        core: root.core
        detail: root.problem !== "" && root.problemError && root.problemError.detail
                ? root.problemError.detail.text : ""
    }

    Flow {
        width: parent.width
        spacing: Theme.spacing

        LButton {
            id: addButton
            primary: true
            text: "Add"
            enabled: root.picked !== "" && !root.adding
            onClicked: root.add()
        }

        LButton {
            id: lookAgainButton
            visible: (!!root.answer && root.candidates.length === 0) || !!root.readError
            text: "Look again"
            enabled: !root.reading
            onClicked: root.read()
        }

        LButton {
            id: backButton
            text: "Back"
            onClicked: root.back()
        }
    }
}
