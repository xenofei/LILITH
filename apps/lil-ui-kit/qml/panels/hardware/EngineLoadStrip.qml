// The Hardware panel's per-engine GPU load (APP-127; CORE-059, Appendix H): a bar for each engine
// type of `Snapshot.gpu.engines` (PDH's `GPU Engine`: per type, the busiest engine's load), in the
// core's order, with its name and its share. The engine type comes from the system, so it is shown
// through Core.shownText (P4a-R8), as plain text. Hidden while the counters can't be read
// (`engines` null); the GPU card's Load then says it is NVML's.
import QtQuick
import Lilith.UiKit
import "HardwareFormat.js" as Format

Column {
    id: root

    // The Core (or FakeCore), for shownText.
    property var core: null
    // `Snapshot.gpu.engines`, or null.
    property var engines: null
    readonly property int count: engines ? engines.length : 0

    // The longest engine type shown.
    readonly property int nameChars: 24

    function nameOf(engine) {
        return core ? core.shownText(String(engine.engtype), nameChars) : ""
    }

    visible: count > 0
    spacing: 2
    topPadding: 2
    bottomPadding: 4

    // By count, so a sample (a new array every second) updates the rows in place.
    Repeater {
        model: root.count

        delegate: Item {
            id: row
            objectName: "engineBar"
            required property int index
            readonly property var engine: root.engines ? root.engines[index] || null : null
            readonly property string name: engine ? root.nameOf(engine) : ""
            readonly property real share: engine ? Math.max(0, Math.min(1, engine.util_permille / 1000)) : 0
            readonly property string shareText: engine ? Format.percent(engine.util_permille / 10) : ""
            width: root.width
            height: nameText.implicitHeight

            Accessible.role: Accessible.ProgressBar
            Accessible.name: name + " engine: " + shareText

            Text {
                id: nameText
                width: Math.round(row.width * 0.35)
                text: row.name
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                elide: Text.ElideRight
                textFormat: Text.PlainText
            }

            Rectangle {
                x: nameText.width + Theme.spacing
                width: row.width - x - shareLabel.width - Theme.spacing
                height: 8
                anchors.verticalCenter: parent.verticalCenter
                radius: 2
                color: Theme.surfaceRaised

                Rectangle {
                    width: parent.width * row.share
                    height: parent.height
                    radius: parent.radius
                    color: Theme.accent
                }
            }

            Text {
                id: shareLabel
                anchors.right: parent.right
                width: Math.max(implicitWidth, 40)
                horizontalAlignment: Text.AlignRight
                text: row.shareText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                textFormat: Text.PlainText
            }
        }
    }
}
