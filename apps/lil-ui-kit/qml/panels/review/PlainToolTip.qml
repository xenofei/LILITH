// A tooltip for untrusted text, in the review panel: the Basic style's tooltip reads its text as
// rich text when it looks like markup, so this one shows it as plain text in the kit's font,
// wrapped, at most 360 px wide and twelve lines high (a longer text is elided there; the whole text
// is its accessible description). Its box is the Asset browser's tooltip's (the theme's raised
// surface, a muted border), not the Basic style's light one. It takes no Esc: that key is the panel's
// (back from a large picture, out of the picture window), wherever the pointer rests.
import QtQuick
import QtQuick.Controls.Basic as QQC
import Lilith.UiKit

QQC.ToolTip {
    id: tip

    delay: 500
    closePolicy: QQC.Popup.NoAutoClose
    font.family: Theme.fontFamily
    font.pixelSize: Theme.fontSize
    contentWidth: Math.min(360, tipText.implicitWidth)
    contentItem: Text {
        id: tipText
        text: tip.text
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        maximumLineCount: 12
        elide: Text.ElideRight
        color: Theme.text
        font: tip.font
        Accessible.role: Accessible.ToolTip
        Accessible.name: tip.text
        Accessible.description: tip.text
    }
    background: Rectangle {
        color: Theme.surfaceRaised
        radius: Theme.radius
        border.width: 1
        border.color: Theme.textMuted
    }
}
