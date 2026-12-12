// Review's sign-off bar (APP-112, CORE-026, CORE-027; P4c-R12; Appendix H `asset.signoff`), shown
// while the asset has an open round. A sign-off seals from one run (one round), so:
//   - the takes chosen are the takes flagged pick, named by round and number ("Round 2: takes 1
//     and 3"); with none the bar says to flag one as a pick (P); with picks in more than one round
//     it names them and says to clear the picks in all but one;
//   - the bump is a one-of-three choice (major, minor, patch), each with the version it gives from
//     `nextVersions`, `proposedBump` chosen again whenever the shown asset changes (a choice made
//     stays while the asset stays); the arrow keys, Space, Return and the mouse change it, and a
//     letter or digit typed while it has the keyboard changes nothing (no type-ahead to "Patch"
//     from a P meant as a pick);
//   - one check box per other open round, unchecked at first; a checked round is "pinned" (it goes
//     in `keep_runs`); the words: "Other open rounds for this version are rejected at sign-off
//     unless you keep them." The boxes are a model kept in place (RunRows.sync), so a take landing
//     or a round opening keeps each box, its tick and its keyboard; a round that closed loses its
//     box;
//   - Sign off asks the panel (`signOff(runId, takes, bump, keepRuns)`, the takes ascending): it is
//     on when exactly one open round holds picks, the core is ready, the asset isn't gone, no
//     sign-off is out or settling (`busy`) and the panel's own edits have landed (`waiting`: the bar
//     says "Waiting for your last edits."). When it turns off while it has the keyboard,
//     `keyboardLost()` lets the panel give the keyboard to the grid.
// A refusal (`refusal`, the core's words through Core.shownText) shows plain, two lines at most,
// whole in its tooltip, which shows on hover and, when the text is cut, on keyboard focus (it is
// then a tab stop); the panel clears it at the next sign-off or another asset.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "RunRows.js" as RunRows

Rectangle {
    id: root

    // The open rounds (RoundGrid.rounds: [{round, run_id, first, count}]) and their picks
    // (RoundGrid.picks: {run_id: [take]}).
    property var rounds: []
    property var picks: ({})
    // `{major, minor, patch}` and `minor` or `patch` (AssetDetail.nextVersions, proposedBump).
    property var nextVersions: ({})
    property string proposedBump
    // The shown asset (without its version): a change chooses the proposed bump again.
    property string assetKey
    // A sign-off is out or settling; the panel's edits are out or not read back yet; the asset is
    // gone.
    property bool busy: false
    property bool waiting: false
    property bool gone: false
    // The core's words for the last refusal, or "".
    property string refusal

    signal signOff(string runId, var takes, string bump, var keepRuns)
    signal keyboardLost()

    // The rounds that hold picks, the one signed off (when there is exactly one), and the others.
    readonly property var pickRounds: rounds.filter(r => (picks[r.run_id] || []).length > 0)
                                            .map(r => ({round: r.round, run_id: r.run_id, picks: picks[r.run_id]}))
    readonly property var signedRound: pickRounds.length === 1 ? pickRounds[0] : null
    readonly property var otherRounds: signedRound ? rounds.filter(r => r.run_id !== signedRound.run_id) : []
    readonly property bool canSignOff: !!signedRound && !busy && !waiting && !gone
    // The bump chosen: the user's while the asset stays, else the proposed one.
    readonly property string bump: _chosen !== "" ? _chosen : proposedBump !== "" ? proposedBump : "minor"
    readonly property var bumps: ["major", "minor", "patch"]
    // The rounds kept open: {run_id: true}.
    property var kept: ({})

    property string _chosen

    onAssetKeyChanged: {
        _chosen = ""
        kept = {}
        refusal = ""
    }
    onBumpChanged: bumpChoice.currentIndex = bumps.indexOf(bump)
    onOtherRoundsChanged: RunRows.sync(keepModel, otherRounds)
    Component.onCompleted: {
        _nameBumps()
        RunRows.sync(keepModel, otherRounds)
    }

    // The other open rounds, `{round, run_id}`, for the keep boxes.
    ListModel { id: keepModel }
    onNextVersionsChanged: _nameBumps()

    // "Minor: 1.2.0": each bump with the version it gives.
    function _nameBumps() {
        const next = nextVersions || {}
        for (let i = 0; i < bumps.length; ++i) {
            const b = bumps[i]
            bumpModel.setProperty(i, "text", b.charAt(0).toUpperCase() + b.slice(1) + ": "
                                  + Core.shownText(String(next[b] || "?"), 40))
        }
    }

    ListModel {
        id: bumpModel
        ListElement { value: "major"; text: "Major" }
        ListElement { value: "minor"; text: "Minor" }
        ListElement { value: "patch"; text: "Patch" }
    }

    // "take 3", "takes 1 and 3", "takes 1, 3 and 4".
    function takesWords(list) {
        if (list.length === 1)
            return "take " + list[0]
        return "takes " + list.slice(0, -1).join(", ") + " and " + list[list.length - 1]
    }

    // "2", "2 and 3", "1, 2 and 3".
    function numbersWords(list) {
        return list.length === 1 ? String(list[0]) : list.slice(0, -1).join(", ") + " and " + list[list.length - 1]
    }

    function chosenWords() {
        if (pickRounds.length === 0)
            return "No take is picked yet."
        const parts = pickRounds.map(r => "round " + r.round + ": " + takesWords(r.picks))
        const text = parts.join("; ")
        return text.charAt(0).toUpperCase() + text.slice(1)
    }

    function hintWords() {
        if (waiting)
            return "Waiting for your last edits."
        if (pickRounds.length === 0)
            return "Flag a take as a pick (P) to sign it off."
        if (pickRounds.length > 1)
            return "A sign-off takes one round, and rounds " + numbersWords(pickRounds.map(r => r.round))
                   + " hold picks: clear the picks in all but one."
        return ""
    }

    function setKept(runId, on) {
        const next = Object.assign({}, kept)
        if (on)
            next[runId] = true
        else
            delete next[runId]
        kept = next
    }

    function signOffNow() {
        if (!canSignOff)
            return
        const keep = otherRounds.filter(r => kept[r.run_id]).map(r => r.run_id)
        signOff(signedRound.run_id, signedRound.picks.slice().sort((a, b) => a - b), bump, keep)
    }

    objectName: "signoffBar"
    implicitHeight: column.implicitHeight + 2 * Theme.spacing
    color: Theme.surface
    border.width: 1
    border.color: Theme.surfaceRaised

    Accessible.role: Accessible.Grouping
    Accessible.name: "Sign off"

    Column {
        id: column
        x: Theme.spacing
        y: Theme.spacing
        width: root.width - 2 * Theme.spacing
        spacing: Theme.spacing / 2

        Row {
            width: parent.width
            spacing: Theme.spacing * 2

            Column {
                width: parent.width - controls.width - parent.spacing
                spacing: 2

                Text {
                    objectName: "chosenText"
                    width: parent.width
                    text: root.chosenWords()
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    font.bold: true
                    Accessible.role: Accessible.StaticText
                    Accessible.name: "Takes chosen: " + text
                }

                Text {
                    objectName: "signoffHint"
                    width: parent.width
                    visible: text !== ""
                    text: root.hintWords()
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                }
            }

            Row {
                id: controls
                spacing: Theme.spacing

                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Version"
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                }

                LComboBox {
                    id: bumpChoice
                    objectName: "bumpChoice"
                    width: 160
                    label: "Version bump"
                    enabled: !root.busy && !root.gone
                    textRole: "text"
                    valueRole: "value"
                    // One model for good, its texts changed in place: a new model would choose its
                    // first entry again.
                    model: bumpModel
                    currentIndex: root.bumps.indexOf(root.bump)
                    onActivated: index => root._chosen = root.bumps[index]
                    // No type-ahead: a letter, digit or sign typed here changes nothing.
                    Keys.onPressed: event => {
                        if (event.text.length > 0 && event.text.split("").every(c => c > " "))
                            event.accepted = true
                    }
                }

                LButton {
                    id: signButton
                    objectName: "signoffButton"
                    primary: true
                    requiresCore: true
                    text: root.busy ? "Signing off…" : "Sign off"
                    enabled: root.canSignOff
                    onClicked: root.signOffNow()
                    onActiveFocusChanged: if (!activeFocus && !enabled) root.keyboardLost()
                }
            }
        }

        // The other open rounds, to keep open (pinned) or let be rejected.
        Flow {
            width: parent.width
            spacing: Theme.spacing
            visible: root.otherRounds.length > 0

            Text {
                objectName: "keepNote"
                width: parent.width
                elide: Text.ElideRight
                text: "Other open rounds for this version are rejected at sign-off unless you keep them."
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
            }

            Repeater {
                id: keepRepeater
                model: keepModel
                delegate: LCheckBox {
                    required property int round
                    required property string run_id
                    objectName: "keepRound_" + run_id
                    requiresCore: true
                    enabled: !root.busy && !root.gone
                    checked: !!root.kept[run_id]
                    text: "Round " + round + (checked ? " (pinned)" : "")
                    onToggled: root.setKept(run_id, checked)
                }
            }
        }

        Text {
            id: refusalText
            objectName: "signoffRefusal"
            // The whole refusal, for the tooltip, and the tooltip.
            readonly property string toolTipText: root.refusal
            readonly property alias tip: refusalTip
            width: parent.width
            activeFocusOnTab: visible && truncated
            visible: root.refusal !== ""
            text: root.refusal
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            color: Theme.danger
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: "Not signed off: " + root.refusal

            Accessible.focusable: refusalText.activeFocusOnTab

            Rectangle {
                anchors.fill: parent
                anchors.margins: -2
                visible: refusalText.activeFocus
                color: "transparent"
                radius: Theme.radius
                border.width: Theme.focusWidth
                border.color: Theme.focus
            }

            HoverHandler { id: refusalHover }
            PlainToolTip {
                id: refusalTip
                visible: (refusalHover.hovered || refusalText.activeFocus) && refusalText.truncated
                text: refusalText.toolTipText
            }
        }
    }
}
