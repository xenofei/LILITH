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
import Lilith.UiKit

T.Popup {
    id: control

    property Item anchorItem: null
    property string title
    property var core: null
    default property alias content: body.data

    // The item that had the focus when it opened, and whether it showed the focus ring.
    property Item _returnTo: null
    property bool _returnVisual: false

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

    onAboutToShow: {
        const window = anchorItem ? anchorItem.Window.window : null
        _returnTo = window ? window.activeFocusItem : null
        // A control focused by the mouse gets it back without the ring; anything else with it.
        _returnVisual = !!_returnTo && _returnTo.visualFocus !== false
    }
    onOpened: {
        const first = body.nextItemInFocusChain(true)
        if (first && group.holds(first))
            first.forceActiveFocus(Qt.TabFocusReason)
        else
            group.forceActiveFocus(Qt.PopupFocusReason)
    }
    // Back to that item, unless something in the popover sent the focus somewhere else.
    onClosed: {
        const back = _returnTo
        _returnTo = null
        if (!back || !back.visible)
            return
        const window = back.Window.window
        const now = window ? window.activeFocusItem : null
        if (now === back) {
            // Qt gave it back already, without the ring the keyboard had left on it.
            if (_returnVisual && back.visualFocus === false) {
                back.focus = false
                back.forceActiveFocus(Qt.TabFocusReason)
            }
        } else if (!now || now === window.contentItem || String(now).startsWith("QQuickRootItem")
                   || String(now).startsWith("QQuickPopupItem") || group.holds(now)) {
            back.forceActiveFocus(_returnVisual ? Qt.TabFocusReason : Qt.PopupFocusReason)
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
