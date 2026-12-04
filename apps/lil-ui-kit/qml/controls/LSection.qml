// A collapsible section (APP-156): a header (role Button, `title` as its name, expandable) over
// its content. The header is in the tab chain; Enter, Return, Space or a click folds or unfolds
// the section (`expanded`). Children go into its content, below the header, shown while it is
// expanded.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit

Item {
    id: root

    property string title
    property bool expanded: true
    readonly property alias header: header
    default property alias content: body.data

    implicitWidth: Math.max(header.implicitWidth, body.childrenRect.width)
    implicitHeight: header.implicitHeight + (expanded ? body.childrenRect.height + Theme.spacing / 2 : 0)

    T.AbstractButton {
        id: header
        width: parent.width
        implicitWidth: implicitContentWidth + leftPadding + rightPadding
        implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding,
                                 2 * Theme.fontSize + Theme.focusWidth)
        padding: Theme.spacing / 2
        text: root.title
        focusPolicy: Qt.StrongFocus
        font.pixelSize: Theme.fontSize
        font.family: Theme.fontFamily
        font.bold: true

        Accessible.role: Accessible.Button
        Accessible.name: text
        Accessible.expandable: true
        Accessible.expanded: root.expanded

        onClicked: root.expanded = !root.expanded
        Keys.onReturnPressed: header.click()
        Keys.onEnterPressed: header.click()

        contentItem: Item {
            implicitWidth: chevron.width + Theme.spacing / 2 + heading.implicitWidth
            implicitHeight: Math.max(chevron.implicitHeight, heading.implicitHeight)

            Text {
                id: chevron
                width: Theme.fontSize
                anchors.verticalCenter: parent.verticalCenter
                text: root.expanded ? "▾" : "▸"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
            }

            Text {
                id: heading
                x: chevron.width + Theme.spacing / 2
                width: parent.width - x
                anchors.verticalCenter: parent.verticalCenter
                text: header.text
                textFormat: Text.PlainText
                font: header.font
                color: Theme.text
                elide: Text.ElideRight
            }
        }

        background: Rectangle {
            radius: Theme.radius
            color: header.down ? Theme.bg : header.hovered ? Theme.surfaceRaised : "transparent"
            border.color: Theme.focus
            border.width: header.visualFocus ? Theme.focusWidth : 0
        }
    }

    Item {
        id: body
        y: header.height + Theme.spacing / 2
        width: parent.width
        height: childrenRect.height
        visible: root.expanded
    }
}
