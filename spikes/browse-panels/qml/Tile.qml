// One asset tile as OD-16 chose (the mockups' Tile A): the picture with its badges on it, the
// status top left, the version bottom left, the counters (runs waiting, open notes) top right, and
// the name underneath. The picture is the thumbnail's `file:` URL, decoded off the GUI thread at
// the tile's size (APP-038). A row role and a name that reads the asset's name, status and version
// (the plan's accessibility rule).
import QtQuick
import Lilith.UiKit

Item {
    id: tile

    required property int index
    required property string name
    required property string status
    required property string version
    required property int runsWaiting
    required property int openNotes
    required property string thumb

    property int size: 96
    readonly property bool isTile: true
    readonly property bool pictureReady: picture.status === Image.Ready
    readonly property bool pictureFailed: picture.status === Image.Error

    width: GridView.view.cellWidth
    height: GridView.view.cellHeight

    Accessible.role: Accessible.Row
    Accessible.name: name + ", " + status + (version !== "" ? ", " + version : "")

    Component.onCompleted: GridView.view.tileCreated(tile)
    GridView.onPooled: GridView.view.tilePooled()
    GridView.onReused: GridView.view.tileReused()

    Rectangle {
        id: frame
        x: 8
        y: 8
        width: tile.size
        height: tile.size
        radius: Theme.radius
        color: Theme.surfaceRaised

        Image {
            id: picture
            anchors.fill: parent
            asynchronous: true
            sourceSize: Qt.size(tile.size, tile.size)
            fillMode: Image.PreserveAspectFit
            source: tile.thumb
        }

        LBadge {
            x: 4
            y: 4
            text: tile.status
            kind: tile.status === "approved" || tile.status === "final" ? "ok"
                : tile.status === "blocked" ? "danger"
                : tile.status === "stale" || tile.status === "needs changes" ? "warning" : "info"
        }

        LBadge {
            x: 4
            y: parent.height - height - 4
            visible: tile.version !== ""
            text: tile.version
        }

        Row {
            anchors.top: parent.top
            anchors.right: parent.right
            anchors.margins: 4
            spacing: 2
            LBadge {
                visible: tile.runsWaiting > 0
                text: String(tile.runsWaiting)
                name: tile.runsWaiting + " runs waiting"
                kind: "warning"
            }
            LBadge {
                visible: tile.openNotes > 0
                text: String(tile.openNotes)
                name: tile.openNotes + " open notes"
            }
        }
    }

    Text {
        x: 8
        y: frame.y + frame.height + 3
        width: tile.size
        text: tile.name
        textFormat: Text.PlainText
        elide: Text.ElideRight
        color: Theme.text
        font.pixelSize: Theme.fontSize
        font.family: Theme.fontFamily
    }
}
