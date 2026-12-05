// The Jobs panel's bar above its Finished list (APP-114; JB-04, P4c-R22; the owner's layout): one
// line, the "Finished" heading on the left (it elides first) and on the right "Filter" and "Clear
// inactive". "Filter" is a checkable button that opens the filter area under the line: the status
// of a finished job, its kind and who started it (from `origin`), each "any" at first, which the
// panel sends as `jobs.list`'s `status`, `kind` and `origin`; and "Show cleared", there once
// something is cleared. Closed, the area takes no height, isn't drawn, isn't in the Tab order and
// isn't in the accessibility tree; it starts closed in every new panel and isn't kept anywhere
// (Appendix J's `jobs.json` has no place for it). With a filter on, the button says how many
// ("Filter (2)"), and while the area is closed one line under the heading says which, from the
// drop-downs' own texts ("Show cleared" on counts, as "Cleared jobs shown"). "Clear inactive"
// hides the finished jobs listed now.
// The kit's controls: LComboBox, LButton and LToggle. Kinds are shown in this build's words, else
// as the core names them (Core.shownText), and every text is plain. Tab goes from "Filter" through
// the open area to "Clear inactive" (the area comes before it in the item tree).
import QtQuick
import Lilith.Core
import Lilith.UiKit

Item {
    id: root

    // The JobsPanel.
    required property var panel

    property alias filterButton: filterButton
    property alias area: area
    property alias summary: summary
    property alias heading: heading
    property alias statusBox: statusBox
    property alias kindBox: kindBox
    property alias originBox: originBox
    property alias clearButton: clearButton
    property alias showCleared: showClearedToggle
    // The filter area is open.
    property alias open: filterButton.checked

    readonly property var statusChoices: [
        {text: "Any status", value: ""},
        {text: "Done", value: "succeeded"},
        {text: "Failed", value: "failed"},
        {text: "Cancelled", value: "cancelled"}
    ]
    readonly property var kindChoices: [{text: "Any kind", value: ""}].concat(
        panel.kinds.map(k => ({text: panel.kindChoice(k), value: k})))
    readonly property var originChoices: [
        {text: "Started by anyone", value: ""},
        {text: "Started in the apps", value: "panel"},
        {text: "Started by Claude Code", value: "mcp"},
        {text: "Started by the assistant", value: "agent_session"},
        {text: "Started from the command line", value: "cli"},
        {text: "Started by LILITH", value: "core"}
    ]

    function at(choices, value) {
        return Math.max(0, choices.findIndex(c => c.value === value))
    }

    // What is on, in the drop-downs' own words: a filter not at its "any", and "Show cleared".
    readonly property var onTexts: {
        const out = []
        if (panel.statusFilter !== "")
            out.push(statusChoices[at(statusChoices, panel.statusFilter)].text)
        if (panel.kindFilter !== "")
            out.push(kindChoices[at(kindChoices, panel.kindFilter)].text)
        if (panel.originFilter !== "")
            out.push(originChoices[at(originChoices, panel.originFilter)].text)
        if (panel.clearedBefore !== "" && panel.showCleared)
            out.push("Cleared jobs shown")
        return out
    }

    readonly property real lineHeight: Math.max(heading.implicitHeight, filterButton.implicitHeight,
                                                clearButton.implicitHeight)
    readonly property bool summaryShown: !open && onTexts.length > 0
    implicitHeight: lineHeight + (summaryShown ? 4 + summary.implicitHeight : 0)
                    + (open ? Theme.spacing + area.implicitHeight : 0)

    Text {
        id: heading
        anchors {
            left: parent.left; leftMargin: Theme.spacing
            right: filterButton.left; rightMargin: Theme.spacing
        }
        height: root.lineHeight
        verticalAlignment: Text.AlignVCenter
        textFormat: Text.PlainText
        text: "Finished"
        elide: Text.ElideRight
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        font.bold: true
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    LButton {
        id: filterButton
        anchors {
            top: parent.top; topMargin: (root.lineHeight - height) / 2
            right: clearButton.left; rightMargin: Theme.spacing
        }
        checkable: true
        primary: checked
        text: root.onTexts.length > 0 ? "Filter (" + root.onTexts.length + ")" : "Filter"
        // A toggle button: a button, checkable, its checked state exposed (Qt would call a
        // checkable button a check box). Its name says how many filters are on, as its label does.
        Accessible.role: Accessible.Button
        Accessible.name: root.onTexts.length > 0 ? "Filter finished jobs, " + root.onTexts.length + " on"
                                                  : "Filter finished jobs"
        Accessible.checkable: true
        Accessible.checked: checked
    }

    // What is on, while the area is closed.
    Text {
        id: summary
        anchors {
            left: parent.left; leftMargin: Theme.spacing
            right: parent.right; rightMargin: Theme.spacing
        }
        y: root.lineHeight + 4
        visible: root.summaryShown
        textFormat: Text.PlainText
        text: root.onTexts.join(" · ")
        elide: Text.ElideRight
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
    }

    Flow {
        id: area
        anchors {
            left: parent.left; leftMargin: Theme.spacing
            right: parent.right; rightMargin: Theme.spacing
        }
        y: root.lineHeight + Theme.spacing
        visible: root.open
        height: root.open ? implicitHeight : 0
        spacing: Theme.spacing
        Accessible.ignored: !root.open

        LComboBox {
            id: statusBox
            label: "Status of finished jobs"
            model: root.statusChoices
            textRole: "text"
            valueRole: "value"
            currentIndex: root.at(root.statusChoices, root.panel.statusFilter)
            onActivated: index => root.panel.statusFilter = root.statusChoices[index].value
        }

        LComboBox {
            id: kindBox
            label: "Kind of job"
            model: root.kindChoices
            textRole: "text"
            valueRole: "value"
            currentIndex: root.at(root.kindChoices, root.panel.kindFilter)
            onActivated: index => root.panel.kindFilter = root.kindChoices[index].value
        }

        LComboBox {
            id: originBox
            label: "Who started it"
            model: root.originChoices
            textRole: "text"
            valueRole: "value"
            currentIndex: root.at(root.originChoices, root.panel.originFilter)
            onActivated: index => root.panel.originFilter = root.originChoices[index].value
        }

        LToggle {
            id: showClearedToggle
            visible: root.panel.clearedBefore !== ""
            text: "Show cleared"
            checked: root.panel.showCleared
            onToggled: root.panel.setShowCleared(checked)
            // Hidden while it has the focus (a workspace with nothing cleared): "Filter" takes it.
            onVisibleChanged: {
                if (!visible && activeFocus)
                    root.filterButton.forceActiveFocus()
            }
        }
    }

    LButton {
        id: clearButton
        anchors {
            top: parent.top; topMargin: (root.lineHeight - height) / 2
            right: parent.right; rightMargin: Theme.spacing
        }
        // Always there: a clear with nothing shown calls nothing, keeps the keyboard's place, and
        // replaces a cleared time that lies in the future.
        text: "Clear inactive"
        onClicked: root.panel.clearInactive()
    }
}
