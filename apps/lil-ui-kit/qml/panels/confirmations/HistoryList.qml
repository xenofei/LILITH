// The Confirmations panel's History tab (APP-046): past answers, newest first, each with how it was
// given (`confirmed_via`). One tab stop; its rows are named for a screen reader. While the lists
// can't be read (a history too large for the core to send, say), the tab says so above its rows. The
// history comes a page at a time (ARCH-025): "Show more" under the rows reads the next one.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.UiKit
import "../../dialogs/ConfirmText.js" as Words

ListView {
    id: root

    required property var list
    // Why the lists couldn't be read, shown text; empty once a read is in.
    readonly property string errorText: list.error
        ? "Couldn't read the past confirmations: " + Words.errorWords(list.error, (t, n) => ConfirmInput.shownLine(t, n))
        : ""
    // The line that says so (a Text), inside the list's header.
    readonly property Item errorItem: headerItem ? headerItem.line : null
    // The button that reads the next page, and the line under it, inside the list's footer.
    readonly property Item moreButton: footerItem ? footerItem.button : null
    readonly property Item moreLine: footerItem ? footerItem.line : null

    activeFocusOnTab: true
    clip: true
    model: list.historyModel
    spacing: Theme.spacing / 2
    boundsBehavior: Flickable.StopAtBounds

    Accessible.role: Accessible.List
    Accessible.name: "Past confirmations"

    QQC.ScrollBar.vertical: QQC.ScrollBar {}

    // The header is as tall as the wrapped words: the Text sizes itself from its width, and the
    // header follows the Text, never the other way round.
    header: Item {
        readonly property alias line: line
        width: ListView.view.width
        height: line.visible ? line.contentHeight + Theme.spacing : 0

        Text {
            id: line
            width: parent.width
            visible: text !== ""
            text: root.errorText
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }

    footer: Column {
        readonly property alias button: moreButton
        readonly property alias line: moreLine
        width: ListView.view.width
        topPadding: visible ? Theme.spacing / 2 : 0
        spacing: Theme.spacing / 2
        visible: root.list.historyMore

        LButton {
            id: moreButton
            text: root.list.historyLoading ? "Reading more…" : "Show more"
            enabled: !root.list.historyLoading
            onClicked: root.list.loadMoreHistory()
        }

        Text {
            id: moreLine
            width: parent.width
            visible: text !== ""
            text: root.list.historyMoreError
                  ? "Couldn't read more: " + Words.errorWords(root.list.historyMoreError, (t, n) => ConfirmInput.shownLine(t, n))
                  : ""
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }

    delegate: Rectangle {
        id: row
        required property string cid
        readonly property var view: root.list.view(cid)
        // A row too large to list (ARCH-025) is a stub of its id and state.
        readonly property bool rowCut: !!view && !!view.row_cut
        // An app's own request by its action in words ("another action" for a tool without a
        // name, as the row names the app after it), an agent's by its exact tool.
        readonly property string actionText: !view ? "" : rowCut ? ConfirmInput.shownLine(String(view.id), 200)
            : Words.isOwn(view.caller_kind) ? (Words.plainAction(view.tool) || "another action")
            : ConfirmInput.shownLine(String(view.tool), 200)
        readonly property string whoText: view ? Words.who(view.caller_kind, (t, n) => ConfirmInput.shownLine(t, n)) : ""
        readonly property string outcomeText: view ? Words.outcome(view, false) : ""

        width: ListView.view.width
        height: rowText.implicitHeight + Theme.spacing
        color: ListView.isCurrentItem && root.activeFocus ? Theme.surfaceRaised : "transparent"
        radius: Theme.radius

        Accessible.role: Accessible.ListItem
        Accessible.name: rowText.text

        Text {
            id: rowText
            x: Theme.spacing / 2
            y: Theme.spacing / 2
            width: parent.width - Theme.spacing
            text: row.rowCut ? "Request " + row.actionText + " is too large to list. " + row.outcomeText
                             : row.actionText + ", from " + row.whoText + ". " + row.outcomeText
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize
            wrapMode: Text.WrapAnywhere
        }
    }
}
