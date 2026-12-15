// What is selected in the browse-and-review panels (APP-145): one object the shell owns
// (ShellWindow.selection) and hands to every panel that declares `selection`.
//
//   refs    the selected assets' refs, in the browser's order
//   rows    the selected rows' data, as AssetListModel.get(row) gave it at the last selection edit (a snapshot, in `refs` order: a reader that must follow an asset follows it itself, as AssetDetail does)
//   active  the ref of the active item (the one Loupe, Compare or Survey shows), or empty
//   scope   what an edit applies to (APP-145): "grid" (every selected item) or "active" (the active
//           item only)
//   source  the browser source the selection is in ("project:<slug>", "collection:<id>", "all" or
//           "inbox"), or empty
//
// The Asset browser writes `refs`, `rows`, `active` and `source` together; Review writes `scope`:
// "active" in Loupe, Compare and Survey, "grid" otherwise; the Inspector reads them all. A writer
// emits selectionChanged() once it has written a whole change, so a reader can take it in one go.
// A reader follows it with Connections { target: selection; function onSelectionChanged() { ... } }:
// a panel's own `property Selection selection` has a notify signal of the same name, which fires
// only when the object is assigned. A panel gets it after its Component.onCompleted (unlike
// `stateDir` and `shown`) and before its `shown` can turn true, so it reads it in onShownChanged.
import QtQuick

QtObject {
    property var refs: []
    property var rows: []
    property string active
    property string scope: "grid"
    property string source

    signal selectionChanged()
}
