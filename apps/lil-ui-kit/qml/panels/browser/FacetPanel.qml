// The Asset browser's facet panel (APP-157, CORE-152, CORE-170; P4c-R6, P4c-R37): the values of
// Status, Type, Tags, Rating, Label and Flag with their live counts, then "Has open notes" and
// "Show deprecated". Values within one facet combine with OR, facets with AND (the core's rule:
// each list argument matches any of its values, and arguments combine with AND).
//
// Counts come from `facetsJson` (AssetListModel's, the core's `facets`) and nothing else (while a
// change of filters is read, the last ones of the same source stay shown; a change of source, or a
// read that fails, drops them); a value that is
// chosen stays listed with a count of 0 when the facets no longer name it, so it can be unticked.
// One click (or Space or Return on the current row) toggles one value. Each facet sends its values
// as the core takes several for its argument (`QueryArgs`): `status`, `type`, `tags`,
// `label` and `flag` as a list; Rating is `rating_min`, one value, so its rows are "★ N and up"
// (counted as the sum of the facet's counts of N and over) and choosing one replaces the other;
// "Has open notes" sends `notes: "open"` with `facets.notes`' count; "Show deprecated" sends
// `deprecated: "show"`, and its absence leaves the list's default (`hide`). A label row of no label
// sends `none`; a status, type or flag of none (`null`) has no argument, so it isn't listed. Tags
// show the ten largest counts and the chosen ones; "More tags" shows the rest the core listed (its
// 100 largest), and "Fewer tags" hides them again. Tags compare without case, as the core matches
// them: a chosen "sea" is the facet's "Sea", one row with the facet's spelling, and unticking it
// removes the chosen value whatever its case. Types and statuses no studio declares show by their
// id.
//
// One tab stop: a list (role List) whose rows (role ListItem, checkable) the arrow keys move
// through; Space or Return toggles the current row. It takes no letter key. It holds no state of
// the panel's: the panel gives it `filters` and `facetsJson`, and it says what the user asked for
// (`filtersEdited(next)`, a new object).
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "FacetText.js" as FacetText

ListView {
    id: root

    // The source's filters (`assets.query` arguments).
    property var filters: ({})
    // The list's facets as JSON text (`{status, type, tags, rating, label, flag, notes, tags_more}`),
    // or "" before any came.
    property string facetsJson
    // The source the facets are of: a change of it drops the facets kept.
    property string source
    // The list's read failed (AssetListModel's `error`): the facets kept are dropped.
    property bool failed: false
    // The last facets of this source: a change of filters lists anew, and until the new facets
    // come the rows keep the last ones (and the keyboard its row).
    property string _kept
    onFacetsJsonChanged: {
        if (facetsJson !== "")
            _kept = facetsJson
    }
    onSourceChanged: _kept = ""
    onFailedChanged: {
        if (failed)
            _kept = ""
    }
    // The tags past the first ten are shown.
    property bool tagsExpanded: false
    // How many tags show before "More tags".
    readonly property int tagsShown: 10

    // The filters after a row was toggled.
    signal filtersEdited(var next)

    // The facets, parsed once per change (not in a delegate).
    readonly property var facets: {
        if (_kept === "")
            return null
        try {
            const f = JSON.parse(_kept)
            return f && typeof f === "object" ? f : null
        } catch (e) {
            return null
        }
    }

    // The rows as shown: [{key, group, heading, facet, valueJson, text, count, checked, kind}];
    // `heading` is the group's name on its first row, else "".
    readonly property var rows: {
        const out = []
        const f = facets || {}
        const counted = facets !== null
        const listOf = name => Array.isArray(f[name]) ? f[name] : []
        const push = (group, facet, value, text, count, checked, kind) =>
            out.push({key: facet + "|" + String(value), group: group, facet: facet,
                      valueJson: JSON.stringify(value), text: text, count: counted ? count : -1,
                      checked: checked, kind: kind || "value"})
        // A list facet: its values in the core's order (none left out), then the chosen ones it
        // doesn't name, at 0.
        const listFacet = (group, field, entries, argOf, limit) => {
            const chosen = FacetText.values(filters[field]).map(String)
            const has = (list, value) => list.some(v => sameValue(field, v, value))
            const seen = []
            let shownCount = 0
            let hidden = 0
            for (const e of entries) {
                const value = argOf(e.value)
                if (value === null || has(seen, value))
                    continue
                seen.push(value)
                const on = has(chosen, value)
                if (limit !== undefined && shownCount >= limit && !on) {
                    ++hidden
                    continue
                }
                ++shownCount
                push(group, field, value, FacetText.valueText(field, value, root.shown), Number(e.count) || 0, on)
            }
            for (const value of chosen) {
                if (!has(seen, value)) {
                    seen.push(value)
                    push(group, field, value, FacetText.valueText(field, value, root.shown), 0, true)
                }
            }
            return hidden
        }
        const plain = v => typeof v === "string" ? v : null
        listFacet("Status", "status", listOf("status"), plain)
        listFacet("Type", "type", listOf("type"), plain)
        const hiddenTags = listFacet("Tags", "tags", listOf("tags"), plain, tagsExpanded ? undefined : tagsShown)
        if (hiddenTags > 0)
            push("Tags", "tags_more", "more", "More tags (" + hiddenTags + ")", -1, false, "more")
        else if (tagsExpanded && listOf("tags").length > tagsShown)
            push("Tags", "tags_more", "fewer", "Fewer tags", -1, false, "more")
        // Rating: "★ N and up", the sum of the counts of N and over.
        const ratings = listOf("rating")
        const min = filters.rating_min === undefined || filters.rating_min === null ? -1 : Number(filters.rating_min)
        for (let n = 5; n >= 1; --n) {
            const count = ratings.filter(e => Number(e.value) >= n).reduce((s, e) => s + (Number(e.count) || 0), 0)
            if (count > 0 || min === n)
                push("Rating", "rating_min", n, FacetText.valueText("rating_min", n, root.shown), count, min === n)
        }
        listFacet("Label", "label", listOf("label"), v => v === null ? "none" : plain(v))
        listFacet("Flag", "flag", listOf("flag"), plain)
        const notes = listOf("notes").find(e => e.value === "open")
        push("Notes", "notes", "open", "Has open notes", notes ? Number(notes.count) || 0 : 0, filters.notes === "open")
        push("Deprecated", "deprecated", "show", "Show deprecated", -1, filters.deprecated === "show", "toggle")
        for (let i = 0; i < out.length; ++i)
            out[i].heading = i === 0 || out[i - 1].group !== out[i].group ? out[i].group : ""
        return out
    }

    function shown(text, max) {
        return Core.shownText(text, max)
    }

    // Whether two values of `field` are the same: tags without case, the others as they are.
    function sameValue(field, a, b) {
        return field === "tags" ? String(a).toLowerCase() === String(b).toLowerCase() : String(a) === String(b)
    }

    // The rows into the model: values changed in place when the same rows are listed, else the
    // whole list anew, keeping the current row by key.
    function place() {
        const next = rows
        let same = facetModel.count === next.length
        for (let i = 0; same && i < next.length; ++i)
            same = facetModel.get(i).key === next[i].key
        if (same) {
            for (let i = 0; i < next.length; ++i) {
                const r = facetModel.get(i)
                if (r.text !== next[i].text)
                    facetModel.setProperty(i, "text", next[i].text)
                if (r.count !== next[i].count)
                    facetModel.setProperty(i, "count", next[i].count)
                if (r.checked !== next[i].checked)
                    facetModel.setProperty(i, "checked", next[i].checked)
            }
            return
        }
        const key = currentIndex >= 0 && currentIndex < facetModel.count ? facetModel.get(currentIndex).key : ""
        facetModel.clear()
        for (const r of next)
            facetModel.append(r)
        currentIndex = key === "" ? -1 : next.findIndex(r => r.key === key)
    }

    onRowsChanged: place()
    Component.onCompleted: place()

    // The filters with the row at `index` toggled.
    function toggled(index) {
        const r = facetModel.get(index)
        const value = JSON.parse(r.valueJson)
        const next = Object.assign({}, filters)
        if (r.kind === "more") {
            tagsExpanded = value === "more"
            return null
        }
        if (r.facet === "rating_min") {
            if (r.checked)
                delete next.rating_min
            else
                next.rating_min = value
        } else if (r.facet === "notes" || r.facet === "deprecated") {
            if (r.checked)
                delete next[r.facet]
            else
                next[r.facet] = value
        } else {
            const list = FacetText.values(next[r.facet]).filter(v => !sameValue(r.facet, v, value))
            if (!r.checked)
                list.push(value)
            if (list.length === 0)
                delete next[r.facet]
            else
                next[r.facet] = list
        }
        return next
    }

    function toggle(index) {
        if (index < 0 || index >= facetModel.count)
            return
        const next = toggled(index)
        if (next)
            filtersEdited(next)
    }

    objectName: "facetPanel"
    implicitHeight: contentHeight
    interactive: false
    activeFocusOnTab: true
    keyNavigationEnabled: true
    highlightMoveDuration: 0
    spacing: 0

    Accessible.role: Accessible.List
    Accessible.name: "Filters"

    Keys.onSpacePressed: event => {
        toggle(currentIndex)
        event.accepted = currentIndex >= 0
    }
    Keys.onReturnPressed: event => {
        toggle(currentIndex)
        event.accepted = currentIndex >= 0
    }
    Keys.onEnterPressed: event => {
        toggle(currentIndex)
        event.accepted = currentIndex >= 0
    }
    // The first row takes the keyboard's place when the list gets it with none.
    onActiveFocusChanged: {
        if (activeFocus && currentIndex < 0 && count > 0)
            currentIndex = 0
    }

    model: ListModel {
        id: facetModel
    }

    // Each group's heading is drawn on its first row (not a ListView section: a section item
    // the view reuses after the rows are listed anew can keep an earlier group's name).
    delegate: Item {
        id: row

        required property int index
        required property string key
        required property string facet
        required property string heading
        required property string text
        required property int count
        required property bool checked
        required property string kind

        objectName: "facetRow_" + key
        width: ListView.view.width
        height: body.y + body.height

        Accessible.role: Accessible.ListItem
        Accessible.name: kind === "more" ? text
                         : (facet === "notes" || facet === "deprecated" ? text : FacetText.fieldNames[facet] + " " + text)
                           + (count >= 0 ? ", " + count : "")
        Accessible.checkable: kind !== "more"
        Accessible.checked: checked
        Accessible.selected: ListView.isCurrentItem

        Text {
            id: headingText
            width: parent.width
            visible: row.heading !== ""
            topPadding: row.index > 0 ? Theme.spacing : 0
            bottomPadding: Theme.spacing / 4
            text: row.heading
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
            font.bold: true
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }

        Rectangle {
            id: body
            objectName: "rowBody"
            y: headingText.visible ? headingText.implicitHeight : 0
            width: parent.width
            height: Math.max(rowText.implicitHeight, countText.implicitHeight) + Theme.spacing / 2
            radius: Theme.radius
            color: row.ListView.isCurrentItem && root.activeFocus ? Theme.surfaceRaised : mouse.containsMouse ? Theme.surfaceRaised : "transparent"
            border.width: row.ListView.isCurrentItem && root.activeFocus ? Theme.focusWidth : 0
            border.color: Theme.focus

            // The tick: a box, filled when chosen.
            Rectangle {
                id: box
                visible: row.kind !== "more"
                x: Theme.spacing / 2
                anchors.verticalCenter: parent.verticalCenter
                width: Theme.fontSize
                height: width
                radius: 2
                color: row.checked ? Theme.accent : "transparent"
                border.color: row.checked ? Theme.accent : Theme.textMuted
                border.width: 1

                Text {
                    anchors.centerIn: parent
                    visible: row.checked
                    text: "✓"
                    textFormat: Text.PlainText
                    color: Theme.bg
                    font.pixelSize: Theme.fontSize - 2
                    font.bold: true
                }
            }

            Text {
                id: rowText
                objectName: "facetText"
                x: box.x + box.width + Theme.spacing / 2
                width: countText.x - x - Theme.spacing / 2
                anchors.verticalCenter: parent.verticalCenter
                text: row.text
                textFormat: Text.PlainText
                elide: Text.ElideRight
                maximumLineCount: 1
                color: row.kind === "more" ? Theme.accent : Theme.text
                font.pixelSize: Theme.fontSize
            }

            Text {
                id: countText
                objectName: "facetCount"
                anchors.right: parent.right
                anchors.rightMargin: Theme.spacing / 2
                anchors.verticalCenter: parent.verticalCenter
                text: row.count >= 0 ? String(row.count) : ""
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize - 1
            }

            MouseArea {
                id: mouse
                anchors.fill: parent
                hoverEnabled: true
                onClicked: {
                    root.currentIndex = row.index
                    root.forceActiveFocus(Qt.MouseFocusReason)
                    root.toggle(row.index)
                }
            }
        }
    }
}
