// A batch's header in the Jobs panel (APP-114; owner decision 2026-11-01): a list's section
// delegate over `batch_id`, so the rows of one batch that stand together go under it, with how many
// jobs the batch has there, and in the live list "Cancel batch" (`job.cancel {batch_id}`). The live
// count is LiveJobsModel's `batch_size` (the batch's live jobs), the Finished one the batch's rows
// the list shows. A batch of one has no header: it takes no room, draws nothing and isn't there for
// the keyboard or a screen reader (the list keeps a section item visible, so `shown` says it). The
// batch id is the core's own and isn't shown.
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

    readonly property int count: !panel ? 0
                                 : live ? panel.liveBatchSize(section) : (panel.finishedBatches[section] || 0)
    readonly property bool shown: count >= 2
    readonly property string text: "Batch of " + count + " jobs"

    width: ListView.view ? ListView.view.width : 0
    height: shown ? Math.max(label.implicitHeight, cancel.visible ? cancel.implicitHeight : 0) + Theme.spacing : 0

    Accessible.role: Accessible.Heading
    Accessible.name: text
    Accessible.ignored: !shown

    Item {
        anchors.fill: parent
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
