// The Jobs panel's filters (APP-114; JB-04, P4c-R22), above its Finished list: the status of a
// finished job, its kind and who started it (from `origin`), each "any" at first, which the panel
// sends as `jobs.list`'s `status`, `kind` and `origin`; "Clear inactive", which hides the finished
// jobs listed now; and "Show cleared", there once something is cleared, which shows them again.
// The kit's controls: LComboBox, LButton and LToggle. Kinds are shown in this build's words, else
// as the core names them (Core.shownText), and every entry is plain text.
import QtQuick
import Lilith.Core
import Lilith.UiKit

Flow {
    id: root

    // The JobsPanel.
    required property var panel

    property alias statusBox: statusBox
    property alias kindBox: kindBox
    property alias originBox: originBox
    property alias clearButton: clearButton
    property alias showCleared: showClearedToggle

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

    spacing: Theme.spacing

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

    LButton {
        id: clearButton
        text: "Clear inactive"
        enabled: root.panel.historyView.count > 0
        onClicked: root.panel.clearInactive()
    }

    LToggle {
        id: showClearedToggle
        visible: root.panel.clearedBefore !== ""
        text: "Show cleared"
        checked: root.panel.showCleared
        onToggled: root.panel.setShowCleared(checked)
    }
}
