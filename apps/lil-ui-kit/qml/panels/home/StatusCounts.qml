// Home's assets by status (APP-111): the current project's `project.status` counts, planned first.
// In copy a candidate is a take (APP-163). The core lists only the statuses that have assets, so one
// it leaves out reads 0. It needs a workspace (APP-016).
//
// Each bucket is a link (P4c-R36): it opens the Asset browser on that status in the project the
// counts are for, through the shell's
// `openPanelOn("browser", "setFilter", {field: "status", value, source: "project:<slug>"}, true)`,
// where `field` is the `assets.query` argument, `value` the status as the core spells it and
// `source` the browser source of `statusProject` (the browser stays on the source it shows when a
// call names none). Without a shell (the panel outside one) a link does nothing.
import QtQuick
import Lilith.Core
import Lilith.UiKit

LCard {
    id: root

    required property var panel

    readonly property var statuses: [{key: "planned", word: "Planned"}, {key: "candidate", word: "Takes waiting"},
                                     {key: "in_review", word: "In review"}, {key: "stale", word: "Stale"},
                                     {key: "blocked", word: "Blocked"}]
    readonly property string countsText: {
        const counts = panel.byStatus
        if (!counts)
            return ""
        return statuses.map(s => bucketText(s, counts)).join(" · ")
    }
    readonly property string note: {
        if (!panel.connected)
            return panel.noteFor("status", "")
        if (panel.readState.status === "none") {
            if (panel.readState.projects !== "ok")
                return "This workspace has no current project to count."
            return panel.projects.length > 0 ? "Choose a project in the top bar to see its counts." : "No project to count yet."
        }
        return panel.noteFor("status", "the counts")
    }
    // The project's name as the Projects card has it; its slug when the list doesn't hold it.
    readonly property string projectName: {
        const p = panel.projects.find(x => x.project === panel.statusProject)
        return (p && p.name) || panel.statusProject
    }
    // The bucket links' row: `text` is their words in a line, `color` theirs.
    readonly property alias countsLabel: countsLabel
    readonly property alias links: links
    readonly property alias noteText: noteText

    // A bucket's words: its status and its count.
    function bucketText(status, counts) {
        return status.word + " " + MoneyText.count(String((counts && counts[status.key]) || 0))
    }

    // Opens the Asset browser on `status`.
    function open(status) {
        if (!panel.shell)
            return
        const arg = {field: "status", value: status}
        if (panel.statusProject !== "")
            arg.source = "project:" + panel.statusProject
        panel.shell.openPanelOn("browser", "setFilter", arg, true)
    }

    title: panel.statusProject !== "" ? "Assets in " + panel.shown(projectName) : "Assets by status"
    visible: panel.hasWorkspace

    Column {
        width: parent.width
        spacing: 4

        Flow {
            id: countsLabel
            readonly property string text: root.countsText
            // Grey while the counts are being read again.
            readonly property color color: root.panel.isStale("status") ? Theme.textMuted : Theme.text
            width: parent.width
            visible: text !== ""
            spacing: Theme.spacing / 2

            Repeater {
                id: links
                model: root.statuses
                delegate: LChip {
                    id: link
                    required property var modelData
                    removable: false
                    text: root.bucketText(modelData, root.panel.byStatus)
                    Accessible.role: Accessible.Link
                    Accessible.name: text
                    Accessible.description: "Opens the Asset browser on this status"
                    contentItem: Text {
                        text: link.text
                        textFormat: Text.PlainText
                        font: link.font
                        color: countsLabel.color
                        verticalAlignment: Text.AlignVCenter
                        elide: Text.ElideRight
                    }
                    onClicked: root.open(modelData.key)
                }
            }
        }

        Text {
            id: noteText
            width: parent.width
            visible: root.note !== ""
            text: root.note
            textFormat: Text.PlainText
            color: root.panel.isStale("status") ? Theme.warning : Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }
}
