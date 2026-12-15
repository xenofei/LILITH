// The status log as a timeline (CORE-156, APP-145): the asset's newest 50 status changes, newest
// first, each a dot on a line with "from → to" and who made it when. Each status is a filter link
// (P4c-R36): `statusActivated(id)` asks the owner to show the assets with that status; a status no
// studio declares shows by its id (P4c-R37). `entries` are the AssetDetail `timeline` rows, with
// the owner's words: {from, to, fromText, toText, who}, `from` and `to` the status ids ("" for none),
// the texts already passed through Core.shownText, and `who` already formatted.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.UiKit

Column {
    id: timeline

    // [{from, to, fromText, toText, who}]: each entry, newest first.
    property var entries: []

    signal statusActivated(string id)

    objectName: "statusTimeline"
    spacing: Theme.spacing / 2

    // A status as a filter link.
    component StatusLink: InspectorLink {
        property string statusId
        objectName: "statusLink"
        Accessible.name: "Status: " + text
        Accessible.description: "Shows the assets with this status in the Asset browser"
        onClicked: timeline.statusActivated(statusId)
    }

    Text {
        width: timeline.width
        text: "Status log"
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        font.bold: true
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    Text {
        visible: timeline.entries.length === 0
        width: timeline.width
        text: "No status changes yet."
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Repeater {
        model: timeline.entries

        Item {
            id: entry
            required property var modelData
            required property int index
            // The change in words, "from → to".
            readonly property string change: (modelData.from !== "" ? modelData.fromText + " → " : "") + modelData.toText
            objectName: "timelineEntry"
            width: timeline.width
            height: lines.implicitHeight + Theme.spacing / 2

            // The line through the dots, broken after the oldest.
            Rectangle {
                visible: entry.index < timeline.entries.length - 1
                x: Theme.spacing / 2 - 1
                y: Theme.spacing
                width: 2
                height: entry.height
                color: Theme.surfaceRaised
            }

            Rectangle {
                x: 0
                y: Theme.spacing / 2
                width: Theme.spacing
                height: width
                radius: width / 2
                color: entry.index === 0 ? Theme.accent : Theme.textMuted
            }

            Column {
                id: lines
                x: Theme.spacing * 2
                width: Math.max(0, entry.width - x)

                Row {
                    id: change
                    width: parent.width
                    spacing: Theme.spacing / 4

                    StatusLink {
                        visible: entry.modelData.from !== ""
                        width: Math.min(implicitWidth, (change.width - arrow.width) / 2)
                        text: entry.modelData.fromText
                        statusId: entry.modelData.from
                    }

                    Text {
                        id: arrow
                        visible: entry.modelData.from !== ""
                        anchors.verticalCenter: parent.verticalCenter
                        text: "→"
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        font.pixelSize: Theme.fontSize
                        Accessible.ignored: true
                    }

                    StatusLink {
                        width: Math.min(implicitWidth, change.width - (arrow.visible ? arrow.width : 0)
                                        - (entry.modelData.from !== "" ? (change.width - arrow.width) / 2 : 0))
                        text: entry.modelData.toText
                        statusId: entry.modelData.to
                    }
                }

                Text {
                    width: parent.width
                    text: entry.modelData.who
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize - 2
                    elide: Text.ElideRight
                    Accessible.role: Accessible.StaticText
                    Accessible.name: (entry.modelData.from !== "" ? "From " + entry.modelData.fromText + " to " : "To ")
                                     + entry.modelData.toText + ", " + text
                }
            }
        }
    }
}
