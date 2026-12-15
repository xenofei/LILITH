// The Asset browser's context menu (APP-147, APP-068, CORE-155, CORE-157, CORE-170; Appendix J
// "Asset browser"), opened by the panel on a tile (a right click) or at the current tile (the
// Menu key, Shift+F10), on what is selected then. Its entries, in order:
//   Open in Review       Review on the tile it was opened on, in the grid view.
//   Add to collection    a submenu: the quick collection first, then each collection (a saved
//                        search has a rule, not a list, so none is offered); before the
//                        collections are read it says so and offers nothing.
//   Copy                 the selected asset's approved version's file (APP-068): one asset at a
//                        time, with an approved version; off otherwise, the reason under it.
//   Copy reference       the selected assets' refs as text, one per line (APP-068): needs no
//                        core, so it is on whenever an asset is selected.
//   Deprecate            for the selected assets not deprecated yet; when every one is, its undo,
//                        "Undo deprecate", for all of them.
//   Move to trash        each selected asset (each asks for a confirmation, CORE-157).
// It does nothing itself: each entry says what was chosen, and the panel sends the calls. Every
// entry that writes is off while the core isn't ready (`requiresCore`), and, as then with no words
// of its own, while any selected ref is of a workspace other than the one shown (rows still listed
// from the workspace a switch left; the panel sends nothing for them either). It is made the first
// time it is used, never with the panel, and no tile holds anything of it.
//
// Collection names are plain text, cut by Core.shownText and elided on one line.
import QtQuick
import QtQuick.Templates as T
import Lilith.Core
import Lilith.UiKit
import "../../core/Refs.js" as Refs

LMenu {
    id: root

    // The tile it was opened on, and the selection then: the refs and their rows
    // (AssetListModel.get maps), in the browser's order.
    property string ref
    property var refs: []
    property var rows: []
    // The source list's `collections.list` entries, and whether they have been read.
    property var collections: []
    property bool collectionsRead: false

    readonly property alias openInReviewItem: openInReview
    readonly property alias collectionsMenu: collectionsMenu
    readonly property alias copyItem: copy
    readonly property alias copyReferenceItem: copyReference
    readonly property alias deprecateItem: deprecate
    readonly property alias trashItem: trash

    // Every selected ref is of the workspace shown: the entries that write may be on.
    readonly property bool ofWorkspace: {
        const id = core && core.workspace ? String(core.workspace.id || "") : ""
        return (refs || []).every(r => Refs.ofWorkspace(r, id))
    }
    // Every selected asset is deprecated: Deprecate becomes its undo.
    readonly property bool allDeprecated: rows.length > 0 && rows.every(r => !!r && r.deprecated === true)
    // What "Add to collection" offers: the quick collection, then the collections in the list's
    // order; [] before the list is read.
    readonly property var targets: {
        if (!collectionsRead)
            return []
        const lists = (collections || []).filter(c => c && c.kind === "collection" && typeof c.id === "string")
        return lists.filter(c => c.builtin === "quick").concat(lists.filter(c => c.builtin !== "quick"))
    }

    signal openInReviewChosen(string ref)
    signal collectionChosen(string id)
    // `deprecated`: true to deprecate, false to undo it.
    signal deprecateChosen(bool deprecated)
    signal trashChosen()
    signal copyChosen()
    signal copyReferenceChosen()

    // Why Copy is off, in words: several selected, or nothing signed off yet; "" when it is on.
    // (The menu never opens on a take: a right click on the open stack opens it on its asset.)
    readonly property string copyReason: rows.length > 1 ? Exports.whyNot("several")
        : rows.length === 1 && !(rows[0] && rows[0].approved_version) ? Exports.whyNot("unsealed") : ""

    title: "Asset"

    // A submenu's entry shows that it opens one.
    delegate: LMenuItem {
        id: entry
        rightPadding: Theme.spacing + (subMenu ? subArrow.implicitWidth + Theme.spacing / 2 : 0)
        arrow: Text {
            id: subArrow
            x: entry.width - width - Theme.spacing
            y: entry.topPadding + (entry.availableHeight - height) / 2
            visible: !!entry.subMenu
            text: "›"
            textFormat: Text.PlainText
            color: entry.enabled ? Theme.text : Theme.textMuted
            font: entry.font
        }
    }

    LMenuItem {
        id: openInReview
        objectName: "menuOpenInReview"
        text: "Open in Review"
        onTriggered: root.openInReviewChosen(root.ref)
    }

    LMenu {
        id: collectionsMenu
        objectName: "menuAddToCollection"
        title: "Add to collection"
        core: root.core

        Instantiator {
            // With the list not read, one entry that says so.
            model: root.collectionsRead ? root.targets : [{id: "", name: ""}]
            delegate: LMenuItem {
                required property var modelData
                readonly property bool isTarget: modelData.id !== ""
                objectName: isTarget ? "menuCollection_" + modelData.id : "menuNoCollections"
                text: isTarget ? Core.shownText(String(modelData.name), 120) : "The collections aren't read yet."
                requiresCore: isTarget
                enabled: isTarget && root.ofWorkspace
                onTriggered: {
                    if (isTarget)
                        root.collectionChosen(modelData.id)
                }
            }
            onObjectAdded: (index, object) => collectionsMenu.insertItem(index, object)
            onObjectRemoved: (index, object) => collectionsMenu.removeItem(object)
        }
    }

    LMenuItem {
        id: copy
        objectName: "menuCopy"
        text: "Copy"
        requiresCore: true
        enabled: root.rows.length === 1 && root.copyReason === ""
        reason: root.copyReason
        onTriggered: root.copyChosen()
    }

    LMenuItem {
        id: copyReference
        objectName: "menuCopyReference"
        text: "Copy reference"
        enabled: root.refs.length > 0
        onTriggered: root.copyReferenceChosen()
    }

    LMenuItem {
        id: deprecate
        objectName: "menuDeprecate"
        text: root.allDeprecated ? "Undo deprecate" : "Deprecate"
        requiresCore: true
        enabled: root.ofWorkspace
        onTriggered: root.deprecateChosen(!root.allDeprecated)
    }

    LMenuItem {
        id: trash
        objectName: "menuTrash"
        text: "Move to trash"
        requiresCore: true
        enabled: root.ofWorkspace
        onTriggered: root.trashChosen()
    }
}
