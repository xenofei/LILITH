// One field of the Inspector at regular density (OD-16): its label above its value. The value is a
// link when `linkArg` is set (a filter link, P4c-R36: `linkActivated()` asks the owner to act on
// it), else plain text. `valueText` is shown as given: the owner passes workspace text through
// Core.shownText first. Both are elided to the field's width; the accessible name holds the whole
// (cut) text. `detail`, when set, is a quieter plain line under the value (who and when, say).
import QtQuick
import Lilith.UiKit

Column {
    id: field

    // What a test or the owner finds it by.
    property string key
    property string label
    property string valueText
    // Set when the value is a link: what it acts on (for a filter link, {field, value}).
    property var linkArg: null
    // What the link does, as a screen reader says it.
    property string linkDescription
    // A quieter line under the value, or "".
    property string detail

    // The link, or null when the value is plain text; the plain text, or null when it is a link.
    readonly property Item link: linkArg ? linkItem : null
    readonly property Item valueItem: linkArg ? null : plain
    readonly property Item detailItem: detailLine

    signal linkActivated()

    objectName: "fieldRow"
    spacing: 0

    Text {
        width: field.width
        text: field.label
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize - 2
        elide: Text.ElideRight
        Accessible.ignored: true
    }

    InspectorLink {
        id: linkItem
        visible: !!field.linkArg
        width: Math.min(implicitWidth, field.width)
        text: field.valueText
        Accessible.name: field.label + ": " + field.valueText
        Accessible.description: field.linkDescription
        onClicked: field.linkActivated()
    }

    Text {
        id: plain
        visible: !field.linkArg
        width: field.width
        text: field.valueText
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        elide: Text.ElideRight
        Accessible.role: Accessible.StaticText
        Accessible.name: field.label + ": " + field.valueText
    }

    Text {
        id: detailLine
        visible: field.detail !== ""
        width: field.width
        text: field.detail
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize - 2
        elide: Text.ElideRight
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
}
