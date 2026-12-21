// The one line the Diagnostics panel opens with (QA-116): "All checks pass", how many things need
// you, or "Diagnostics itself has a problem" (QA-117). There is no score. `findings` is
// `diagnostics.findings`' list (null before its first answer), `health` `diagnostics.health`'s
// answer, `error` the findings read's error, shown with its page while there is no list.
import QtQuick
import Lilith.UiKit
import "DiagnosticsText.js" as Words

Rectangle {
    id: root

    required property var core
    property var findings: null
    property var health: null
    property var error: null

    readonly property string line: Words.statusLine(findings, health)
    readonly property bool calm: line === "All checks pass"
    readonly property alias errorLine: errorLine

    implicitHeight: column.implicitHeight + Theme.spacing
    color: "transparent"

    Column {
        id: column
        x: Theme.spacing
        y: Theme.spacing / 2
        width: root.width - 2 * Theme.spacing
        spacing: 2

        LineText {
            id: statusText
            objectName: "statusLine"
            text: root.line
            font.bold: true
            font.pixelSize: Theme.fontSize + 2
            color: root.calm ? Theme.ok : root.findings === null && root.line !== "Diagnostics itself has a problem"
                               ? Theme.textMuted : Theme.warning
        }
        ErrorLine {
            id: errorLine
            core: root.core
            error: root.findings === null ? root.error : null
        }
    }
}
