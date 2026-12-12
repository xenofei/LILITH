// Loupe's filmstrip (APP-112, APP-163): the takes of the current take's round, in order, under the
// picture, each a small picture (ThumbImage at tier 96 of the take's `display_path`), its Pick or
// Reject badge and its rating; the current one ringed and scrolled into view. A click makes a take
// current. Its rows are AssetDetail's `takes` through a filter on the round's run (as RoundGrid's
// rounds), so a flag or a rating follows the detail; its cells are made lazily, by the ListView
// (a round can hold 500 takes), and it reads neither the model's `thumb` role nor `visibleRange`,
// which are the grid's.
//
// One tab stop, role List, named "Takes of round 2"; its cells role ListItem, named "Take 3, pick,
// 4 stars". Left and Right, Home and End are the Loupe's (`moved(key)`): it moves the current take,
// as with the keyboard on the picture.
import QtQuick
import QtQml.Models
import Lilith.Core
import Lilith.UiKit
import "TakeRoles.js" as TakeRoles

ListView {
    id: root

    // The panel's AssetDetail and RoundGrid (the current take: `currentRunId`, `currentTake`,
    // `currentRound`; `choose`).
    property var detail: null
    property var grid: null
    // The picture's side in a cell.
    readonly property int picturePx: 96
    readonly property int labelHeight: Theme.fontSize + 8

    // Left, Right, Home or End, for the Loupe.
    signal moved(int key)

    objectName: "filmstrip"
    orientation: ListView.Horizontal
    spacing: Theme.spacing
    clip: true
    activeFocusOnTab: true
    boundsBehavior: Flickable.StopAtBounds
    implicitHeight: picturePx + labelHeight + 2 * Theme.spacing
    topMargin: Theme.spacing
    leftMargin: Theme.spacing
    rightMargin: Theme.spacing
    highlightFollowsCurrentItem: false
    // At most a screen of cells beyond the view either side.
    cacheBuffer: picturePx * 4

    Accessible.role: Accessible.List
    Accessible.name: "Takes of round " + (grid ? grid.currentRound : 0)

    model: SortFilterProxyModel {
        id: rows
        model: root.detail ? root.detail.takes : null
        filters: [
            ValueFilter {
                roleName: "run_id"
                value: root.grid ? root.grid.currentRunId : ""
            }
        ]
    }

    Keys.onPressed: event => {
        if ((event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) !== 0)
            return
        if ([Qt.Key_Left, Qt.Key_Right, Qt.Key_Home, Qt.Key_End].indexOf(event.key) < 0)
            return
        event.accepted = true
        root.moved(event.key)
    }

    // The current take's row in the strip, or -1.
    function currentRow() {
        if (!grid)
            return -1
        for (let i = 0; i < count; ++i) {
            if (rows.data(rows.index(i, 0), TakeRoles.role("take")) === grid.currentTake)
                return i
        }
        return -1
    }

    // The current cell in view (only when it isn't).
    function showCurrent() {
        const i = currentRow()
        currentIndex = i
        if (i >= 0)
            positionViewAtIndex(i, ListView.Contain)
    }

    // After the current take or the rows change (once, when both do).
    Timer {
        id: later
        interval: 0
        onTriggered: root.showCurrent()
    }
    Connections {
        target: root.grid
        function onCurrentTakeChanged() { later.restart() }
        function onCurrentRunIdChanged() { later.restart() }
    }
    onCountChanged: later.restart()
    Component.onCompleted: later.restart()

    delegate: Item {
        id: cell

        required property int index
        required property string run_id
        required property int take
        required property string flag
        required property int rating
        required property string display_path

        readonly property bool isCurrent: !!root.grid && root.grid.currentRunId === run_id && root.grid.currentTake === take

        objectName: "filmCell"
        width: root.picturePx
        height: root.picturePx + root.labelHeight

        Accessible.role: Accessible.ListItem
        Accessible.name: "Take " + take + (flag === "pick" || flag === "reject" ? ", " + flag : "")
                         + (rating > 0 ? ", " + rating + (rating === 1 ? " star" : " stars") : "")

        TapHandler {
            gesturePolicy: TapHandler.WithinBounds
            onTapped: {
                if (root.grid)
                    root.grid.choose(cell.run_id, cell.take, false)
                root.forceActiveFocus(Qt.MouseFocusReason)
            }
        }

        Rectangle {
            width: root.picturePx
            height: root.picturePx
            radius: Theme.radius
            color: Theme.surfaceRaised

            ThumbImage {
                objectName: "filmPicture"
                anchors.fill: parent
                anchors.margins: 1
                opacity: cell.flag === "reject" ? 0.45 : 1
                path: cell.display_path
                tier: 96
            }

            LBadge {
                x: 3
                y: 3
                visible: cell.flag === "pick" || cell.flag === "reject"
                text: cell.flag === "pick" ? "Pick" : "Reject"
                kind: cell.flag === "pick" ? "ok" : "danger"
            }
        }

        Rectangle {
            objectName: "filmCurrentRing"
            x: -3
            y: -3
            width: root.picturePx + 6
            height: root.picturePx + 6
            radius: Theme.radius + 2
            color: "transparent"
            visible: cell.isCurrent
            border.width: Theme.focusWidth
            border.color: root.activeFocus ? Theme.focus : Theme.textMuted
        }

        Text {
            objectName: "filmLabel"
            y: root.picturePx + 2
            width: root.picturePx
            text: "Take " + cell.take + (cell.rating > 0 ? " " + "★★★★★".slice(0, Math.min(5, cell.rating)) : "")
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: Theme.text
            font.pixelSize: Theme.fontSize
        }
    }
}
