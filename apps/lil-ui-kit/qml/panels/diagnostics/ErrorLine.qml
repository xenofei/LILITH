// An error a Diagnostics card shows (QA-111): its words (DiagnosticsText.errorText, after
// `prefix`), then its code's page folded under it, "What this error means", so what it means is
// one click away and the code itself is never shown. Hidden while there is no error.
import QtQuick
import Lilith.UiKit
import "DiagnosticsText.js" as Words

Column {
    id: root

    required property var core
    // An ErrorBody (`{code, message, fix?}`), or null.
    property var error: null
    // The words before the error's own: what didn't happen ("The thumbnail cache wasn't cleared: ").
    property string prefix
    // The panel offers the error's fix as a button (DiagnosticsText.errorText).
    property bool fixHasButton: false

    readonly property string text: error ? prefix + Words.errorText(core, error, fixHasButton) : ""
    readonly property alias page: errorPage

    visible: !!error
    width: parent ? parent.width : implicitWidth
    spacing: 2

    LineText {
        objectName: "errorText"
        visible: text !== ""
        tone: "warning"
        text: root.text
    }
    PageSection {
        id: errorPage
        objectName: "errorPage"
        core: root.core
        code: root.error && root.error.code ? String(root.error.code) : ""
        title: "What this error means"
        expanded: false
    }
}
