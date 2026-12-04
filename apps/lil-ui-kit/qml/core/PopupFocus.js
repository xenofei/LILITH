// Where LMenu and LPopover put the keyboard focus when they close (APP-156): back on the item that
// had it when they opened, with the focus ring when the keyboard had put it there, unless something
// done in the popup sent the focus elsewhere.
//
//   onAboutToShow: _focus = PopupFocus.remember(Window.window)
//   onAboutToHide: PopupFocus.giveBack(_focus, contentItem.parent)
//
// It works around Qt 6.12's own restore at the end of a popup's exit: that gives the focus back with
// Qt.PopupFocusReason, so a control the keyboard had focused (`visualFocus`, set only for a keyboard
// reason) comes back without its ring. Giving it back first, as the popup starts to hide, with the
// reason it had, leaves that restore nothing to change, and the item doesn't lose the focus on the
// way: a text field gets no editingFinished from the round trip.
.pragma library

// When the popup is about to show: the window's focus item and whether it showed the ring.
function remember(window) {
    const item = window ? window.activeFocusItem : null
    return {window: window, item: item, visual: !!item && item.visualFocus !== false}
}

// When the popup is about to hide. `popupItem` is the popup's own item, which held the focus while
// it was open.
function giveBack(saved, popupItem) {
    const back = saved ? saved.item : null
    if (!back || !back.visible || !back.enabled)
        return
    const window = saved.window
    const now = window.activeFocusItem
    // An action in the popup gave the focus to another item: it keeps it.
    if (now && now !== window.contentItem && !holds(popupItem, now))
        return
    back.forceActiveFocus(saved.visual ? Qt.TabFocusReason : Qt.PopupFocusReason)
}

function holds(container, item) {
    for (let p = item; p; p = p.parent) {
        if (p === container)
            return true
    }
    return false
}
