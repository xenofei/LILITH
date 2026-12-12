// A link in the Inspector (APP-145, APP-148, APP-156): a filter link that sets the Asset browser's
// filter, or a link that shows another asset. Role Link, in the tab chain; Space, Enter, Return or
// a click activate it (`clicked()`, the chip's). Its words are plain text, elided to its width: the
// owner passes them through Core.shownText first and sets the accessible name and description.
import QtQuick
import Lilith.UiKit

LChip {
    id: link

    removable: false
    leftPadding: Theme.spacing / 4
    rightPadding: Theme.spacing / 4
    font.pixelSize: Theme.fontSize

    Accessible.role: Accessible.Link
    Accessible.description: ""

    contentItem: Text {
        text: link.text
        textFormat: Text.PlainText
        font.pixelSize: link.font.pixelSize
        font.family: link.font.family
        font.underline: true
        color: link.enabled ? Theme.accent : Theme.textMuted
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    background: Rectangle {
        implicitHeight: Theme.fontSize + Theme.spacing
        radius: Theme.radius
        color: link.down ? Theme.surfaceRaised : "transparent"
        border.color: Theme.focus
        border.width: link.visualFocus ? Theme.focusWidth : 0
    }
}
