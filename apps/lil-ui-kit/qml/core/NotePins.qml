// The note pins on one picture (APP-165, APP-156; P4c-R9; Appendix J "Notes in Review and the
// Inspector"), for a ZoomView's overlay: declared inside a ZoomView (its default `overlay`), this
// Repeater's delegates are the overlay's own direct children, one per note with a region, so each
// takes presses by its own shape and the picture between them still pans and zooms. It is never
// one full-size item with the pins inside, which would take every press on the picture.
//
// In:
//   notes        the notes on the picture, as AssetDetail.notesFor gives them; a note with no
//                region (the whole picture) gets no pin
//   selectedId   the selected note's id, or ""
//   shown        false: no pins (Shift+A)
//   interactive  false: the pins take no press and no hover (a note being placed over them)
// Out: picked(id), a click on a pin.
//
// A point is a numbered circle of a fixed size on screen, centred on the point; a rectangle is a
// thin outline at its place and size with the same circle centred on its top-left corner, and
// only the circle takes presses and hover (the outline and its inside don't: the delegate's
// containmentMask is the circle). The number is NoteWords.number's. Open: filled; resolved:
// hollow, a ring and the number on the window's colour. Yours in the accent colour, an agent's in
// the warning colour; the selected note has a second ring in the focus colour. They follow zoom
// and pan by the overlay's size, which is the picture's shown rectangle, and never scale. Hovering
// a circle shows the note's text (its first 300 characters, then an ellipsis) and, on its own
// line, who wrote it, as plain text. A press on a pin is the pin's: the view doesn't pan, and a
// drag moves nothing. The pins are no tab stops and are hidden from the accessibility tree:
// everything they do is done from the Inspector's Notes list.
// The pins are kept by note id (NoteRows): new notes leave the pins of the notes that didn't
// change as they are, and only a changed note's pin is drawn again.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "NoteRows.js" as NoteRows
import "NoteWords.js" as NoteWords

Repeater {
    id: pins

    property var notes: []
    property string selectedId
    property bool shown: true
    property bool interactive: true

    signal picked(string id)

    // The circle's size on screen: room for two digits.
    readonly property real pinSize: Theme.spacing * 3 - Theme.focusWidth

    // The notes with a pin, while shown.
    readonly property var _pinned: shown ? Array.from(notes || []).filter(n => !!n && !!n.region && typeof n.region === "object") : []
    on_PinnedChanged: NoteRows.sync(pinModel, _pinned)
    Component.onCompleted: NoteRows.sync(pinModel, _pinned)

    model: ListModel {
        id: pinModel
    }

    delegate: Item {
        id: pin

        required property string json
        readonly property var modelData: JSON.parse(json)

        readonly property var region: modelData.region
        readonly property bool isRect: region.kind === "rect"
        readonly property bool open: modelData.state !== "resolved"
        readonly property color tint: NoteWords.isYours(modelData.by_kind) ? Theme.accent : Theme.warning
        readonly property string number: NoteWords.number(modelData.id)
        readonly property bool selected: pins.selectedId !== "" && modelData.id === pins.selectedId
        readonly property string tipText: NoteWords.plain(modelData.text, 301, Core.shownText) + "\n"
                                          + NoteWords.author(modelData.by_kind, Core.shownText)
        // The overlay (the Repeater's parent): the picture's shown rectangle.
        readonly property real across: pins.parent ? pins.parent.width : 0
        readonly property real down: pins.parent ? pins.parent.height : 0

        objectName: "notePin"
        x: across * Number(region.x)
        y: down * Number(region.y)
        width: isRect ? across * Number(region.w) : 0
        height: isRect ? down * Number(region.h) : 0
        enabled: pins.interactive
        containmentMask: circle

        // Drawn only: it takes nothing.
        Rectangle {
            objectName: "notePinOutline"
            anchors.fill: parent
            visible: pin.isRect
            enabled: false
            color: "transparent"
            border.color: pin.tint
            border.width: Theme.focusWidth / 2
            Accessible.ignored: true
        }

        Rectangle {
            id: circle
            objectName: "notePinCircle"
            x: -width / 2
            y: -height / 2
            width: pins.pinSize
            height: pins.pinSize
            radius: width / 2
            color: pin.open ? pin.tint : Theme.bg
            border.color: pin.tint
            border.width: Theme.focusWidth
            Accessible.ignored: true

            Rectangle {
                objectName: "notePinSelected"
                anchors.centerIn: parent
                width: parent.width + 4 * Theme.focusWidth
                height: width
                radius: width / 2
                visible: pin.selected
                color: "transparent"
                border.color: Theme.focus
                border.width: Theme.focusWidth
                Accessible.ignored: true
            }

            Text {
                objectName: "notePinNumber"
                anchors.centerIn: parent
                text: pin.number
                textFormat: Text.PlainText
                color: pin.open ? Theme.bg : pin.tint
                font.family: Theme.fontFamily
                font.pixelSize: pin.number.length > 2 ? Theme.fontSize - 4 : Theme.fontSize - 1
                font.bold: true
                Accessible.ignored: true
            }

            HoverHandler {
                id: hover
            }

            TapHandler {
                onTapped: pins.picked(String(pin.modelData.id))
            }

            PlainToolTip {
                objectName: "notePinTip"
                visible: hover.hovered
                text: pin.tipText
            }
        }
    }
}
