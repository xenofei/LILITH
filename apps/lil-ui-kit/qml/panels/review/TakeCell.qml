// One take in Review's Grid view (APP-163: a candidate is a take, grouped by round): its
// thumbnail, "Take 3", its flag, its rating and its QA chips (QaChips). Its roles come from
// AssetDetail's `takes` model (through RoundGrid's per-round filter); it holds no copy of them.
//
// The thumbnail is the model's `thumb` (the row asks only while it is in the view RoundGrid names
// with `visibleRange`, at RoundGrid's tier); a rejected take is dimmed. Its QA chips take two
// lines at most, the last place saying how many more when they don't fit ("+3"); every check with
// its verdict is in the cell's tooltip and accessible description ("QA size: pass; seams: fail";
// the first 50, then "and N more"), as plain text. The tooltip is made only while the pointer is on
// the cell; with the keyboard, the panel's QA line shows the current take's checks. A click makes
// it the current take and gives the grid the keyboard; a double click opens it in the
// picture window (RoundGrid.cellTapped), and so does the button on its picture (WindowButton), which
// shows while the pointer is on the picture and on the current take. It is a row of the grid for a
// screen reader: role Row, named "Round 2, take 3, picked, rated 4 of 5". It is no tab stop: the grid
// is.
import QtQuick
import Lilith.UiKit

Item {
    id: root

    required property string run_id
    required property int round
    required property int take
    required property string file
    required property string flag
    required property int rating
    required property var thumb
    required property var qa

    // The RoundGrid it is in.
    property var grid: null
    // The picture's side in pixels, and the thumbnail tier it shows (the tier nearest above it).
    property int picturePx: 160
    property int tier: 160
    // The room under the picture: the take's line and the chips' lines.
    property int labelHeight: Theme.fontSize + 8
    property int chipsHeight: 2 * (Theme.fontSize + 6) + 4

    readonly property bool isCurrent: !!grid && grid.currentRunId === run_id && grid.currentTake === take
    readonly property string flagWords: flag === "pick" ? "picked" : flag === "reject" ? "rejected" : "not flagged"
    readonly property string ratingWords: rating > 0 ? "rated " + rating + " of 5" : "not rated"
    // Every QA check with its verdict, or "" for none.
    readonly property string toolTipText: chips.allText

    objectName: "takeCell"
    width: picturePx
    height: picturePx + labelHeight + chipsHeight

    Accessible.role: Accessible.Row
    Accessible.name: "Round " + round + ", take " + take + ", " + flagWords + ", " + ratingWords
    Accessible.description: toolTipText

    HoverHandler { id: cellHover }
    Loader {
        objectName: "takeTipLoader"
        anchors.fill: parent
        active: cellHover.hovered && !openButton.hovered && root.toolTipText !== ""
        sourceComponent: PlainToolTip {
            visible: true
            text: root.toolTipText
        }
    }

    TapHandler {
        gesturePolicy: TapHandler.WithinBounds
        onTapped: eventPoint => {
            if (root.grid)
                root.grid.cellTapped(root.run_id, root.take, eventPoint.scenePosition)
        }
    }

    Rectangle {
        id: picture
        objectName: "takePicture"
        width: root.picturePx
        height: root.picturePx
        radius: Theme.radius
        color: Theme.surfaceRaised

        HoverHandler { id: pictureHover }

        ThumbImage {
            anchors.fill: parent
            anchors.margins: 1
            opacity: root.flag === "reject" ? 0.45 : 1
            path: root.file
            thumb: root.thumb
            tier: root.tier
        }

        LBadge {
            objectName: "takeFlag"
            x: 4
            y: 4
            visible: root.flag === "pick" || root.flag === "reject"
            text: root.flag === "pick" ? "Pick" : "Reject"
            kind: root.flag === "pick" ? "ok" : "danger"
        }

        WindowButton {
            id: openButton
            anchors.top: parent.top
            anchors.right: parent.right
            anchors.margins: 4
            visible: pictureHover.hovered || root.isCurrent
            onClicked: {
                if (root.grid)
                    root.grid.openTake(root.run_id, root.take)
            }
        }
    }

    Rectangle {
        objectName: "currentTakeRing"
        x: -3
        y: -3
        width: root.picturePx + 6
        height: root.picturePx + 6
        radius: Theme.radius + 2
        color: "transparent"
        visible: root.isCurrent
        border.width: Theme.focusWidth
        border.color: root.grid && root.grid.activeFocus ? Theme.focus : Theme.textMuted
    }

    Text {
        objectName: "takeLabel"
        y: root.picturePx + 4
        width: root.picturePx
        text: "Take " + root.take + (root.rating > 0 ? "  " + "★★★★★".slice(0, Math.min(5, root.rating)) : "")
        textFormat: Text.PlainText
        elide: Text.ElideRight
        color: Theme.text
        font.pixelSize: Theme.fontSize
    }

    QaChips {
        id: chips
        objectName: "qaChips"
        y: root.picturePx + root.labelHeight
        width: root.picturePx
        qa: root.qa
        maxLines: 2
    }
}
