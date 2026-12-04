// A panel's scoped keys (APP-143, P4c-R16): the bindings of one scope of the shortcut map, turned
// into actions for the keys that reach this item. A panel makes it its root, or puts its content in
// it, so a key comes here only through the focus chain: from a focused item inside it that didn't
// take the key, or one that forwards its keys here (Keys.forwardTo). The shell makes only the global
// keys application shortcuts, so a scope's key never fires in another panel. As the panel's root it
// takes the focus its Loader is given: it is a FocusScope with `focus: true`, so an item inside with
// `focus: true` still gets that focus, and with none the ScopeKeys holds it and its keys still fire.
// Where it wraps content beside other items, its `focus: true` competes with theirs in the enclosing
// focus scope (the one set last wins): set `focus: false` on it if another item should take the
// panel's first focus.
//
//   scope           the scope it takes, as the map names it: "browser_review"
//   bindings        the map, [{keys, action, scope}]: ShellState.shortcuts() parsed, or the shell's
//                   `bindings`. Keys it can't read (anything but one character or Space, with Ctrl,
//                   Shift, Alt or Meta) are left out.
//   action(name)    a key of the scope was pressed
//   released(name)  that key was released, as a held Space's quick look ends; or the hold ended
//                   because the keyboard left: the active focus went outside this item, or the
//                   window stopped being the active one. Then the key-up that follows gives nothing
//                   more, so a panel needs no focus handling of its own to end a hold.
//
// A key held down gives one action and one release: its auto-repeated presses and releases are
// taken and ignored. While a text input or a combo box has the focus (a focused TextInput or
// TextEdit that isn't read-only: an LTextField, a TextArea; or any ComboBox: an LComboBox, which
// chooses by the letter typed without taking the key) no key of the scope fires, even one the
// input forwards here, and the key isn't taken: a "p" or a space typed into a field stays text, and
// a "p" in a combo box chooses its entry. keyPressed and keyReleased are the handlers, each true
// when it took the event.
import QtQuick
import QtQuick.Templates as T

FocusScope {
    id: root
    focus: true

    property string scope
    property var bindings: []

    signal action(string name)
    signal released(string name)

    // The scope's keys, read once per change of the map: [{key, modifiers, action}].
    readonly property var _keys: (bindings || []).filter(b => b.scope === scope)
        .map(b => Object.assign({action: b.action}, parseKeys(b.keys)))
        .filter(k => k.key !== undefined)
    // The actions whose key is down: action -> its key.
    property var _down: ({})

    readonly property int _modifierMask: Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier

    Keys.onPressed: event => keyPressed(event)
    Keys.onReleased: event => keyReleased(event)
    Window.onActiveFocusItemChanged: endHoldsIfLeft()
    Window.onActiveChanged: endHoldsIfLeft()

    // Whether the keyboard is still here: the window is active and its focus item is this or inside it.
    function hasKeyboard() {
        if (!Window.active)
            return false
        for (let item = Window.activeFocusItem; item; item = item.parent) {
            if (item === root)
                return true
        }
        return false
    }

    // Ends every hold, with one release each, when the keyboard has left.
    function endHoldsIfLeft() {
        const names = Object.keys(_down)
        if (names.length === 0 || hasKeyboard())
            return
        _down = {}
        for (const name of names)
            released(name)
    }

    // Qt's portable text, such as "Shift+P" or "Space", as {key, modifiers}; `key` undefined when it
    // can't be read. A single character's key code is the character upper-cased (Qt.Key_P is "P").
    function parseKeys(keys) {
        const parts = String(keys).split("+")
        const keyText = parts.pop()
        const named = {ctrl: Qt.ControlModifier, shift: Qt.ShiftModifier, alt: Qt.AltModifier, meta: Qt.MetaModifier}
        let modifiers = Qt.NoModifier
        for (const part of parts) {
            const modifier = named[part.toLowerCase()]
            if (modifier === undefined)
                return {}
            modifiers |= modifier
        }
        if (keyText.length === 1)
            return {key: keyText.toUpperCase().charCodeAt(0), modifiers: modifiers}
        if (keyText.toLowerCase() === "space")
            return {key: Qt.Key_Space, modifiers: modifiers}
        return {}
    }

    // Whether the focused item keeps the keys for itself: a text input that isn't read-only, or a
    // combo box.
    function focusKeepsKeys() {
        const item = Window.activeFocusItem
        return !!item && ((item instanceof TextInput || item instanceof TextEdit) && !item.readOnly
                          || item instanceof T.ComboBox)
    }

    function keyPressed(event) {
        if (focusKeepsKeys())
            return false
        const modifiers = event.modifiers & _modifierMask
        const bound = _keys.find(k => k.key === event.key && k.modifiers === modifiers)
        if (!bound)
            return false
        event.accepted = true
        if (event.isAutoRepeat)
            return true
        _down[bound.action] = bound.key
        action(bound.action)
        return true
    }

    // The release of a key pressed here, whatever modifiers are still held.
    function keyReleased(event) {
        const names = Object.keys(_down).filter(name => _down[name] === event.key)
        if (names.length === 0)
            return false
        event.accepted = true
        if (event.isAutoRepeat)
            return true
        for (const name of names) {
            delete _down[name]
            released(name)
        }
        return true
    }
}
