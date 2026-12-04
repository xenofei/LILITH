// A collapsible section (APP-156): a header (role Button, `title` as its name, expandable) over
// its content. The header is in the tab chain; Enter, Return, Space or a click folds or unfolds
// the section (`expanded`). Children go into its content, below the header, shown while it is
// expanded. A fold or unfold goes through a template's own toggle() (C++), so an owner's binding
// (`expanded: panel.showSeed`) keeps following the owner after one; to keep a change, the owner
// writes it in `onExpandedChanged`.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit

Item {
    id: root

    property string title
    property alias expanded: foldState.checked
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

        onClicked: foldState.toggle()
        Keys.onReturnPressed: header.click()
        Keys.onEnterPressed: header.click()

        contentItem: Item {
            implicitWidth: chevron.width + Theme.spacing / 2 + heading.implicitWidth
            implicitHeight: Math.max(chevron.implicitHeight, heading.implicitHeight)

            // Glyphs the bundled Inter holds, drawn small.
            Text {
                id: chevron
                width: Theme.fontSize
                anchors.verticalCenter: parent.verticalCenter
                horizontalAlignment: Text.AlignHCenter
                text: root.expanded ? "▼" : "▶"
                textFormat: Text.PlainText
                color: Theme.textMuted
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontSize - Theme.spacing / 2
            }

            Text {
                id: heading
                x: chevron.width + Theme.spacing / 2
                width: parent.width - x
                anchors.verticalCenter: parent.verticalCenter
                text: header.text
                textFormat: Text.PlainText
                font: header.font
                color: header.enabled ? Theme.text : Theme.textMuted
                elide: Text.ElideRight
            }
        }

        background: Rectangle {
            radius: Theme.radius
            color: header.down ? Theme.bg : header.hovered ? Theme.surfaceRaised : "transparent"
            opacity: header.enabled ? 1 : 0.6
            border.color: Theme.focus
            border.width: header.visualFocus ? Theme.focusWidth : 0
        }
    }

    // Holds `expanded`: a checkable template whose toggle() writes it from C++, where an assignment
    // from script would replace an owner's binding. Not the header itself, so that the header (an
    // expandable button) carries no checked state that assistive tools could read; hidden, and out
    // of the accessibility tree.
    T.AbstractButton {
        id: foldState
        visible: false
        checkable: true
        checked: true
        focusPolicy: Qt.NoFocus
        Accessible.ignored: true
    }

    Item {
        id: body
        y: header.height + Theme.spacing / 2
        width: parent.width
        height: childrenRect.height
        visible: root.expanded
    }
}
