// A batch's header in the Jobs panel (APP-114; owner decision 2026-11-01): a list's section
// delegate over `batch_id`, so the rows of one batch that stand together go under it, with how many
// jobs the batch has there, and in the live list "Cancel batch" (`job.cancel {batch_id}`). The live
// count is LiveJobsModel's `batch_size` (the batch's live jobs), the Finished one the batch's rows
// the list shows (both read from the model, so they hold while the list scrolls). A batch of one
// has no header: it takes no room, draws nothing and isn't there for the keyboard or a screen
// reader (the list keeps a section item visible, so `shown` says it). The batch id is the core's
// own and isn't shown. After the rows of a batch that has a header, the next
// section starts with a 1 px rule (`afterBatch`), with a header of its own or not, so a row that
// follows a batch doesn't read as one of it.
import QtQuick
import Lilith.Core
import Lilith.UiKit

Item {
    id: root

    // The section: the batch id.
    required property string section
    // The JobsPanel, and whether this heads its live list.
    property var panel: null
    property bool live: false

    // In the live list both sizes are the model's `batch_size` of the rows either side of the
    // section's start, not the rows the view has made: a row scrolled out isn't made, and the size
    // mustn't change as the list scrolls (until `findBefore` has looked, the rows made say it).
    property int liveCount: 0
    property int liveBefore: 0
    readonly property int count: live && liveCount > 0 ? liveCount : sizeOf(section)
    readonly property bool shown: count >= 2
    readonly property string text: "Batch of " + count + " jobs"

    // The batch of the row just above this section ("" for none): found from the view, once it has
    // placed this section.
    property string before: ""
    readonly property bool afterBatch: before !== "" && (live ? liveBefore : sizeOf(before)) >= 2
    // The rule with the small spacing above and below it.
    readonly property real ruleHeight: afterBatch ? 1 + Theme.spacing : 0

    function sizeOf(batch) {
        return !panel ? 0 : live ? panel.liveBatchSize(batch) : (panel.finishedBatches[batch] || 0)
    }

    function liveSizeAt(index) {
        const j = index >= 0 ? panel.live.get(index) : null
        return j && typeof j.batch_size === "number" ? j.batch_size : 0
    }

    // The row under this section is its first; the row before that ends the section above.
    function findBefore() {
        const view = ListView.view
        if (!view || !panel)
            return
        const first = view.indexAt(1, y + height + 1)
        if (first < 0)
            return
        before = panel.batchAt(live, first - 1)
        if (live) {
            liveBefore = liveSizeAt(first - 1)
            liveCount = liveSizeAt(first)
        }
    }
    // Looked for again once the view has laid out: when this section moves, the list changes, or
    // (live) a row's data or place changes, as a batch's `batch_size` does when a job of it ends or
    // joins.
    Timer {
        id: look
        interval: 0
        onTriggered: root.findBefore()
    }
    onYChanged: look.restart()
    Component.onCompleted: look.restart()
    // The view keeps a few section items aside and hands one a new section: its live size is
    // looked for again.
    onSectionChanged: {
        liveCount = 0
        look.restart()
    }
    Connections {
        target: root.ListView.view
        function onContentHeightChanged() { look.restart() }
        function onCountChanged() { look.restart() }
    }
    Connections {
        target: root.live && root.panel ? root.panel.live : null
        function onDataChanged() { look.restart() }
        function onRowsMoved() { look.restart() }
        function onModelReset() { look.restart() }
    }

    width: ListView.view ? ListView.view.width : 0
    height: ruleHeight
            + (shown ? Math.max(label.implicitHeight, cancel.visible ? cancel.implicitHeight : 0) + Theme.spacing : 0)

    // The end of the batch above: a line that shows on any ground, as the kit's split handle draws
    // its own (the theme has no divider colour of its own).
    Rectangle {
        visible: root.afterBatch
        x: Theme.spacing
        y: Theme.spacing / 2
        width: parent.width - 2 * Theme.spacing
        height: 1
        color: Theme.textMuted
        opacity: 0.4
    }

    Accessible.role: Accessible.Heading
    Accessible.name: text
    Accessible.ignored: !shown

    Item {
        anchors { fill: parent; topMargin: root.ruleHeight }
        visible: root.shown

        Text {
            id: label
            anchors { left: parent.left; verticalCenter: parent.verticalCenter }
            leftPadding: Theme.spacing
            textFormat: Text.PlainText
            text: root.text
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            font.bold: true
        }

        LButton {
            id: cancel
            anchors { right: parent.right; rightMargin: Theme.spacing; verticalCenter: parent.verticalCenter }
            visible: root.live
            requiresCore: true
            text: "Cancel batch"
            enabled: !!root.panel && root.panel.writable
            onClicked: root.panel.cancelBatch(root.section)
        }
    }
}
