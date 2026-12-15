// The Inspector's Links tab (APP-148): what the asset uses, what uses it, and the state of its files.
//
// Uses: each input by its ref as written and its role; one that doesn't resolve is marked
// "Broken" and is text, one that made the asset stale is marked "Stale". An input that names an asset
// of this workspace is a link: choosing it asks the Asset browser to show that asset (`showAsset`),
// and the Inspector follows the selection; a library or style input is text. An input whose asset
// was renamed or moved since is followed to where it is now (the row's `resolved_ref`): the row
// still shows the name as written, with a quieter "Now: <project>/<asset_id>" under it, and its link
// opens the asset where it is now.
// Used by: each asset that uses this one, a link the same way.
// Files: each file and its state in words.
//
// The rows are AssetDetail's `uses`, `usedBy` and `files`, copied when the asset is read and
// replaced only when they differ, so a read that changes nothing keeps the keyboard where it is.
//
// The keyboard (APP-156): a link that takes it comes into view (InspectorScroll); Page Up, Page Down,
// Home and End scroll the tab (the panel's asset view), so the files below the fold can be read.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "InspectorScroll.js" as Scroll

Flickable {
    id: tab

    required property var panel

    property var uses: []
    property var usedBy: []
    property var files: []
    // The asset (its key) whose read values are shown: when it goes (trash, moved, unknown) or a
    // later read of it fails, they stay shown.
    property string _shownKey

    objectName: "linksTab"
    contentWidth: width
    contentHeight: column.implicitHeight + Theme.spacing
    clip: true
    boundsBehavior: Flickable.StopAtBounds

    function _set(name, value) {
        if (JSON.stringify(tab[name]) !== JSON.stringify(value))
            tab[name] = value
    }

    function refresh() {
        const d = panel.detail
        const key = panel.keyOf(panel.assetRef)
        if ((d.gone || d.error !== undefined) && _shownKey === key)
            return
        _shownKey = d.loaded && !d.gone && d.error === undefined ? key : ""
        _set("uses", panel.rowsOf(d.uses).map(u => ({ref: String(u.ref || ""), role: String(u.role || ""),
                                                     state: String(u.state || "ok"),
                                                     resolved: String(u.resolved_ref || "")})))
        _set("usedBy", panel.rowsOf(d.usedBy).map(u => ({ref: String(u.ref || ""), kind: String(u.kind || "")})))
        _set("files", panel.rowsOf(d.files).map(f => ({path: String(f.path || ""), state: String(f.state || "")})))
    }

    // A file's state in words.
    function stateWords(state) {
        const words = {ok: "OK", not_fetched: "Not fetched", cloud_only: "Cloud only", human_edit: "Edited by hand",
                       needs_repair: "Needs repair", missing: "Missing"}
        return words[state] || panel.idWords(state, 40)
    }

    Component.onCompleted: refresh()

    Connections {
        target: tab.Window.window
        function onActiveFocusItemChanged() {
            Scroll.reveal(tab, column, tab.Window.window.activeFocusItem)
        }
    }

    Connections {
        target: tab.panel.detail
        function onUpdated() {
            tab.refresh()
        }
    }

    component Heading: Text {
        width: column.width
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        font.bold: true
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    component Empty: Text {
        width: column.width
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    // One linked asset: a link when `target` is set, else plain text; `mark` ("", "stale" or
    // "broken") shown as a word after it.
    component Entry: Column {
        id: entry

        property string words
        property string detail
        property string target
        property string mark
        // Where the asset is now, when it isn't the name as written, or "".
        property string now
        property string linkDescription: "Shows this asset in the Asset browser"

        readonly property Item link: target !== "" ? linkItem : null
        readonly property Item markText: markWords
        readonly property Item nowLine: nowWords

        width: column.width
        spacing: 0

        Row {
            width: entry.width
            spacing: Theme.spacing / 2

            InspectorLink {
                id: linkItem
                visible: entry.target !== ""
                width: Math.min(implicitWidth, entry.width - (markWords.visible ? markWords.width + parent.spacing : 0))
                text: entry.words
                Accessible.name: entry.words + (entry.now !== "" ? ", now " + entry.now : "")
                                 + (entry.detail !== "" ? ", " + entry.detail : "")
                                 + (markWords.visible ? ", " + markWords.text : "")
                Accessible.description: entry.linkDescription
                onClicked: tab.panel.showLinked(entry.target)
            }

            Text {
                visible: entry.target === ""
                width: Math.min(implicitWidth, entry.width - (markWords.visible ? markWords.width + parent.spacing : 0))
                text: entry.words
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontSize
                elide: Text.ElideRight
                Accessible.role: Accessible.StaticText
                Accessible.name: entry.words + (entry.detail !== "" ? ", " + entry.detail : "")
                                 + (markWords.visible ? ", " + markWords.text : "")
            }

            Text {
                id: markWords
                visible: entry.mark !== ""
                anchors.verticalCenter: parent.verticalCenter
                text: entry.mark === "broken" ? "Broken" : entry.mark === "stale" ? "Stale" : ""
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize - 1
                font.bold: true
                Accessible.ignored: true
            }
        }

        Text {
            id: nowWords
            visible: entry.now !== ""
            width: entry.width
            text: "Now: " + entry.now
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 2
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        Text {
            visible: entry.detail !== ""
            width: entry.width
            text: entry.detail
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 2
            elide: Text.ElideRight
            Accessible.ignored: true
        }
    }

    Column {
        id: column
        width: tab.width
        spacing: Theme.spacing / 2

        Heading {
            text: "Uses"
        }

        Empty {
            visible: tab.uses.length === 0
            text: "Uses no other asset."
        }

        Repeater {
            model: tab.uses

            Entry {
                required property var modelData
                // The asset as written, and where it resolves now ("" when it doesn't resolve to one).
                readonly property string written: tab.panel.useTarget(modelData.ref)
                readonly property string resolved: modelData.resolved !== ""
                                                   && tab.panel.workspacePrefix() !== ""
                                                   ? tab.panel.workspacePrefix() + modelData.resolved : ""
                objectName: "useEntry"
                words: tab.panel.shownText(modelData.ref, 300)
                detail: tab.panel.idWords(modelData.role, 60)
                mark: modelData.state === "ok" ? "" : modelData.state
                target: modelData.state === "broken" ? "" : resolved !== "" ? resolved : written
                now: resolved !== "" && resolved !== written ? tab.panel.shownText(modelData.resolved, 200) : ""
            }
        }

        Heading {
            text: "Used by"
        }

        Empty {
            visible: tab.usedBy.length === 0
            text: "No asset uses it."
        }

        Repeater {
            model: tab.usedBy

            Entry {
                required property var modelData
                objectName: "usedByEntry"
                words: tab.panel.shownText(modelData.ref, 300)
                detail: modelData.kind !== "" ? "As " + tab.panel.idWords(modelData.kind, 60) : ""
                target: tab.panel.usedByTarget(modelData.ref)
            }
        }

        Heading {
            text: "Files"
        }

        Empty {
            visible: tab.files.length === 0
            text: "No files recorded."
        }

        Repeater {
            model: tab.files

            Text {
                required property var modelData
                readonly property string valueText: text
                objectName: "fileEntry"
                width: column.width
                text: tab.panel.shownText(modelData.path, 300) + ": " + tab.stateWords(modelData.state)
                textFormat: Text.PlainText
                color: modelData.state === "ok" ? Theme.text : Theme.warning
                font.pixelSize: Theme.fontSize
                elide: Text.ElideMiddle
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
    }
}
