// Suggested setup: what a setup check suggests while its last result is `info` (owner decision
// 2026-12-20), apart from the findings, since no finding is opened. The suggestions are the core's
// (`diagnostics.checks` rows with a `suggestion`): one line saying what is missing and one button,
// which calls `diagnostics.fix {check, fix}`. That always asks first, naming exactly what it adds;
// nothing changes without your yes. The button is off while its call is open. A run you approved
// that didn't work says why (the suggestion's `failed`), with its error's page. Hidden when there are none.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words

LCard {
    id: root

    required property var core
    // diagnostics.checks' rows, or null.
    property var checks: null

    readonly property var suggested: (checks || []).filter(c => !!c.suggestion)
    readonly property alias repeater: suggestionRepeater

    // What the last button did, by check id: {text, error, prefix}, `error` an ErrorBody that
    // failed after `prefix`.
    property var outcomes: ({})
    // The checks whose button's call is open, by id.
    property var _asking: ({})

    function setOutcome(check, text, error, prefix, waitingFor) {
        const next = Object.assign({}, outcomes)
        next[check] = {text: text, error: error || null, prefix: prefix || "", waitingFor: waitingFor || ""}
        outcomes = next
    }

    readonly property ConfirmationWatch confirmations: ConfirmationWatch {
        core: root.core
        // The answer is in: the line that waited for it goes. A yes runs it, and the check's
        // next run says whether it is still suggested (or why it didn't work: `failed`).
        onEnded: (id, state) => {
            for (const check in root.outcomes) {
                if (root.outcomes[check].waitingFor === id)
                    root.setOutcome(check, "")
            }
        }
    }

    function _setAsking(check, open) {
        const next = Object.assign({}, _asking)
        next[check] = open
        _asking = next
    }

    function run(check) {
        const fix = check.suggestion.fix
        setOutcome(check.id, "")
        _setAsking(check.id, true)
        CoreCall.call(core, "diagnostics.fix", {check: check.id, fix: fix.id}, {
            owner: root,
            ok: r => {
                root._setAsking(check.id, false)
                const s = r.structured || {}
                if (s.pending_confirmation) {
                    // Shown until the confirmation ends, whatever the answer.
                    const id = String(s.pending_confirmation.confirmation_id)
                    root.setOutcome(check.id, Words.waitingLine("the confirmation lists what '" + fix.label + "' adds, and nothing is added unless you approve it."),
                                    null, "", id)
                    root.confirmations.watch(id)
                } else {
                    root.setOutcome(check.id, "Done: " + fix.label + ".")
                }
            },
            error: e => {
                root._setAsking(check.id, false)
                root.setOutcome(check.id, "", e, "\"" + fix.label + "\" didn't run: ")
            }
        })
    }

    visible: suggested.length > 0
    title: "Suggested setup"

    Column {
        width: parent.width
        spacing: Theme.spacing / 2

        Repeater {
            id: suggestionRepeater
            model: root.suggested
            delegate: Column {
                id: entry
                required property var modelData
                width: parent ? parent.width : 0
                spacing: 2

                LineText {
                    objectName: "suggestionLine"
                    text: entry.modelData.suggestion.text
                }
                LButton {
                    objectName: "suggestionButton"
                    requiresCore: true
                    enabled: !root._asking[entry.modelData.id]
                    text: entry.modelData.suggestion.fix.label
                    Accessible.description: "Asks you first"
                    onClicked: root.run(entry.modelData)
                }
                // The last run you approved, when it didn't work.
                ErrorLine {
                    objectName: "suggestionFailed"
                    core: root.core
                    error: entry.modelData.suggestion.failed || null
                    prefix: "The last time you approved it, \"" + entry.modelData.suggestion.fix.label + "\" didn't work: "
                }
                LineText {
                    objectName: "suggestionOutcome"
                    visible: text !== ""
                    text: (root.outcomes[entry.modelData.id] || {}).text || ""
                }
                ErrorLine {
                    objectName: "suggestionError"
                    core: root.core
                    error: (root.outcomes[entry.modelData.id] || {}).error || null
                    prefix: (root.outcomes[entry.modelData.id] || {}).prefix || ""
                }
            }
        }
    }
}
