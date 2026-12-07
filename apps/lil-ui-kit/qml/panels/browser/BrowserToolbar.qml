// The Asset browser's toolbar (APP-157): the search field, the sort, the thumbnail size (a slider
// over Theme.tileSizes, APP-038) and the view keys as a hint (G grid, E loupe, C compare, N survey;
// APP-143). The active filters' chips are FilterChips, under it.
//
// It holds no state of the panel's: the panel gives it `tilePx` and `sortIndex`, and it says what
// the user asked for (`searchEdited(text)` as typed, `sortChosen(sort)`, `tileSizeChosen(px)`).
import QtQuick
import Lilith.UiKit

Rectangle {
    id: root

    property int tilePx: 160
    property int sortIndex: 0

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
    readonly property alias sizeSlider: sizeSlider
    readonly property alias viewKeyHint: viewKeyHint

    signal searchEdited(string text)
    signal sortChosen(var sort)
    signal tileSizeChosen(int px)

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

            LTextField {
                id: search
                objectName: "searchField"
                width: Math.max(140, Math.min(320, parent.width - sortBox.width - sizeRow.width - viewKeyHint.width - 3 * Theme.spacing))
                label: "Search assets"
                placeholderText: "Search"
                onTextEdited: root.searchEdited(text)
            }

            LComboBox {
                id: sortBox
                objectName: "sortBox"
                width: 190
                label: "Sort"
                model: root.sorts
                textRole: "text"
                currentIndex: root.sortIndex
                onActivated: index => root.sortChosen(root.sorts[index].sort)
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
                text: "G grid · E loupe · C compare · N survey"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 1
                Accessible.role: Accessible.StaticText
                Accessible.name: "View keys: G grid, E loupe, C compare, N survey"
            }
        }
    }
}
