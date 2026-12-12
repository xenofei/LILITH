// The automatic pick's banner (CORE-052, APP-112; Appendix H `signed_off.auto_pick`), shown while
// the approved version was picked automatically (`AssetDetail.autoPick`: that version's sealing
// run's `signed_off.auto_pick` as written, `{picked, reason, candidates: [{file, gates,
// vision_score?, vision_reason?}]}`, plus `version` and `run_id`, the run it is the record of). It
// gives the version and the reason as the record gives it (its underscores as spaces), then one row
// per take of that run, with that take's gate results (QaChips: each gate's name and verdict,
// generically) and its vision score and reason when the record has them; the take picked is marked.
// Every other take's row has Override, the spec's one click: the panel signs that take off instead,
// as the next version
// (`overrideRequested`: `asset.signoff {run_id: autoPick.run_id, takes: [n], overrides: <version>,
// keep_runs}` with no bump). Override never rejects a round: the panel sends every other open round
// in `keep_runs`, and the banner says "Open rounds stay open." while the asset has one. Override is
// off while a sign-off is out or settling or the panel's own edits haven't landed (`busy`); when it
// turns off while it has the keyboard, `keyboardLost()` lets the panel give the keyboard to the
// grid.
//
// Where the rows come from: the run's takes in the detail's `takes` model, by `run_id` (a sealed
// run's takes stay listed there, `open` false, each with its primary's `file`), each joined to the
// record's candidate of the same file (as written, else without regard to case); a take the record
// doesn't list has no gate results. When the model has no take of that run, the rows are the
// record's candidates by file name, with no take number and no Override.
//
// Every text from the record (reason, gate names and verdicts, file names) is untrusted: plain
// text through Core.shownText, single line, elided. A refusal of an Override shows as the bar's
// does: plain, two lines at most, whole in its tooltip (on hover, and on keyboard focus when cut).
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "TakeRoles.js" as TakeRoles

Rectangle {
    id: root

    // The panel's AssetDetail.
    property var detail: null
    // A sign-off is out or settling, or the panel's edits are out or not read back yet; the asset
    // is gone.
    property bool busy: false
    property bool gone: false
    // The asset's open rounds (how many): they stay open after an Override.
    property int openRounds: 0
    // The core's words for the last refused Override, or "".
    property string refusal

    signal overrideRequested(string runId, int take, string version)
    signal keyboardLost()

    readonly property var autoPick: detail ? detail.autoPick : null
    readonly property string version: autoPick ? Core.shownText(String(autoPick.version || ""), 40) : ""
    // The record's reason id with its underscores as spaces ("lowest_seed" reads "lowest seed").
    readonly property string reason: autoPick ? Core.shownText(String(autoPick.reason === undefined ? "" : autoPick.reason), 200).replace(/_/g, " ") : ""
    // The run that sealed the version (`autoPick.run_id`; "" when the model has no take of it, and
    // so no Override), and the rows:
    // [{take (0 for none), file, picked, gates, score, scoreReason}].
    property string runId
    property var rows: []

    // AssetDetail's `takes` roles (TakeRoles.js).
    readonly property int _runIdRole: TakeRoles.role("run_id")
    readonly property int _takeRole: TakeRoles.role("take")
    readonly property int _fileRole: TakeRoles.role("file")

    Connections {
        target: root.detail
        function onUpdated() { root.refresh() }
    }

    function sameFile(a, b) {
        return a === b || String(a).toLowerCase() === String(b).toLowerCase()
    }

    function refresh() {
        const pick = autoPick
        if (!pick || typeof pick !== "object") {
            runId = ""
            rows = []
            return
        }
        const picked = String(pick.picked || "")
        // A list read from the detail is a sequence, not a JS array: Array.from makes it one.
        const list = pick.candidates
        const candidates = list && typeof list === "object" && typeof list.length === "number"
                           ? Array.from(list).filter(c => c && typeof c === "object") : []
        // The takes of the run the record is of, in the model's order.
        const run = typeof pick.run_id === "string" ? pick.run_id : ""
        const m = detail.takes
        const takes = []
        for (let i = 0; run !== "" && i < m.rowCount(); ++i) {
            const ix = m.index(i, 0)
            if (String(m.data(ix, _runIdRole)) === run)
                takes.push({take: m.data(ix, _takeRole), file: String(m.data(ix, _fileRole))})
        }
        const row = (take, file, c) => ({
            take: take,
            file: Core.shownText(String(file), 120),
            picked: picked !== "" && sameFile(file, picked),
            gates: c && c.gates && typeof c.gates === "object" ? c.gates : null,
            score: c && typeof c.vision_score === "number" ? String(c.vision_score) : "",
            scoreReason: c && c.vision_reason !== undefined ? Core.shownText(String(c.vision_reason), 200) : ""
        })
        if (takes.length > 0) {
            runId = run
            rows = takes.map(t => row(t.take, t.file, candidates.find(c => sameFile(String(c.file), t.file))))
        } else {
            runId = ""
            rows = candidates.map(c => row(0, String(c.file), c))
        }
    }

    objectName: "autoPickBanner"
    implicitHeight: column.implicitHeight + 2 * Theme.spacing
    color: Theme.surface
    radius: Theme.radius
    border.width: 1
    border.color: Theme.accent

    Accessible.role: Accessible.Grouping
    Accessible.name: "Automatic pick of version " + version

    Column {
        id: column
        x: Theme.spacing
        y: Theme.spacing
        width: root.width - 2 * Theme.spacing
        spacing: Theme.spacing / 2

        Text {
            objectName: "autoPickTitle"
            width: parent.width
            text: "Version " + root.version + " was picked automatically. Reason: " + root.reason
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.text
            font.pixelSize: Theme.fontSize
            font.bold: true
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            objectName: "autoPickKeepNote"
            width: parent.width
            visible: root.openRounds > 0
            text: "Open rounds stay open."
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Repeater {
            model: root.rows
            delegate: Item {
                id: pickRow

                required property var modelData
                readonly property int take: modelData.take
                readonly property bool picked: modelData.picked

                objectName: "autoPickRow"
                width: column.width
                height: Math.max(rowLabel.implicitHeight, chips.height, overrideButton.visible ? overrideButton.height : 0) + 2

                Text {
                    id: rowLabel
                    objectName: "autoPickRowLabel"
                    width: 180
                    anchors.verticalCenter: parent.verticalCenter
                    text: (pickRow.take > 0 ? "Take " + pickRow.take : pickRow.modelData.file)
                          + (pickRow.picked ? " · picked" : "")
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: pickRow.picked ? Theme.ok : Theme.text
                    font.pixelSize: Theme.fontSize
                    font.bold: pickRow.picked
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                QaChips {
                    id: chips
                    x: rowLabel.width + Theme.spacing
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.max(0, scoreText.x - x - Theme.spacing)
                    qa: pickRow.modelData.gates
                }

                Text {
                    id: scoreText
                    x: pickRow.width - 120 - 240 - Theme.spacing
                    width: 240
                    anchors.verticalCenter: parent.verticalCenter
                    visible: text !== ""
                    text: pickRow.modelData.score !== ""
                          ? "Vision score " + pickRow.modelData.score
                            + (pickRow.modelData.scoreReason !== "" ? ": " + pickRow.modelData.scoreReason : "")
                          : pickRow.modelData.scoreReason
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize - 1
                }

                LButton {
                    id: overrideButton
                    objectName: "overrideButton"
                    x: pickRow.width - width
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !pickRow.picked && pickRow.take > 0 && root.runId !== ""
                    requiresCore: true
                    text: "Override"
                    enabled: !root.busy && !root.gone
                    Accessible.name: "Override: sign off take " + pickRow.take + " instead"
                    onClicked: root.overrideRequested(root.runId, pickRow.take, String(root.autoPick.version))
                    onActiveFocusChanged: if (!activeFocus && !enabled) root.keyboardLost()
                }
            }
        }

        Text {
            id: overrideText
            objectName: "overrideRefusal"
            readonly property string toolTipText: root.refusal
            readonly property alias tip: overrideTip
            width: parent.width
            visible: root.refusal !== ""
            activeFocusOnTab: visible && truncated
            text: root.refusal
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 2
            elide: Text.ElideRight
            color: Theme.danger
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: "Not signed off: " + root.refusal
            Accessible.focusable: overrideText.activeFocusOnTab

            Rectangle {
                anchors.fill: parent
                anchors.margins: -2
                visible: overrideText.activeFocus
                color: "transparent"
                radius: Theme.radius
                border.width: Theme.focusWidth
                border.color: Theme.focus
            }

            HoverHandler { id: refusalHover }
            PlainToolTip {
                id: overrideTip
                visible: (refusalHover.hovered || overrideText.activeFocus) && overrideText.truncated
                text: overrideText.toolTipText
            }
        }
    }
}
