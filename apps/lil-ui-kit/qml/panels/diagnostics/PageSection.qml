// A code's explanation page, inline (QA-111): what happened, why it matters and what to do, in an
// expandable section. The page is the one the suite ships for `code` (`core.explanationPage`, the
// pages the core reads too): nothing of it is copied here. Hidden for a code with no page. `skip` is
// a first sentence of "what happened" the reader has just read (the card's title): "What happened"
// then says only the rest, and nothing when there is no rest. `note` is a line under "What to do".
import QtQuick
import Lilith.UiKit
import "DiagnosticsText.js" as Words

LSection {
    id: root

    required property var core
    property string code
    property string skip
    property string note

    readonly property var page: Words.page(core, code)
    readonly property string happened: {
        if (!page)
            return ""
        const text = String(page.happened)
        return skip !== "" && text.startsWith(skip) ? text.slice(skip.length).trim() : text
    }

    visible: page !== null
    width: parent ? parent.width : implicitWidth
    title: "What this means"

    Column {
        width: root.width
        spacing: 2

        LineText {
            objectName: "happened"
            visible: root.happened !== ""
            text: root.happened !== "" ? "What happened: " + root.happened : ""
        }
        LineText {
            objectName: "matters"
            text: root.page ? "Why it matters: " + root.page.matters : ""
        }
        LineText {
            objectName: "todo"
            text: root.page ? "What to do: " + root.page.todo : ""
        }
        LineText {
            objectName: "todoNote"
            visible: root.note !== ""
            text: root.note
        }
    }
}
