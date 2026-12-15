// The Asset browser's words for its filters (APP-157), shared by the facet panel and the chips:
// each `assets.query` argument's name and each value as shown. Types and statuses no studio
// declares show by their id (P4c-R37); a status's `_` reads as a space, as on the tiles. Every
// value goes through `shown` (the caller's Core.shownText: untrusted text, Appendix J "Asset
// browser").
.pragma library
.import "../../core/StatusWords.js" as StatusWords

// The facets' names, by argument.
const fieldNames = {status: "Status", type: "Type", tags: "Tag", rating_min: "Rating", label: "Label",
                    flag: "Flag", notes: "Notes", deprecated: "Deprecated"}

const labelNames = {red: "Red", yellow: "Yellow", green: "Green", blue: "Blue", purple: "Purple", none: "No label"}
const flagNames = {pick: "Picked", reject: "Rejected"}

// Whether `value` is a list: a JS array, or a list that came through a `var` signal argument or
// property (a sequence, which Array.isArray doesn't take).
function isList(value) {
    return Array.isArray(value) || (typeof value === "object" && value !== null && typeof value.length === "number")
}

// An argument's values as a list: a list as it is, one value as a list of one, none as none.
function values(value) {
    if (value === undefined || value === null)
        return []
    return isList(value) ? Array.prototype.slice.call(value) : [value]
}

// A value as shown in a facet row and a chip.
function valueText(field, value, shown) {
    if (field === "status")
        return StatusWords.word(value, shown)
    if (field === "label")
        return labelNames[value] || shown(String(value), 60)
    if (field === "flag")
        return flagNames[value] || shown(String(value), 60)
    if (field === "rating_min")
        return Number(value) >= 5 ? "★ 5" : "★ " + Number(value) + " and up"
    return shown(String(value), 60)
}

// A chip's text: "Status: Approved", "Has open notes", "Show deprecated".
function chipText(field, value, shown) {
    if (field === "notes" && value === "open")
        return "Has open notes"
    if (field === "deprecated" && value === "show")
        return "Show deprecated"
    return (fieldNames[field] || shown(String(field), 40)) + ": " + valueText(field, value, shown)
}

// A chip's accessible name: what pressing it removes ("Remove filter: Status Approved").
function chipName(field, value, shown) {
    if ((field === "notes" && value === "open") || (field === "deprecated" && value === "show"))
        return "Remove filter: " + chipText(field, value, shown)
    return "Remove filter: " + (fieldNames[field] || shown(String(field), 40)) + " " + valueText(field, value, shown)
}
