// A popover (APP-156): a panel of controls anchored below `anchorItem` (the button that opens it),
// kept inside the window: role Dialog (the popup's), named `title`. Opening puts the
// keyboard focus on its first control; Escape, or a press outside it and its anchor, closes it,
// and closing gives the focus back to the item that had it when it opened. A press on the anchor
// itself doesn't close it, so the anchor's own click can toggle it:
//     LButton { id: filters; text: "Filters"; onClicked: pop.opened ? pop.close() : pop.open() }
//     LPopover { id: pop; anchorItem: filters; title: "Filters"; core: root.core; LCheckBox { ... } }
// Its controls are in a popup, with no ancestor holding a core: set `core` on the popover, and its
// `requiresCore` controls ask that core (CoreGate.js).
import QtQuick
import QtQuick.Templates as T
import Lilith.Shim
import Lilith.UiKit
import "../core/PopupFocus.js" as PopupFocus

T.Popup {
    id: control

    required property Item anchorItem
    property string title
    property var core: null
    default property alias content: body.data

    // The item that had the focus when it opened (PopupFocus.js).
    property var _focus: null

    parent: anchorItem
    y: anchorItem ? anchorItem.height + Theme.spacing / 4 : 0
    margins: Theme.spacing
    padding: Theme.spacing
    focus: true
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent
    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    font.pixelSize: Theme.fontSize
    font.family: Theme.fontFamily

    onAboutToShow: _focus = PopupFocus.remember(anchorItem ? anchorItem.Window.window : null)
    onOpened: {
        const first = body.nextItemInFocusChain(true)
        if (first && group.holds(first))
            first.forceActiveFocus(Qt.TabFocusReason)
        else
            group.forceActiveFocus(Qt.PopupFocusReason)
    }
    // Back to that item, unless something in the popover sent the focus somewhere else.
    onAboutToHide: {
        PopupFocus.giveBack(_focus, group.parent)
        _focus = null
    }

    // A press in another of the app's windows (a floating dock) closes it, as one outside it here
    // does.
    Connections {
        target: DockLayout
        function onWindowPressed(window) {
            if (control.visible && control.anchorItem && window !== control.anchorItem.Window.window)
                control.close()
        }
    }

    // The popup's own item (role Dialog) is what a screen reader names.
    Binding {
        target: group.parent ? group.parent.Accessible : null
        property: "name"
        value: control.title
    }

    contentItem: FocusScope {
        id: group
        // Where its controls' requiresCore finds the core.
        readonly property var core: control.core

        function holds(item) {
            for (let p = item; p; p = p.parent) {
                if (p === group)
                    return true
            }
            return false
        }

        implicitWidth: body.childrenRect.width
        implicitHeight: body.childrenRect.height

        Item {
            id: body
            anchors.fill: parent
        }
    }

    background: Rectangle {
        color: Theme.surface
        radius: Theme.radius
        border.color: Theme.textMuted
        border.width: 1
    }
}
