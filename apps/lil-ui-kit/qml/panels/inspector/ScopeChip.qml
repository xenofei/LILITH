// The scope chip (APP-145): what a marks or tags edit in the Inspector applies to, "Applies to N
// selected" (the grid: every selected item) or "Applies to the active item" (Loupe, Compare or
// Survey). Shown only while it has words. Not a control: role StaticText, named by its words.
import QtQuick
import Lilith.UiKit

Rectangle {
    id: chip

    property string text

    objectName: "scopeChip"
    visible: text !== ""
    implicitWidth: words.implicitWidth + 2 * Theme.spacing
    implicitHeight: words.implicitHeight + Theme.spacing / 2
    width: Math.min(implicitWidth, parent ? parent.width : implicitWidth)
    height: implicitHeight
    radius: height / 2
    color: Theme.surfaceRaised
    border.color: Theme.accent
    border.width: 1

    Accessible.role: Accessible.StaticText
    Accessible.name: text

    Text {
        id: words
        anchors.fill: parent
        anchors.leftMargin: Theme.spacing
        anchors.rightMargin: Theme.spacing
        text: chip.text
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize - 1
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
        Accessible.ignored: true
    }
}
