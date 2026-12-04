// A tab bar inside a panel (APP-156): role PageTabList named `label`, one tab (role PageTab, its
// title as its name) per entry of `titles`. Each tab is in the tab chain; on a tab, Left and Right
// move to the previous or next tab and show it, Home and End to the first and the last, and Space,
// Enter or Return show the focused tab. `currentIndex` (the template's) is the tab shown; the panel
// shows that page itself. The tabs change it only through the template's own setter, so an owner's
// binding of `currentIndex` (`currentIndex: panel.page`) keeps following the owner after a change.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit

T.TabBar {
    id: control

    // The tabs' titles, in order: plain text.
    property var titles: []
    // What the tabs choose between, as a screen reader says it.
    property string label

    // Show the tab at `index` and give it the keyboard focus.
    function moveTo(index) {
        const i = Math.max(0, Math.min(count - 1, index))
        // The template's setter, not an assignment, which would replace an owner's binding.
        setCurrentIndex(i)
        const tab = itemAt(i)
        if (tab)
            tab.forceActiveFocus(Qt.TabFocusReason)
    }

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    spacing: Theme.spacing / 4
    font.pixelSize: Theme.fontSize
    font.family: Theme.fontFamily

    Accessible.role: Accessible.PageTabList
    Accessible.name: label

    Repeater {
        model: control.titles

        T.TabButton {
            id: tab
            required property var modelData
            required property int index

            text: modelData
            // Its own width: a tab bar otherwise gives every tab the same width, cutting long
            // titles.
            width: implicitWidth
            implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                                    implicitContentWidth + leftPadding + rightPadding)
            implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                                     implicitContentHeight + topPadding + bottomPadding)
            padding: Theme.spacing / 2
            horizontalPadding: Theme.spacing * 1.5
            focusPolicy: Qt.StrongFocus
            font: control.font

            Accessible.name: text

            Keys.onLeftPressed: control.moveTo(index - 1)
            Keys.onRightPressed: control.moveTo(index + 1)
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Home)
                    control.moveTo(0)
                else if (event.key === Qt.Key_End)
                    control.moveTo(control.count - 1)
                else
                    return
                event.accepted = true
            }
            Keys.onReturnPressed: tab.click()
            Keys.onEnterPressed: tab.click()

            contentItem: Text {
                text: tab.text
                textFormat: Text.PlainText
                font: tab.font
                color: tab.enabled && tab.checked ? Theme.text : Theme.textMuted
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                elide: Text.ElideRight
            }

            background: Rectangle {
                implicitHeight: 2 * Theme.fontSize + Theme.focusWidth
                radius: Theme.radius
                color: tab.down ? Theme.bg : tab.checked ? Theme.surfaceRaised : "transparent"
                opacity: tab.enabled ? 1 : 0.6
                border.color: Theme.focus
                border.width: tab.visualFocus ? Theme.focusWidth : 0

                // The shown tab's mark.
                Rectangle {
                    visible: tab.checked
                    anchors.bottom: parent.bottom
                    width: parent.width
                    height: Theme.focusWidth
                    color: Theme.accent
                }
            }
        }
    }

    contentItem: ListView {
        model: control.contentModel
        currentIndex: control.currentIndex
        spacing: control.spacing
        orientation: ListView.Horizontal
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.AutoFlickIfNeeded
        highlightMoveDuration: 0
        highlightRangeMode: ListView.ApplyRange
        preferredHighlightBegin: 5 * Theme.spacing
        preferredHighlightEnd: width - 5 * Theme.spacing
        // Tabs move with the arrows on the tab, not the list.
        keyNavigationEnabled: false
    }

    background: Item {}
}
