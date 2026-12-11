.pragma library

// The Inspector's views for the keyboard (APP-156, Review Focus 2): a control that takes the
// keyboard inside a view's content comes into view (as SettingsPanel's `reveal` does), and Page Up,
// Page Down, Home and End scroll the view when the focused control doesn't use them, so text below
// the fold can be read without the mouse.

// Scrolls `flick` so that `item`, when it is inside `content` (the flickable's content), is in view.
function reveal(flick, content, item) {
    if (!flick || !item || item === flick)
        return
    let inside = false
    for (let p = item.parent; p && !inside; p = p.parent)
        inside = p === content
    if (!inside)
        return
    const top = item.mapToItem(flick.contentItem, 0, 0).y
    if (top < flick.contentY)
        flick.contentY = Math.max(0, top)
    else if (top + item.height > flick.contentY + flick.height)
        flick.contentY = Math.min(Math.max(0, flick.contentHeight - flick.height), top + item.height - flick.height)
}

// Page Up, Page Down, Home and End on `flick`; `event` accepted when it was one of them.
function key(flick, event) {
    if (!flick)
        return
    const bottom = Math.max(0, flick.contentHeight - flick.height)
    let y
    if (event.key === Qt.Key_PageUp)
        y = flick.contentY - flick.height
    else if (event.key === Qt.Key_PageDown)
        y = flick.contentY + flick.height
    else if (event.key === Qt.Key_Home)
        y = 0
    else if (event.key === Qt.Key_End)
        y = bottom
    else
        return
    flick.contentY = Math.max(0, Math.min(bottom, y))
    event.accepted = true
}
