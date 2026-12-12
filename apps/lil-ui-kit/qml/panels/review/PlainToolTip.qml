// A tooltip for untrusted text, in the review panel: the Basic style's tooltip reads its text as
// rich text when it looks like markup, so this one shows it as plain text, wrapped, at most 360 px
// wide (as the Asset browser's tile tooltip).
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.UiKit

QQC.ToolTip {
    id: tip

    delay: 500
    contentWidth: Math.min(360, tipText.implicitWidth)
    contentItem: Text {
        id: tipText
        text: tip.text
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        color: Theme.text
        font.pixelSize: Theme.fontSize
    }
}
