// The Inspector's view of an Inbox item (APP-145, CORE-179, ARCH-060; P4c-R29): the item as the
// Asset browser listed it (its row in Selection.rows), never read again and with no AssetDetail:
// its picture, name, size, when it was found, its state, and the metadata read from the file, all
// plain text under a visible "untrusted" label, never a link. No marks, versions, notes, links or
// tab row: an Inbox item is not an asset yet.
//
// Keep goes through the Asset browser's flow (`keepInboxItem`, Task 17); Dismiss sends
// `inbox.dismiss` for this one item, and a failure shows the core's words until the next try. An
// answer that names the item in `dismissed` says it was dismissed and turns Keep and Dismiss off
// (the row is the browser's snapshot until it writes the selection again); one that doesn't says
// nothing was dismissed, and the buttons stay on. The panel's line about edits not sent (the
// connection lost or the workspace changed) shows here too.
//
// The keyboard (APP-156): a control that takes it comes into view, and Page Up, Page Down, Home and
// End scroll the view when the focused control doesn't use them (InspectorScroll), so the metadata
// below the fold can be read.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "InspectorScroll.js" as Scroll

FocusScope {
    id: view

    required property var panel

    // The row shown, or null.
    readonly property var row: panel.inboxRow
    readonly property string importId: row ? String(row.ref || "") : ""
    // The metadata as [{key, label, text}], known keys first.
    readonly property var metadata: {
        const out = []
        if (!row || typeof row.metadata !== "string" || row.metadata === "")
            return out
        let parsed = null
        try {
            parsed = JSON.parse(row.metadata)
        } catch (e) {
            return [{key: "metadata", label: "Metadata", text: "The metadata couldn't be read."}]
        }
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed))
            return out
        const known = ["prompt", "negative", "model", "seed"]
        const names = {prompt: "Prompt", negative: "Negative prompt", model: "Model", seed: "Seed"}
        const keys = Object.keys(parsed).filter(k => k !== "untrusted")
        const order = known.filter(k => keys.indexOf(k) >= 0).concat(keys.filter(k => known.indexOf(k) < 0).sort())
        for (const k of order) {
            const v = parsed[k]
            const text = v !== null && typeof v === "object" ? JSON.stringify(v) : v
            out.push({key: k, label: names[k] || sentenceCase(k), text: panel.shownText(text, 2000)})
        }
        return out
    }
    property string error
    property bool busy
    // This item was dismissed (the core's answer named it), and what the last answer said, or "".
    property bool dismissed
    property string note

    objectName: "inboxItemView"
    focus: true

    onImportIdChanged: {
        error = ""
        busy = false
        dismissed = false
        note = ""
    }

    // A metadata key in sentence case: underscores as spaces, the first letter upper-case
    // ("color_space" reads "Color space"); a key with no letters (no upper and lower case) as it is.
    function sentenceCase(key) {
        const k = String(key)
        if (k.toLowerCase() === k.toUpperCase())
            return panel.shownText(k, 60)
        const words = k.replace(/_/g, " ").trim()
        return panel.shownText(words.charAt(0).toUpperCase() + words.slice(1), 60)
    }

    function stateWords(state) {
        const words = {new: "New", kept: "Kept", dismissed: "Dismissed"}
        return words[state] || panel.idWords(state, 40)
    }

    function dismiss() {
        if (importId === "" || busy)
            return
        busy = true
        error = ""
        note = ""
        const id = importId
        CoreCall.call(panel.core, "inbox.dismiss", {import_ids: [id]}, {
            owner: view,
            ok: result => {
                if (view.importId !== id)
                    return
                view.busy = false
                const s = result ? result.structured : null
                const ids = s && s.dismissed ? Array.from(s.dismissed) : []
                if (ids.indexOf(id) >= 0) {
                    view.dismissed = true
                    view.note = "It was dismissed."
                } else {
                    view.note = "Nothing was dismissed."
                }
            },
            error: e => {
                if (view.importId !== id)
                    return
                view.busy = false
                view.error = "Couldn't dismiss it: " + view.panel.shownText(e && e.message ? e.message : "no reason given", 300)
            }
        })
    }

    Keys.onPressed: event => Scroll.key(scroll, event)

    Connections {
        target: view.Window.window
        function onActiveFocusItemChanged() {
            Scroll.reveal(scroll, column, view.Window.window.activeFocusItem)
        }
    }

    Flickable {
        id: scroll
        objectName: "inboxScroll"
        anchors.fill: parent
        anchors.margins: Theme.spacing
        contentWidth: width
        contentHeight: column.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        Column {
            id: column
            width: parent.width
            spacing: Theme.spacing / 2

            Row {
                width: column.width
                spacing: Theme.spacing

                Item {
                    width: 72
                    height: 72

                    ThumbImage {
                        objectName: "inboxPreview"
                        visible: view.row !== null && view.row.display_path !== ""
                        anchors.fill: parent
                        path: view.row ? view.row.display_path : ""
                        tier: 96
                    }

                    Rectangle {
                        visible: !view.row || view.row.display_path === ""
                        anchors.fill: parent
                        radius: Theme.radius
                        color: Theme.surfaceRaised

                        KindIcon {
                            anchors.centerIn: parent
                            kind: view.row && view.row.media_kind ? view.row.media_kind : "other"
                            size: 36
                        }
                    }
                }

                Column {
                    width: column.width - 72 - parent.spacing
                    spacing: 2

                    Text {
                        objectName: "inboxName"
                        width: parent.width
                        text: view.row ? view.panel.shownText(view.row.name, 300) : ""
                        textFormat: Text.PlainText
                        color: Theme.text
                        font.pixelSize: Theme.fontSize + 3
                        font.bold: true
                        elide: Text.ElideRight
                        Accessible.role: Accessible.Heading
                        Accessible.name: text
                    }

                    Text {
                        width: parent.width
                        text: "In the Inbox"
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        font.pixelSize: Theme.fontSize - 1
                        Accessible.role: Accessible.StaticText
                        Accessible.name: text
                    }
                }
            }

            Text {
                objectName: "editError"
                visible: text !== ""
                width: column.width
                text: view.panel.editError
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            InspectorField {
                objectName: "inboxSize"
                key: "size"
                width: column.width
                label: "Size"
                valueText: view.row ? view.panel.sizeText(Number(view.row.size) || 0) : ""
            }

            InspectorField {
                objectName: "inboxDetected"
                key: "detected"
                width: column.width
                label: "Detected"
                valueText: view.row ? view.panel.when(view.row.detected_utc) : ""
            }

            InspectorField {
                objectName: "inboxState"
                key: "state"
                width: column.width
                label: "State"
                valueText: !view.row ? ""
                         : view.row.refused ? "Refused: " + view.panel.idWords(view.row.refused, 60)
                         : view.stateWords(view.row.inbox_state)
            }

            Text {
                objectName: "untrustedLabel"
                width: column.width
                text: "Untrusted: read from the file, as it was written"
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize - 1
                font.bold: true
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                visible: view.metadata.length === 0
                width: column.width
                text: "No metadata."
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Repeater {
                model: view.metadata

                InspectorField {
                    required property var modelData
                    objectName: "metadataEntry"
                    width: column.width
                    key: modelData.key
                    label: modelData.label
                    valueText: modelData.text
                }
            }

            Row {
                spacing: Theme.spacing

                LButton {
                    objectName: "keepButton"
                    text: "Keep"
                    requiresCore: true
                    enabled: !!view.row && view.row.inbox_state === "new" && !view.row.refused && !view.dismissed
                    Accessible.description: "Adds it to a project, in the Asset browser"
                    onClicked: view.panel.keepInbox(view.importId)
                }

                LButton {
                    objectName: "dismissButton"
                    text: "Dismiss"
                    requiresCore: true
                    enabled: !!view.row && view.row.inbox_state === "new" && !view.busy && !view.dismissed
                    Accessible.description: "Takes it out of the Inbox"
                    onClicked: view.dismiss()
                }
            }

            Text {
                objectName: "inboxNote"
                visible: text !== ""
                width: column.width
                text: view.note
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                objectName: "inboxError"
                visible: text !== ""
                width: column.width
                text: view.error
                textFormat: Text.PlainText
                color: Theme.warning
                font.pixelSize: Theme.fontSize
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }
    }
}
