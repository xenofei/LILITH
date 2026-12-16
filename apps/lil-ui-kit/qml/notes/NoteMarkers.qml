// Note markers (plan 4e, Task 9; QA-092): over a window, each note made in the current panel
// layout shows a note marker on each of its pointed parts, an outline at the part's rect (mapped
// from the note's device pixels into this window's logical ones) with a dot, both coloured by the
// note's state (NoteStates.js, the theme's own colours). Hovering a marker shows the note's text
// and state. Markers take no click, key or wheel: the app under them works as before.
//
// "Made in the current panel layout": note.json v1 records the layout as its context's
// `visible_panels` and `window` ({w, h, scale}), so a note's markers show while the same panels
// are open in a window of the same size and scale (`layout`, ShellWindow's). Only the pointed
// parts of this window show: those whose outermost declaration is `windowFile`
// (NoteStates.inWindow), so a part pointed at in a floating dock window isn't drawn here.
// Notes are read through the bridge (`notes`, NotesBridge), again whenever its list is read.
import QtQuick
import Lilith.UiKit
import "NoteStates.js" as NoteStates

Item {
    id: root

    // The NotesBridge.
    property var notes: null
    // The current layout: {visiblePanels: [panel ids, Panels.js order], window: {w, h, scale}}.
    property var layout: null
    // This window's own QML file, repo-relative (ShellWindow's: apps/lil-ui-kit/qml/shell/ShellWindow.qml).
    property string windowFile
    // Bumped each time the bridge reads its list again.
    property int revision: 0

    // [{noteId, state, text, x, y, width, height}], logical pixels of this window.
    // (`revision` is an argument, so the binding depends on it.)
    readonly property var markers: compute(revision)
    readonly property int count: markers.length
    // The marker under the mouse pointer (its index in `markers`), or -1; a new list forgets it.
    property int hoveredIndex: -1
    readonly property var hovered: hoveredIndex >= 0 && hoveredIndex < markers.length ? markers[hoveredIndex] : null
    onMarkersChanged: hoveredIndex = -1
    readonly property alias tip: tip
    readonly property alias repeater: repeater

    Connections {
        target: root.notes
        ignoreUnknownSignals: true
        function onModelReset() {
            root.revision++
        }
    }

    function sameList(a, b) {
        return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((v, i) => v === b[i])
    }

    function sameLayout(context) {
        const now = layout
        if (!now || !now.window || !context || !context.window)
            return false
        return sameList(context.visible_panels, now.visiblePanels)
               && context.window.w === now.window.w && context.window.h === now.window.h
               && context.window.scale === now.window.scale
    }

    function compute(_revision) {
        const out = []
        if (!notes || !layout)
            return out
        const rows = notes.rowCount()
        for (let row = 0; row < rows; ++row) {
            const summary = notes.get(row)
            const read = summary ? notes.noteJson(summary.noteId) : ""
            if (read === "")
                continue
            const both = JSON.parse(read)
            if (!sameLayout(both.note.context))
                continue
            for (const pick of both.note.picks) {
                if (!NoteStates.inWindow(pick, windowFile))
                    continue
                const r = NoteStates.logicalRect(pick, both.note.context.window.scale)
                out.push({noteId: summary.noteId, state: both.state.state, text: both.note.text,
                          x: r.x, y: r.y, width: r.width, height: r.height})
            }
        }
        return out
    }

    Repeater {
        id: repeater
        model: root.markers

        Rectangle {
            id: marker
            objectName: "noteMarker"
            required property var modelData
            required property int index
            readonly property color stateColour: NoteStates.colour(modelData.state, Theme)
            x: modelData.x
            y: modelData.y
            width: modelData.width
            height: modelData.height
            color: "transparent"
            radius: Theme.radius
            border.color: stateColour
            border.width: 2

            Accessible.role: Accessible.Graphic
            Accessible.name: "Note marker: " + NoteStates.word(modelData.state) + ": " + modelData.text

            Rectangle {
                objectName: "noteMarkerDot"
                width: 12
                height: 12
                radius: 6
                x: -width / 2
                y: -height / 2
                color: marker.stateColour
                border.color: Theme.bg
                border.width: 1
            }

            HoverHandler {
                onHoveredChanged: {
                    if (hovered)
                        root.hoveredIndex = marker.index
                    else if (root.hoveredIndex === marker.index)
                        root.hoveredIndex = -1
                }
            }
        }
    }

    // The hovered marker's text and state.
    Rectangle {
        id: tip
        objectName: "noteMarkerTip"
        readonly property string text: root.hovered
                                       ? NoteStates.word(root.hovered.state) + ": " + root.hovered.text : ""
        visible: root.hovered !== null
        x: root.hovered ? Math.max(0, Math.min(root.hovered.x, root.width - width)) : 0
        y: root.hovered ? Math.min(root.hovered.y + root.hovered.height + 4, Math.max(0, root.height - height)) : 0
        width: 360 + 2 * Theme.spacing
        height: tipText.implicitHeight + Theme.spacing
        radius: Theme.radius
        color: Theme.surfaceRaised
        border.color: root.hovered ? NoteStates.colour(root.hovered.state, Theme) : Theme.textMuted
        border.width: 1

        Text {
            id: tipText
            x: Theme.spacing
            y: Theme.spacing / 2
            width: 360
            text: tip.text
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 6
            elide: Text.ElideRight
            color: Theme.text
        }
    }
}
