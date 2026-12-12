// QA chips (P4c-R25; Appendix J "Review"): one chip per check in a map of check id to value, such
// as a take's `qa` value (the run's `qa` block for the take's primary file: workspace-format I5,
// keyed by file name, then check id) or an automatic pick's gate results. Each chip shows the
// check's id and its value (a verdict, a number, true or false) as plain text, generically: there
// is no list of known checks. No map, or an empty one: no chips and no room taken.
//
// The ids and values are untrusted text: through Core.shownText, single line, elided inside the
// chip, which is never wider than the chips' own width. "pass" and "fail" are tinted; any other
// value is neutral. Each chip is a static item named "QA <id>: <value>".
import QtQuick
import Lilith.Core
import Lilith.UiKit

Flow {
    id: root

    // {<check id>: <value>}; anything else shows nothing.
    property var qa: null

    // [{id, value}] as shown, in the map's order.
    readonly property var checks: {
        const q = qa
        if (!q || typeof q !== "object" || Array.isArray(q))
            return []
        return Object.keys(q).map(k => ({id: Core.shownText(String(k), 80), value: root.valueText(q[k])}))
    }

    function valueText(v) {
        const s = typeof v === "string" ? v : v === undefined ? "" : JSON.stringify(v)
        return Core.shownText(String(s), 80)
    }

    spacing: 4
    height: checks.length > 0 ? implicitHeight : 0

    Repeater {
        model: root.checks
        delegate: Rectangle {
            id: chip
            required property var modelData

            objectName: "qaChip"
            readonly property string verdict: modelData.value
            width: Math.min(chipText.implicitWidth + 2 * 6, root.width)
            height: chipText.implicitHeight + 4
            radius: height / 2
            color: Theme.surfaceRaised
            border.width: 1
            border.color: verdict === "pass" ? Theme.ok : verdict === "fail" ? Theme.danger : Theme.textMuted

            Accessible.role: Accessible.StaticText
            Accessible.name: "QA " + modelData.id + ": " + modelData.value

            Text {
                id: chipText
                objectName: "qaChipText"
                x: 6
                width: chip.width - 2 * 6
                anchors.verticalCenter: parent.verticalCenter
                text: chip.modelData.id + ": " + chip.modelData.value
                textFormat: Text.PlainText
                elide: Text.ElideRight
                maximumLineCount: 1
                color: Theme.text
                font.pixelSize: Theme.fontSize - 2
            }
        }
    }
}
