// An error's `detail` under its message in the Backups panel (Appendix L "restic's exit codes"):
// the backup tool's own text, which never goes in a line, in a "Details" section, collapsed till
// opened and collapsed again for each new detail. Shown only when there is one. Plain text, cut
// to the 1000 characters the core keeps.
import QtQuick
import Lilith.UiKit
import "BackupWords.js" as Words

LSection {
    id: root

    required property var core
    // The error's `detail.text`, or a run's `detail`, as it came: "" or undefined for none.
    property var detail: ""
    readonly property string detailText: detail ? Words.shown(core, detail, 1001) : ""

    visible: detailText !== ""
    title: "Details"
    expanded: false
    onDetailTextChanged: expanded = false

    Text {
        width: root.width
        text: root.detailText
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
    }
}
