// The Asset browser's active filters as chips over the grid (APP-157): one chip per chosen value
// of the source's filters, each removable. A chip's remove control is the chip itself: a Button to
// a screen reader, named for what it removes ("Remove filter: Status approved"), pressed with a
// click, Space, Return, Enter, Delete or Backspace. Removing a facet's last value removes its
// argument. The search's `text` has the search field, and the Inbox's `state` is the Inbox's own:
// neither is a chip.
//
// It holds no state: the panel gives it `filters` (`assets.query` arguments) and it says which
// filters the user left (`filtersEdited(next)`, a new object). Every value is shown as plain text.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "FacetText.js" as FacetText

Flow {
    id: root

    // The source's filters: {field: value}.
    property var filters: ({})

    // The filters after a chip was removed.
    signal filtersEdited(var next)

    // [{field, value, text, name}] in the filters' order, one per chosen value.
    readonly property var chips: {
        const out = []
        for (const field of Object.keys(filters)) {
            if (field === "text" || field === "state")
                continue
            const values = FacetText.values(filters[field])
            for (const value of values) {
                out.push({field: field, value: value, index: out.filter(c => c.field === field).length,
                          text: FacetText.chipText(field, value, shown), name: FacetText.chipName(field, value, shown)})
            }
        }
        return out
    }

    function shown(text, max) {
        return Core.shownText(text, max)
    }

    // The filters without one value of `field`: the argument goes with its last value.
    function without(field, value) {
        const next = Object.assign({}, filters)
        const list = FacetText.values(next[field])
        const left = list.filter(v => v !== value)
        if (left.length === 0 || !FacetText.isList(next[field]))
            delete next[field]
        else
            next[field] = left
        return next
    }

    function remove(field, value) {
        filtersEdited(without(field, value))
    }

    spacing: Theme.spacing / 2
    visible: chips.length > 0
    height: visible ? implicitHeight : 0

    Repeater {
        model: root.chips
        delegate: LChip {
            required property var modelData
            objectName: "filterChip_" + modelData.field + "_" + modelData.index
            text: modelData.text
            Accessible.name: modelData.name
            Accessible.description: ""
            onClicked: root.remove(modelData.field, modelData.value)
            onRemoveRequested: root.remove(modelData.field, modelData.value)
        }
    }
}
