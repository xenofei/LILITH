// A new region note on one picture (APP-165, APP-156; Appendix J "Notes in Review and the
// Inspector"; Review Focus 2 and 3): placing it, then typing it. ReviewPanel makes one, on `A`, as
// a full-size layer in the picture's ZoomView overlay (here a layer that takes every press is
// wanted), turns the view's `interactive` off while it is there, and destroys it when the note is
// saved, cancelled, or its picture changes.
//
// Placing (`phase` "placing", the cross cursor): a click places a point; a drag longer than the
// platform's drag threshold places a rectangle (any direction; `x`, `y` its top-left corner; one
// released back within the threshold of its press is a point);
// both clamped into the picture, every number 0 to 1 with `x + w` and `y + h` at most 1 (rounded
// to a millionth, which keeps the sums exact). Return or Enter with nothing placed is a note on
// the whole picture (`region` null), the keyboard's way. Esc cancels. Once placed, the place is
// drawn (a provisional circle or outline) and the editor opens (`phase` "editing").
//
// Typing: a small multi-line field near the place, kept inside the view, holds the keyboard.
// Enter or Return saves (`saveRequested(text)`, the text trimmed); Shift+Enter starts a new line;
// Esc cancels, asking nothing. The counter is the text's length as the core counts it (code
// points of the trimmed text, NoteWords.length) against 2,000; an empty text or one over 2,000
// can't be saved (Enter does nothing; over, the counter is in the error colour). While `busy` (the
// call is out) nothing is saved again and Esc does nothing (the editor stays until the answer);
// `error` is a failed call's reason, in one line. No key
// leaves the editor while it is open: the field keeps its own keys (ScopeKeys ignores keys while
// an editable text has the keyboard), and what it doesn't take stops here, so no panel, culling
// or note key fires while a note is placed or typed.
//
// In: `zoom` (the ZoomView), `busy`, `error`. Out: `phase`, `region` ({kind: "point", x, y}, {kind:
// "rect", x, y, w, h} or null), `text`, `count`, `canSave`; placed(), saveRequested(text),
// cancelled(). Accessibility: the layer is one tab stop, role Graphic, named "New note", the way
// to place it in its description, and its press action makes a note on the whole picture; the
// field is the kit's editable text, named "Note text".
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.Core
import Lilith.UiKit
import "../../core/NoteWords.js" as NoteWords

FocusScope {
    id: editor

    property Item zoom: null
    property bool busy: false
    property string error

    property string phase: "placing"
    property var region: null
    readonly property alias text: field.text
    readonly property alias field: field
    readonly property int count: NoteWords.length(field.text)
    readonly property bool canSave: phase === "editing" && !busy && count >= 1 && count <= NoteWords.maxLength

    signal placed()
    signal saveRequested(string text)
    signal cancelled()

    // The rectangle being dragged, {x, y, w, h} in fractions, or null.
    property var _drag: null

    objectName: "noteEditor"
    anchors.fill: parent
    activeFocusOnTab: true
    focus: true

    Accessible.role: Accessible.Graphic
    Accessible.name: "New note"
    Accessible.description: phase === "placing"
                            ? "Click for a point, or drag for a rectangle. Return: the whole picture. Esc cancels." : ""
    Accessible.onPressAction: {
        if (phase === "placing")
            place(null)
    }

    // ---- placing ------------------------------------------------------------------------------

    function _round(v) {
        return Math.round(Math.max(0, Math.min(1, v)) * 1e6) / 1e6
    }

    // A size from `a` that keeps `a + size` at most 1.
    function _fit(a, size) {
        const s = _round(size)
        return a + s > 1 ? _round(s - 1e-6) : s
    }

    // A view point of the overlay (this layer's coordinates) as a point note's region.
    function pointAt(x, y) {
        return {kind: "point", x: _round(x / width), y: _round(y / height)}
    }

    // Two corners as a rectangle's region, whatever the direction.
    function rectOf(ax, ay, bx, by) {
        const x0 = _round(Math.min(ax, bx) / width)
        const y0 = _round(Math.min(ay, by) / height)
        const x1 = _round(Math.max(ax, bx) / width)
        const y1 = _round(Math.max(ay, by) / height)
        return {kind: "rect", x: x0, y: y0, w: _fit(x0, x1 - x0), h: _fit(y0, y1 - y0)}
    }

    // Placed (null: the whole picture): the editor opens.
    function place(r) {
        if (phase !== "placing")
            return
        _drag = null
        region = r
        phase = "editing"
        field.forceActiveFocus(Qt.OtherFocusReason)
        placed()
    }

    function save() {
        if (canSave)
            saveRequested(field.text.trim())
    }

    Keys.onPressed: event => {
        if (event.key === Qt.Key_Escape) {
            if (!busy)
                cancelled()
        }
        else if (phase === "placing" && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter))
            place(null)
        event.accepted = true
    }

    MouseArea {
        id: placer
        objectName: "notePlacer"
        anchors.fill: parent
        enabled: editor.phase === "placing"
        cursorShape: Qt.CrossCursor
        preventStealing: true

        property point from
        property bool dragging: false

        onPressed: mouse => {
            from = Qt.point(mouse.x, mouse.y)
            dragging = false
            editor._drag = null
        }
        onPositionChanged: mouse => {
            if (!pressed)
                return
            if (!dragging && Math.hypot(mouse.x - from.x, mouse.y - from.y) > Qt.styleHints.startDragDistance)
                dragging = true
            if (dragging)
                editor._drag = editor.rectOf(from.x, from.y, mouse.x, mouse.y)
        }
        // Released within the drag threshold of the press (a click, or a drag brought back): a
        // point.
        onReleased: mouse => {
            const far = Math.hypot(mouse.x - from.x, mouse.y - from.y) > Qt.styleHints.startDragDistance
            editor.place(dragging && far ? editor.rectOf(from.x, from.y, mouse.x, mouse.y) : editor.pointAt(mouse.x, mouse.y))
        }
        onCanceled: {
            dragging = false
            editor._drag = null
        }
    }

    // ---- the place, drawn -----------------------------------------------------------------------

    readonly property var _shownRect: _drag ? _drag : region && region.kind === "rect" ? region : null

    Rectangle {
        objectName: "noteProvisionalOutline"
        visible: !!editor._shownRect
        enabled: false
        x: editor._shownRect ? editor._shownRect.x * editor.width : 0
        y: editor._shownRect ? editor._shownRect.y * editor.height : 0
        width: editor._shownRect ? editor._shownRect.w * editor.width : 0
        height: editor._shownRect ? editor._shownRect.h * editor.height : 0
        color: "transparent"
        border.color: Theme.accent
        border.width: Theme.focusWidth / 2
    }

    Rectangle {
        objectName: "noteProvisionalPin"
        readonly property var at: editor.region && editor.region.kind === "point" ? editor.region
                                : editor._shownRect ? editor._shownRect : null
        visible: editor.phase === "editing" && !!at
        enabled: false
        width: Theme.spacing * 3 - Theme.focusWidth
        height: width
        radius: width / 2
        x: (at ? at.x * editor.width : 0) - width / 2
        y: (at ? at.y * editor.height : 0) - height / 2
        color: "transparent"
        border.color: Theme.accent
        border.width: Theme.focusWidth
    }

    // ---- the field ------------------------------------------------------------------------------

    // The picture's shown rectangle, in the view's coordinates (this layer sits on it).
    readonly property rect _pic: zoom ? zoom.pictureRect : Qt.rect(0, 0, width, height)
    readonly property real _viewW: zoom ? zoom.width : width
    readonly property real _viewH: zoom ? zoom.height : height

    Rectangle {
        id: box
        objectName: "noteEditorBox"
        visible: editor.phase === "editing"
        width: Math.max(0, Math.min(320, editor._viewW - 2 * Theme.spacing))
        height: column.implicitHeight + Theme.spacing
        // Beside the place, in the view's coordinates, kept inside the view.
        readonly property point anchorAt: {
            const r = editor.region
            const p = editor._pic
            if (!r)
                return Qt.point(editor._viewW / 2 - width / 2, editor._viewH / 2 - height / 2)
            const fx = r.kind === "rect" ? r.x + r.w : r.x
            const fy = r.kind === "rect" ? r.y + r.h : r.y
            return Qt.point(p.x + fx * p.width + Theme.spacing, p.y + fy * p.height + Theme.spacing)
        }
        x: Math.max(Theme.spacing, Math.min(editor._viewW - width - Theme.spacing, anchorAt.x)) - editor._pic.x
        y: Math.max(Theme.spacing, Math.min(editor._viewH - height - Theme.spacing, anchorAt.y)) - editor._pic.y
        radius: Theme.radius
        color: Theme.surfaceRaised
        border.color: Theme.textMuted
        border.width: 1

        Column {
            id: column
            x: Theme.spacing / 2
            y: Theme.spacing / 2
            width: box.width - Theme.spacing
            spacing: Theme.spacing / 2

            QQC.ScrollView {
                id: scroll
                width: column.width
                height: Theme.fontSize * 6
                clip: true

                QQC.TextArea {
                    id: field
                    objectName: "noteField"
                    activeFocusOnTab: true
                    readOnly: editor.busy
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
                    color: Theme.text
                    selectionColor: Theme.accent
                    selectedTextColor: Theme.bg
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontSize
                    Accessible.name: "Note text"
                    Accessible.description: "Enter saves, Shift+Enter starts a new line, Esc cancels."
                    background: Rectangle {
                        color: Theme.surface
                        radius: Theme.radius
                        border.color: field.activeFocus ? Theme.focus : Theme.textMuted
                        border.width: field.activeFocus ? Theme.focusWidth : 1
                    }

                    Keys.onPressed: event => {
                        if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                                && !(event.modifiers & Qt.ShiftModifier)) {
                            event.accepted = true
                            editor.save()
                        } else if (event.key === Qt.Key_Escape) {
                            event.accepted = true
                            if (!editor.busy)
                                editor.cancelled()
                        }
                    }
                }
            }

            Text {
                objectName: "noteCounter"
                width: column.width
                horizontalAlignment: Text.AlignRight
                text: String(editor.count).replace(/\B(?=(\d{3})+(?!\d))/g, ",") + " of 2,000"
                textFormat: Text.PlainText
                color: editor.count > NoteWords.maxLength ? Theme.danger : Theme.textMuted
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                objectName: "noteError"
                width: column.width
                visible: text !== ""
                text: editor.error
                textFormat: Text.PlainText
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                maximumLineCount: 1
                elide: Text.ElideRight
                color: Theme.danger
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
    }
}
