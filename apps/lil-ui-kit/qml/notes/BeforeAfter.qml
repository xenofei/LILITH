// A proposed note's before and after (plan 4e, Task 9; QA-096): each pair of the run's pictures,
// `run/before-<n>.png` beside `run/after-<n>.png`, from NotesBridge.runPictures (each URL checked
// by lil-notes to be a file of the note's folder; this file builds no path). The pictures show as
// they are, whatever they show (OD-3): no blur, no downscaled source, no label of their own; they
// are only fitted to the panel's width, as any picture there is.
import QtQuick
import Lilith.UiKit

Column {
    id: root

    // [{n, before, after}], each URL or "".
    property var pictures: []
    readonly property alias pairs: repeater

    spacing: Theme.spacing

    Accessible.role: Accessible.Grouping
    Accessible.name: "Before and after"

    Repeater {
        id: repeater
        model: root.pictures

        Row {
            id: pair
            required property var modelData
            // The pair's pictures, for tests.
            property Item beforeImageItem: null
            property Item afterImageItem: null
            width: root.width
            spacing: Theme.spacing

            Repeater {
                model: [{word: "Before", url: pair.modelData.before}, {word: "After", url: pair.modelData.after}]

                Column {
                    id: cell
                    required property var modelData
                    required property int index
                    width: (pair.width - pair.spacing) / 2
                    spacing: Theme.spacing / 2

                    Text {
                        text: cell.modelData.word
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        font.pixelSize: Theme.fontSize - 1
                    }

                    Image {
                        id: image
                        objectName: cell.index === 0 ? "beforeImage" : "afterImage"
                        width: parent.width
                        height: cell.modelData.url !== "" ? Math.min(width * Math.max(1, implicitHeight) / Math.max(1, implicitWidth), 480) : 0
                        visible: cell.modelData.url !== ""
                        source: cell.modelData.url
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                        cache: false
                        Accessible.role: Accessible.Graphic
                        Accessible.name: cell.modelData.word + " " + pair.modelData.n
                        Component.onCompleted: {
                            if (cell.index === 0)
                                pair.beforeImageItem = image
                            else
                                pair.afterImageItem = image
                        }
                    }

                    Text {
                        visible: cell.modelData.url === ""
                        text: "No picture"
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                    }
                }
            }
        }
    }
}
