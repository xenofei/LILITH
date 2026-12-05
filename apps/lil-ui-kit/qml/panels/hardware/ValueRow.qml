// A label and its value in one of the Hardware panel's cards: the label muted and cut short when
// there is no room, the value bold and right-aligned, both plain text.
import QtQuick
import Lilith.UiKit

Item {
    property string label
    property string value
    width: parent ? parent.width : 0
    height: valueText.implicitHeight

    Text {
        width: parent.width - valueText.implicitWidth - Theme.spacing
        text: parent.label
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize
        elide: Text.ElideRight
        textFormat: Text.PlainText
    }
    Text {
        id: valueText
        anchors.right: parent.right
        text: parent.value
        color: Theme.text
        font.pixelSize: Theme.fontSize
        font.bold: true
        textFormat: Text.PlainText
    }
}
