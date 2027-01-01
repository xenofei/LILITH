// The Asset browser's toolbar (APP-157): the search field, the sort, the thumbnail size (a slider
// over Theme.tileSizes, APP-038), the view keys as a hint (G grid, E large, C compare, N narrow down;
// APP-143; on the Inbox, `inboxKeys`, its own: P keep, X dismiss) and "Open from LILITH…" (APP-010,
// Appendix J). The active filters' chips are FilterChips, under it.
//
// It holds no state of the panel's: the panel gives it `tilePx` and `sortIndex`, and it says what
// the user asked for (`searchEdited(text)` as typed, `sortChosen(sort)`, `tileSizeChosen(px)`,
// `openFromLilith()`).
// The panel may turn the search or the sort off (`searchOff`, `sortOff`: why, "" while on; the
// Inbox has neither): the control is disabled, and its accessible description and a tooltip say
// why.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.UiKit

Rectangle {
    id: root

    property int tilePx: 160
    property int sortIndex: 0
    // Why the search, or the sort, is off; "" while it is on.
    property string searchOff
    property string sortOff
    // The Inbox: the hint names its keys (P keep, X dismiss) instead of the view keys.
    property bool inboxKeys: false

    // The sort choices, as `assets.query`'s `sort` (the core's default first).
    readonly property var sorts: [
        {text: "Name, A to Z", sort: {field: "asset_id", dir: "asc"}},
        {text: "Name, Z to A", sort: {field: "asset_id", dir: "desc"}},
        {text: "Newest change first", sort: {field: "updated", dir: "desc"}},
        {text: "Oldest change first", sort: {field: "updated", dir: "asc"}},
        {text: "Status", sort: {field: "status", dir: "asc"}},
        {text: "Type", sort: {field: "type", dir: "asc"}}
    ]

    readonly property alias searchField: search
    readonly property alias sortBox: sortBox
    readonly property alias searchTip: searchTip
    readonly property alias sortTip: sortTip
    readonly property alias sizeSlider: sizeSlider
    readonly property alias viewKeyHint: viewKeyHint
    readonly property alias openButton: openButton

    signal searchEdited(string text)
    signal sortChosen(var sort)
    signal tileSizeChosen(int px)
    signal openFromLilith()

    implicitHeight: column.implicitHeight + 2 * Theme.spacing
    color: Theme.surface

    Column {
        id: column
        x: Theme.spacing
        y: Theme.spacing
        width: parent.width - 2 * Theme.spacing
        spacing: Theme.spacing

        Row {
            width: parent.width
            spacing: Theme.spacing

            // A disabled control gets no hover: its holder's says why it is off.
            Item {
                width: search.width
                height: search.height

                HoverHandler {
                    id: searchHover
                }

                LTextField {
                    id: search
                    objectName: "searchField"
                    width: Math.max(140, Math.min(320, column.width - sortBox.width - sizeRow.width - viewKeyHint.width
                                                      - openButton.width - 4 * Theme.spacing))
                    label: "Search assets"
                    placeholderText: "Search"
                    enabled: root.searchOff === ""
                    Accessible.description: root.searchOff
                    onTextEdited: root.searchEdited(text)
                }

                QQC.ToolTip {
                    id: searchTip
                    objectName: "searchTip"
                    visible: searchHover.hovered && root.searchOff !== ""
                    text: root.searchOff
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontSize
                }
            }

            Item {
                width: sortBox.width
                height: sortBox.height

                HoverHandler {
                    id: sortHover
                }

                LComboBox {
                    id: sortBox
                    objectName: "sortBox"
                    width: 190
                    label: "Sort"
                    model: root.sorts
                    textRole: "text"
                    currentIndex: root.sortIndex
                    enabled: root.sortOff === ""
                    Accessible.description: root.sortOff
                    onActivated: index => root.sortChosen(root.sorts[index].sort)
                }

                QQC.ToolTip {
                    id: sortTip
                    objectName: "sortTip"
                    visible: sortHover.hovered && root.sortOff !== ""
                    text: root.sortOff
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontSize
                }
            }

            Row {
                id: sizeRow
                spacing: Theme.spacing / 2
                anchors.verticalCenter: parent.verticalCenter

                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Size"
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize
                }

                LSlider {
                    id: sizeSlider
                    objectName: "sizeSlider"
                    width: 140
                    label: "Thumbnail size"
                    stops: Theme.tileSizes
                    stopValue: root.tilePx
                    onStopMoved: value => root.tileSizeChosen(value)
                }
            }

            Text {
                id: viewKeyHint
                objectName: "viewKeyHint"
                anchors.verticalCenter: parent.verticalCenter
                text: root.inboxKeys ? "P keep · X dismiss" : "G grid · E large · C compare · N narrow down"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 1
                Accessible.role: Accessible.StaticText
                Accessible.name: root.inboxKeys ? "Inbox keys: P keep, X dismiss"
                                                : "View keys: G grid, E large, C compare, N narrow down"
            }

            LButton {
                id: openButton
                objectName: "openFromLilithButton"
                anchors.verticalCenter: parent.verticalCenter
                text: "Open from LILITH…"
                Accessible.description: "Finds an asset, a version or a take, or a loose file, and opens it"
                onClicked: root.openFromLilith()
            }
        }
    }
}
