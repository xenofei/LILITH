// One tile per asset (APP-147), as OD-16 chose: the picture with its badges on it, the status top
// left ("Out of date" under it when the index derives the asset out of date, `stale`, CORE-048,
// and the status doesn't already say "Stale"),
// the approved version bottom left, the counters top right (rounds waiting for review, open
// notes), the marks bottom right (a working document, a linked outside file, stale, blocked, needs
// repair) beside the stack button of a tile with rounds waiting; the name under the picture, and
// under it the rating and the label. A deprecated asset is dimmed; an Inbox item says "untrusted"
// where an asset shows its status ("not copied" when it was refused, its accessible name saying why
// in the panel's words, `grid.refusedWords`), and has no version. A row too large to list (`row_cut`,
// ARCH-025) is a stub of its ids: its badge says "too large to list" in place of a status it
// doesn't have (an asset's is read whole and replaces it; an Inbox item's stays).
//
// It is AssetGrid's delegate: its data are the AssetListModel roles it declares (required
// properties, so only those are read), and the grid gives it its size, its selection and the
// keyboard focus. It is light on purpose (the first-page budget, P4c-R23): one badge says the
// status or "untrusted"; the counters and the marks are made only for what the row has (a Repeater
// over the ones it shows), the version and the rating only when there is one (Loaders); and the
// hover tooltip is the grid's, one for every tile.
//
// Every name and tag is plain text (Review Focus 3): the name goes through Core.shownText (control
// and direction characters shown as markers, cut at 200 characters), elided on one line.
//
// Role Row (the grid is one tab stop, APP-156), named "<name>, <status>, version <v>"; the status
// log's `by` is its description, as it is the tooltip's last line.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../../core/StatusWords.js" as StatusWords

Item {
    id: tile

    // A mark on the picture: one glyph in a small round plate, named for a screen reader.
    component TileMark: Rectangle {
        property string glyph
        property string name
        property color tone: Theme.text
        width: 16
        height: 16
        radius: 8
        color: Theme.bg
        border.width: 1
        border.color: tone
        Accessible.role: Accessible.StaticText
        Accessible.name: name
        Text {
            anchors.centerIn: parent
            text: parent.glyph
            textFormat: Text.PlainText
            color: parent.tone
            font.pixelSize: Theme.fontSize - 3
            font.bold: true
        }
    }

    required property int index
    required property string ref
    required property string asset_id
    required property string name
    required property string status
    required property string approved_version
    required property real runs_waiting
    required property real open_notes
    required property bool working_doc
    required property bool external
    required property bool needs_repair
    // The index's derived flag (CORE-048), not the `stale` status.
    required property bool stale
    // A stub (ARCH-025): too large to list, its ids only.
    required property bool row_cut
    required property real rating
    required property string label
    required property bool deprecated
    required property bool untrusted
    // An Inbox item that wasn't copied: why (its code), else "".
    required property string refused
    required property string last_change_by
    required property string display_path
    required property var thumb

    // The grid this tile is in (GridView.view, kept for the bindings below).
    readonly property var grid: GridView.view
    // The picture's side in pixels: a thumbnail tier (Theme.tileSizes).
    readonly property int tilePx: grid ? grid.tilePx : 96
    readonly property bool selected: !!grid && grid.selectionRevision >= 0 && grid.isSelected(ref)
    readonly property bool current: GridView.isCurrentItem
    readonly property bool expanded: !!grid && grid.expandedRef !== "" && grid.expandedRef === ref

    // What is shown, as shown.
    readonly property string shownName: Core.shownText(name !== "" ? name : asset_id, 200)
    readonly property string shownStatus: StatusWords.word(status, Core.shownText)
    readonly property string shownVersion: Core.shownText(approved_version, 40)
    // A refused Inbox item's reason in words (the panel's, through the grid).
    readonly property string refusedText: refused === "" ? ""
                                          : grid && typeof grid.refusedWords === "function" ? grid.refusedWords(refused)
                                          : Core.shownText(refused, 60)
    readonly property bool statusStale: status === "stale"
    // "Out of date" is shown only when the status doesn't already say "Stale" (APP-147).
    readonly property bool outOfDate: stale && !statusStale && !untrusted
    readonly property bool blocked: status === "blocked"
    // The counters and the marks it shows: [{id (the item's objectName), text, name, kind or tone}].
    readonly property var counters: {
        const c = []
        if (runs_waiting > 0)
            c.push({id: "runsBadge", text: String(runs_waiting), kind: "warning",
                    name: runs_waiting === 1 ? "1 round waiting" : runs_waiting + " rounds waiting"})
        if (open_notes > 0)
            c.push({id: "notesBadge", text: String(open_notes), kind: "info",
                    name: open_notes === 1 ? "1 open note" : open_notes + " open notes"})
        return c
    }
    readonly property var marks: {
        const m = []
        if (working_doc)
            m.push({id: "markWorkingDoc", text: "¶", name: "has a working document", tone: Theme.text})
        if (external)
            m.push({id: "markExternal", text: "↗", name: "links an outside file", tone: Theme.text})
        if (statusStale)
            m.push({id: "markStale", text: "↻", name: "stale", tone: Theme.warning})
        if (blocked)
            m.push({id: "markBlocked", text: "⊘", name: "blocked", tone: Theme.danger})
        if (needs_repair)
            m.push({id: "markRepair", text: "!", name: "needs repair", tone: Theme.danger})
        return m
    }
    // The name and the badges are drawn (the first-page bench waits for this on every tile in view).
    readonly property bool shownReady: nameText.text !== "" && statusBadge.visible

    // The stack button's place in the tile, for the grid's clicks (null when it has none).
    function stackButtonRect() {
        let b = null
        for (let i = 0; i < marksRow.children.length; ++i) {
            const c = marksRow.children[i]
            if (c.item && c.item.objectName === "stackButton")
                b = c.item
        }
        if (!b || !b.visible)
            return null
        const p = b.mapToItem(tile, 0, 0)
        return Qt.rect(p.x, p.y, b.width, b.height)
    }

    width: grid ? grid.cellWidth : tilePx + 2 * Theme.spacing
    height: grid ? grid.cellHeight : tilePx + 60
    opacity: deprecated ? 0.45 : 1

    Accessible.role: Accessible.Row
    Accessible.name: untrusted ? shownName + ", untrusted Inbox item" + (refused !== "" ? ", not copied: " + refusedText : "")
                               : shownName + ", " + shownStatus
                                 + (approved_version !== "" ? ", version " + shownVersion : "")
                                 + (outOfDate ? ", " + StatusWords.outOfDate.toLowerCase() : "")
                                 + (deprecated ? ", deprecated" : "")
    Accessible.description: last_change_by !== "" ? "Status set by " + Core.shownText(last_change_by, 80) : ""
    Accessible.selected: selected

    // A click selects (Ctrl adds or removes, Shift selects a range); on the stack button it opens or
    // closes the stack. A right click asks for the context menu. The grid does the work.
    TapHandler {
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        onTapped: (eventPoint, button) => {
            if (!tile.grid)
                return
            if (button === Qt.RightButton)
                tile.grid.tileMenu(tile.index, eventPoint.position)
            else
                tile.grid.tileTapped(tile.index, eventPoint.position, point.modifiers)
        }
    }

    // A left-button mouse drag past the drag distance drags this tile's asset out (the grid's
    // tileDragStarted); the tap above gives way to it.
    DragHandler {
        objectName: "tileDrag"
        target: null
        acceptedDevices: PointerDevice.Mouse
        acceptedButtons: Qt.LeftButton
        onActiveChanged: {
            if (active && tile.grid)
                tile.grid.tileDragStarted(tile.index, tile)
        }
    }

    Rectangle {
        id: frame
        objectName: "picture"
        x: Theme.spacing
        y: Theme.spacing
        width: tile.tilePx
        height: tile.tilePx
        radius: Theme.radius
        color: Theme.surfaceRaised

        ThumbImage {
            anchors.fill: parent
            path: tile.display_path
            thumb: tile.thumb
            tier: tile.tilePx
        }

        // The status, or "untrusted" on an Inbox item (which has none): "not copied" on a refused one.
        LBadge {
            id: statusBadge
            objectName: tile.row_cut ? "rowCutBadge" : tile.untrusted ? "untrustedBadge" : "statusBadge"
            x: 4
            y: 4
            // Cut to the space left of the counters (of the tile with none).
            width: Math.max(0, Math.min(implicitWidth, (countersRow.width > 0 ? countersRow.x - 2 : frame.width - 4) - x))
            elide: Text.ElideRight
            text: tile.row_cut ? "too large to list"
                : tile.untrusted ? (tile.refused !== "" ? "not copied" : "untrusted") : tile.shownStatus
            kind: tile.row_cut || tile.untrusted ? "warning"
                : tile.status === "approved" || tile.status === "exported" || tile.status === "released" ? "ok"
                : tile.status === "blocked" ? "danger"
                : tile.status === "stale" || tile.status === "in_review" ? "warning" : "info"
        }

        // Under the status: "Out of date", when the index derives it (CORE-048).
        Loader {
            x: 4
            y: statusBadge.y + statusBadge.height + 2
            active: tile.outOfDate
            sourceComponent: LBadge {
                objectName: "outOfDateBadge"
                width: Math.min(implicitWidth, frame.width - 8)
                elide: Text.ElideRight
                text: StatusWords.outOfDate
                kind: "warning"
                Accessible.description: StatusWords.outOfDateWhy
            }
        }

        // The counters: rounds waiting for review and open notes.
        Row {
            id: countersRow
            anchors.top: parent.top
            anchors.right: parent.right
            anchors.margins: 4
            spacing: 2
            Repeater {
                model: tile.counters
                delegate: LBadge {
                    required property var modelData
                    objectName: modelData.id
                    text: modelData.text
                    name: modelData.name
                    kind: modelData.kind
                }
            }
        }

        Loader {
            x: 4
            y: frame.height - height - 4
            active: tile.approved_version !== "" && !tile.untrusted
            sourceComponent: LBadge {
                objectName: "versionBadge"
                // Cut to the space left of the marks (of the tile with none).
                width: Math.max(0, Math.min(implicitWidth, (marksRow.width > 0 ? marksRow.x - 2 : frame.width - 4) - 4))
                elide: Text.ElideRight
                text: "v" + tile.shownVersion
                name: "version " + tile.shownVersion
                kind: "ok"
            }
        }

        // The marks, and the stack button of a tile with rounds waiting.
        Row {
            id: marksRow
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: 4
            spacing: 2
            Repeater {
                model: tile.marks
                delegate: TileMark {
                    required property var modelData
                    objectName: modelData.id
                    glyph: modelData.text
                    name: modelData.name
                    tone: modelData.tone
                }
            }
            // Opens and closes the stack of the latest round's takes: a button to a screen reader
            // (its press action does it), not a tab stop: the grid takes the click and Return, so
            // it stays one tab stop.
            Loader {
                active: tile.runs_waiting > 0
                sourceComponent: TileMark {
                    objectName: "stackButton"
                    glyph: tile.expanded ? "▼" : "▶"
                    name: tile.expanded ? "Hide the takes" : "Show the takes"
                    tone: Theme.accent
                    Accessible.role: Accessible.Button
                    Accessible.onPressAction: {
                        if (tile.grid) {
                            tile.grid.userActed()
                            tile.grid.toggleStack(tile.index)
                        }
                    }
                }
            }
        }
    }

    // The selection and, on the current tile while the grid has the keyboard, the focus ring.
    Rectangle {
        objectName: "selectionRing"
        x: frame.x - 3
        y: frame.y - 3
        width: frame.width + 6
        height: frame.height + 6
        radius: Theme.radius + 2
        color: "transparent"
        visible: tile.selected || (tile.current && !!tile.grid && tile.grid.activeFocus)
        border.width: Theme.focusWidth
        border.color: tile.current && !!tile.grid && tile.grid.activeFocus ? Theme.focus : Theme.accent
    }

    Text {
        id: nameText
        objectName: "nameText"
        x: frame.x
        y: frame.y + frame.height + 3
        width: frame.width
        text: tile.shownName
        textFormat: Text.PlainText
        elide: Text.ElideRight
        maximumLineCount: 1
        wrapMode: Text.NoWrap
        color: Theme.text
        font.pixelSize: Theme.fontSize
    }

    // The rating and the label, under the name.
    Loader {
        x: frame.x
        y: nameText.y + nameText.height + 1
        active: tile.rating > 0 || tile.label !== ""
        sourceComponent: Row {
            spacing: 4
            Rectangle {
                objectName: "labelDot"
                anchors.verticalCenter: parent.verticalCenter
                visible: tile.label !== ""
                width: 9
                height: 9
                radius: 4.5
                color: tile.label === "red" ? Theme.labelRed : tile.label === "yellow" ? Theme.labelYellow
                     : tile.label === "green" ? Theme.labelGreen : tile.label === "blue" ? Theme.labelBlue
                     : tile.label === "purple" ? Theme.labelPurple : Theme.textMuted
                Accessible.role: Accessible.StaticText
                Accessible.name: "label " + Core.shownText(tile.label, 40)
            }
            Text {
                objectName: "ratingStars"
                visible: tile.rating > 0
                readonly property int stars: Math.max(0, Math.min(5, Math.round(tile.rating)))
                text: "★★★★★".slice(0, stars) + "☆☆☆☆☆".slice(stars)
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize - 2
                Accessible.role: Accessible.StaticText
                Accessible.name: "rated " + stars + " of 5"
            }
        }
    }
}
