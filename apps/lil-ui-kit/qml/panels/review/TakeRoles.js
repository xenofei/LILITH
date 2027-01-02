.pragma library
// AssetDetail's `takes` roles, in the bridge's order (lil_qt asset_detail.rs TAKE_ROLES), numbered
// from Qt.UserRole. Review reads them by number through `data()` (never `get()`, which reads
// `thumb` and so asks for thumbnails); tst_review checks each name against the row `get()` gives,
// so a reorder in the bridge fails a test.

var names = ["run_id", "round", "open", "take", "file", "media_kind", "flag", "rating", "thumb", "qa", "display_path",
             "source", "pass", "profile"]

// The role number of `name`.
function role(name) {
    var i = names.indexOf(name)
    if (i < 0)
        throw new Error("no takes role " + name)
    return Qt.UserRole + i
}
