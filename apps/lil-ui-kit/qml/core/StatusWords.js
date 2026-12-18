// An asset status in words, as every panel shows it (APP-111, APP-157): a `candidate` is a take
// waiting (APP-163, the glossary's take), the other known statuses read as words, and a status no
// studio declares shows by its id with `_` read as a space (P4c-R37). Only the words change: a
// filter's or saved search's stored value stays the status id. `shown` is the caller's
// Core.shownText (untrusted text, Appendix J "Asset browser").
.pragma library

const known = {planned: "Planned", in_progress: "In progress", candidate: "Take waiting", in_review: "In review",
               approved: "Approved", exported: "Exported", released: "Released", stale: "Stale",
               blocked: "Blocked", deprecated: "Deprecated"}

// The label of an asset the index derives out of date (`AssetSummary.stale`, CORE-048, APP-147),
// and why, its tooltip and accessible description.
var outOfDate = "Out of date"
var outOfDateWhy = "Made from an older version of something that has changed since"

// Why an asset AssetDetail reads as gone can't be shown, by its `goneReason`, in the same words in
// the Inspector and Review (branch audit L-2): "trashed", "moved", or anything else (unknown).
function gone(reason) {
    return reason === "trashed" ? "This asset is in the trash."
         : reason === "moved" ? "This asset was renamed or moved; select it again in the Asset browser."
         : "This asset can't be found; it may have been renamed or removed."
}

// `status` in words, cut to `max` (60 by default); "" for none.
function word(status, shown, max) {
    if (status === undefined || status === null || status === "")
        return ""
    const id = String(status)
    return Object.prototype.hasOwnProperty.call(known, id) ? known[id] : shown(id.replace(/_/g, " "), max || 60)
}
