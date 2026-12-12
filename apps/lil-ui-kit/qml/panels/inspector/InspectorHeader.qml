// The Inspector's header (OD-16): the asset's picture, and its name, id, type and status as plain
// text. The picture is the display file's thumbnail at one fixed tier, 96 (APP-038: the smallest
// tier that covers the 72 px picture at 100 % scale; ThumbImage scales it by the screen's), asked
// once per path and never per resize; with no display file, the kind's icon. Every text is
// elided to the header's width, and its accessible name holds the whole (cut) text. The owner
// passes workspace text through Core.shownText first; a type or status no studio declares shows by
// its id (P4c-R37).
import QtQuick
import Lilith.UiKit

Item {
    id: header

    // The display file (workspace-relative), or "" for none, and its media kind.
    property string path
    property string mediaKind: "other"
    property string name
    property string idText
    property string typeText
    property string statusText

    // The picture's side, in pixels at 100 % scale: tier 96 covers it.
    readonly property int pictureSize: 72

    objectName: "inspectorHeader"
    implicitHeight: Math.max(pictureSize, words.implicitHeight) + Theme.spacing

    ThumbImage {
        id: preview
        objectName: "headerPreview"
        visible: header.path !== ""
        x: 0
        y: Theme.spacing / 2
        width: header.pictureSize
        height: header.pictureSize
        path: header.path
        tier: 96
    }

    Rectangle {
        visible: header.path === ""
        x: 0
        y: Theme.spacing / 2
        width: header.pictureSize
        height: header.pictureSize
        radius: Theme.radius
        color: Theme.surfaceRaised

        KindIcon {
            objectName: "headerKindIcon"
            anchors.centerIn: parent
            kind: header.mediaKind
            size: header.pictureSize / 2
        }
    }

    Column {
        id: words
        x: header.pictureSize + Theme.spacing
        y: Theme.spacing / 2
        width: Math.max(0, header.width - x)
        spacing: 2

        Text {
            objectName: "headerName"
            width: parent.width
            text: header.name
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize + 3
            font.bold: true
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        Text {
            objectName: "headerId"
            width: parent.width
            text: header.idText
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 2
            elide: Text.ElideMiddle
            Accessible.role: Accessible.StaticText
            Accessible.name: "Id: " + text
        }

        Text {
            objectName: "headerType"
            width: parent.width
            text: header.typeText
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize - 1
            elide: Text.ElideRight
            Accessible.role: Accessible.StaticText
            Accessible.name: "Type: " + text
        }

        Text {
            objectName: "headerStatus"
            width: parent.width
            text: header.statusText
            textFormat: Text.PlainText
            color: Theme.text
            font.pixelSize: Theme.fontSize - 1
            elide: Text.ElideRight
            Accessible.role: Accessible.StaticText
            Accessible.name: "Status: " + text
        }
    }
}
