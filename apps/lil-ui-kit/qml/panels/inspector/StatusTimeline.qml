// The status log as a timeline (CORE-156, APP-145): the asset's newest 50 status changes, newest
// first, each a dot on a line with "from → to" and who made it when. Plain text; statuses show by
// their id (P4c-R37). `entries` are the AssetDetail `timeline` rows ({from, to, by, utc}) with their
// text already passed through Core.shownText by the owner, and `when` already formatted.
import QtQuick
import Lilith.UiKit

Column {
    id: timeline

    // [{change, who}]: the words of each entry, newest first.
    property var entries: []

    objectName: "statusTimeline"
    spacing: Theme.spacing / 2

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

                Text {
                    objectName: "timelineEntry"
                    width: parent.width
                    text: entry.modelData.change
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontSize
                    elide: Text.ElideRight
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text + ", " + entry.modelData.who
                }

                Text {
                    width: parent.width
                    text: entry.modelData.who
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.fontSize - 2
                    elide: Text.ElideRight
                    Accessible.ignored: true
                }
            }
        }
    }
}
