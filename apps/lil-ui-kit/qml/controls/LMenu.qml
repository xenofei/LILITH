// A menu of LMenuItems (APP-156): role PopupMenu (the template's), named `title` (the template's).
// The template's keys: Up and Down move, Enter, Return or Space triggers, Escape closes. Closing
// gives the keyboard focus back to the item that had it when the menu opened.
//
// As a context menu, give it the item it belongs to: a right click on `contextTarget` opens it at
// the pointer (Qt's T.ContextMenu, which the menu sets on the item), and the Menu key or Shift+F10
// while the item has the keyboard focus opens it below the item.
//     LMenu { contextTarget: tile; title: "Take"; LMenuItem { text: "Copy"; onTriggered: ... } }
// Or open it yourself with popup(item, x, y) (the template's).
//
// Its items are in a popup, with no ancestor holding a core: set `core` on the menu, and its
// `requiresCore` items ask that core (CoreGate.js).
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit

T.Menu {
    id: control

    property var core: null
    property Item contextTarget: null

    // The item that had the focus when the menu opened, and whether it showed the focus ring.
    property Item _returnTo: null
    property bool _returnVisual: false
    // The item whose right click opens it now.
    property Item _heldBy: null

    onContextTargetChanged: {
        if (_heldBy && _heldBy !== contextTarget && _heldBy.T.ContextMenu.menu === control)
            _heldBy.T.ContextMenu.menu = null
        _heldBy = contextTarget
        if (contextTarget)
            contextTarget.T.ContextMenu.menu = control
    }
    Connections {
        target: control.contextTarget ? control.contextTarget.Keys : null
        function onPressed(event) {
            const asked = event.key === Qt.Key_Menu
                          || (event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier)
            if (!asked || control.visible)
                return
            control.popup(control.contextTarget, 0, control.contextTarget.height)
            event.accepted = true
        }
    }

    onAboutToShow: {
        const window = parent ? parent.Window.window : null
        _returnTo = window ? window.activeFocusItem : null
        // A control focused by the mouse gets it back without the ring; anything else with it.
        _returnVisual = !!_returnTo && _returnTo.visualFocus !== false
    }
    // Back to that item, unless a triggered action sent the focus somewhere else.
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
                   || String(now).startsWith("QQuickPopupItem")) {
            back.forceActiveFocus(_returnVisual ? Qt.TabFocusReason : Qt.PopupFocusReason)
        }
    }

    // The popup's own item is what a screen reader names.
    Binding {
        target: control.contentItem && control.contentItem.parent ? control.contentItem.parent.Accessible : null
        property: "name"
        value: control.title
    }

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    margins: 0
    padding: Theme.spacing / 4
    overlap: Theme.spacing / 4
    font.pixelSize: Theme.fontSize
    font.family: Theme.fontFamily

    delegate: LMenuItem {}

    contentItem: ListView {
        // Where its items' requiresCore finds the core.
        readonly property var core: control.core
        implicitHeight: contentHeight
        model: control.contentModel
        interactive: Window.window
                     ? contentHeight + control.topPadding + control.bottomPadding > control.height
                     : false
        clip: true
        currentIndex: control.currentIndex
        boundsBehavior: Flickable.StopAtBounds
    }

    background: Rectangle {
        implicitWidth: 25 * Theme.spacing
        implicitHeight: 2 * Theme.fontSize
        color: Theme.surface
        radius: Theme.radius
        border.color: Theme.textMuted
        border.width: 1
    }
}
