// QA chips (P4c-R25; Appendix J "Review"): one chip per check in a map of check id to value, such
// as a take's `qa` value (the run's `qa` block for the take's primary file: workspace-format I5,
// keyed by file name, then check id) or an automatic pick's gate results. Each chip shows the
// check's id and its value (a verdict, a number, true or false) as plain text, generically: there
// is no list of known checks. No map, or an empty one: no chips and no room taken.
//
// With `maxLines` set, the chips take that many lines at most and none is cut off silently: when
// they don't all fit, as many as fit show and the last place says how many more ("+3"); `allText`
// lists every check, for the holder's tooltip and accessible description.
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
    // The most lines the chips take; 0 for no limit.
    property int maxLines: 0

    // [{id, value}] as shown, in the map's order.
    readonly property var checks: {
        const q = qa
        if (!q || typeof q !== "object" || Array.isArray(q))
            return []
        return Object.keys(q).map(k => ({id: Core.shownText(String(k), 80), value: root.valueText(q[k])}))
    }
    // "QA size: pass; seams: fail": every check, or "" for none.
    readonly property string allText: checks.length > 0 ? "QA " + checks.map(c => c.id + ": " + c.value).join("; ") : ""
    // How many chips show; the rest are counted by the "+N" chip.
    readonly property int shownCount: fitting(checks, width, maxLines)
    readonly property int hiddenCount: checks.length - shownCount
    readonly property int chipPadding: 6
    readonly property real chipHeight: Math.ceil(measure.height) + 4
    readonly property real linesHeight: maxLines > 0 ? maxLines * chipHeight + (maxLines - 1) * spacing : 0

    function valueText(v) {
        const s = typeof v === "string" ? v : v === undefined ? "" : JSON.stringify(v)
        return Core.shownText(String(s), 80)
    }

    function chipWidth(text, width) {
        return Math.min(Math.ceil(measure.advanceWidth(text)) + 2 * chipPadding, width)
    }

    // The lines that chips of `widths` take, as the Flow places them, in `width`.
    function linesFor(widths, width) {
        let lines = 1
        let x = 0
        for (const w of widths) {
            if (x > 0 && x + w > width) {
                ++lines
                x = 0
            }
            x += w + spacing
        }
        return lines
    }

    // How many of `list` show in `lines` lines of `width`, a "+N" chip after them when not all do.
    function fitting(list, width, lines) {
        if (lines <= 0 || width <= 0 || list.length === 0)
            return list.length
        const widths = list.map(c => chipWidth(c.id + ": " + c.value, width))
        if (linesFor(widths, width) <= lines)
            return list.length
        for (let n = list.length - 1; n > 0; --n) {
            const more = chipWidth("+" + (list.length - n), width)
            if (linesFor(widths.slice(0, n).concat([more]), width) <= lines)
                return n
        }
        return 0
    }

    spacing: 4
    height: checks.length === 0 ? 0 : maxLines > 0 ? Math.min(implicitHeight, linesHeight) : implicitHeight

    FontMetrics {
        id: measure
        font.pixelSize: Theme.fontSize - 2
    }

    Repeater {
        model: root.checks.slice(0, root.shownCount)
        delegate: Rectangle {
            id: chip
            required property var modelData

            objectName: "qaChip"
            readonly property string verdict: modelData.value
            width: Math.min(chipText.implicitWidth + 2 * root.chipPadding, root.width)
            height: root.chipHeight
            radius: height / 2
            color: Theme.surfaceRaised
            border.width: 1
            border.color: verdict === "pass" ? Theme.ok : verdict === "fail" ? Theme.danger : Theme.textMuted

            Accessible.role: Accessible.StaticText
            Accessible.name: "QA " + modelData.id + ": " + modelData.value

            Text {
                id: chipText
                objectName: "qaChipText"
                x: root.chipPadding
                width: chip.width - 2 * root.chipPadding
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

    // "+3": the checks that don't fit.
    Rectangle {
        objectName: "qaMore"
        visible: root.hiddenCount > 0
        width: moreText.implicitWidth + 2 * root.chipPadding
        height: root.chipHeight
        radius: height / 2
        color: Theme.surfaceRaised
        border.width: 1
        border.color: Theme.textMuted

        Accessible.role: Accessible.StaticText
        Accessible.name: root.hiddenCount + " more QA checks"

        Text {
            id: moreText
            objectName: "qaMoreText"
            x: root.chipPadding
            anchors.verticalCenter: parent.verticalCenter
            text: "+" + root.hiddenCount
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize - 2
        }
    }
}
