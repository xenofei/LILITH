// Scoped keys (APP-143, P4c-R16): a panel's ScopeKeys turns the keys of its scope into actions, only
// for the keys that reach it through the focus chain, so a key fires in the panel that has the focus
// and in no other; never while a text input has the focus, even one that forwards its keys to the
// panel; and a held Space gives one action and one release, its auto-repeats ignored. The bindings
// are the real map's (ShellState.shortcuts), with one canvas key added to show that other scopes'
// keys don't fire.
import QtQuick
import QtQuick.Templates as T
import QtTest
import Lilith.Core
import Lilith.UiKit

TestCase {
    id: tc
    name: "ScopeKeys"
    when: windowShown
    width: 200
    height: 100

    readonly property var bindings: JSON.parse(ShellState.shortcuts())
        .concat([{keys: "Q", action: "canvas.quick_mask", scope: "canvas"}])

    // Two panels side by side in a window of their own, which takes the keyboard. Panel A holds a
    // tile, a text field and a text area (both forwarding their keys to the panel, as a search field
    // that sends its arrows to a grid would) and a read-only text; panel B holds a tile.
    Component {
        id: page
        Window {
            id: win
            width: 640
            height: 300
            visible: true
            property alias a: a
            property alias b: b
            property alias tileA: tileA
            property alias tileB: tileB
            property alias field: field
            property alias area: area
            property alias readOnlyText: readOnlyText
            property alias button: button
            property alias combo: combo
            property int clicks: 0
            property var actionsA: []
            property var releasedA: []
            property var actionsB: []
            property var releasedB: []

            Row {
                ScopeKeys {
                    id: a
                    width: 320
                    height: 300
                    scope: "browser_review"
                    bindings: tc.bindings
                    onAction: name => win.actionsA = win.actionsA.concat([name])
                    onReleased: name => win.releasedA = win.releasedA.concat([name])

                    Column {
                        spacing: 4
                        Item {
                            id: tileA
                            width: 100
                            height: 40
                            activeFocusOnTab: true
                            Accessible.role: Accessible.ListItem
                            Accessible.name: "Tile A"
                        }
                        LTextField {
                            id: field
                            label: "Search"
                            Keys.forwardTo: [a]
                        }
                        T.TextArea {
                            id: area
                            width: 200
                            height: 60
                            Accessible.name: "Note"
                            Keys.forwardTo: [a]
                        }
                        TextEdit {
                            id: readOnlyText
                            readOnly: true
                            activeFocusOnPress: true
                            text: "Read only"
                        }
                        LButton {
                            id: button
                            text: "Apply"
                            onClicked: win.clicks += 1
                        }
                        LComboBox {
                            id: combo
                            label: "Sort"
                            model: ["alpha", "beta", "pear"]
                        }
                    }
                }

                ScopeKeys {
                    id: b
                    width: 320
                    height: 300
                    scope: "browser_review"
                    bindings: tc.bindings
                    onAction: name => win.actionsB = win.actionsB.concat([name])
                    onReleased: name => win.releasedB = win.releasedB.concat([name])

                    Item {
                        id: tileB
                        width: 100
                        height: 40
                        activeFocusOnTab: true
                        Accessible.role: Accessible.ListItem
                        Accessible.name: "Tile B"
                    }
                }
            }
        }
    }

    function makePage() {
        const win = createTemporaryObject(page, tc)
        verify(win, "the page")
        win.requestActivate()
        tryVerify(() => win.active, 5000, "the page is the active window")
        return win
    }

    function focusOn(item) {
        item.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => item.activeFocus, 2000, "the focus is in " + item)
    }

    function test_scope_key_fires_in_its_panel() { // spec: APP-143, APP-165
        const win = makePage()
        focusOn(win.tileA)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_0)
        keyClick(Qt.Key_5)
        keyClick(Qt.Key_6)
        keyClick(Qt.Key_9)
        keyClick(Qt.Key_G)
        keyClick(Qt.Key_B)
        keyClick(Qt.Key_A)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        // Another scope's key, a global key and a key the map doesn't have: none of the scope's.
        keyClick(Qt.Key_Q)
        keyClick(Qt.Key_7, Qt.ControlModifier)
        keyClick(Qt.Key_Z)
        const fired = ["flag.pick", "flag.pick_next", "flag.reject", "rate.0", "rate.5", "label.red", "label.blue",
                       "view.grid", "quick.toggle", "note.add", "notes.toggle_pins"]
        compare(win.actionsA, fired)
        compare(win.releasedA, fired, "each key's release")
        // A read-only text isn't a text input: the keys still reach the panel.
        focusOn(win.readOnlyText)
        keyClick(Qt.Key_U)
        compare(win.actionsA[win.actionsA.length - 1], "flag.clear", "U with a read-only text focused")
        compare(win.actionsB, [], "nothing in the other panel")
    }

    function test_no_key_while_a_text_field_has_focus() { // spec: APP-143
        const win = makePage()
        for (const input of [win.field, win.area]) {
            focusOn(input)
            keyClick(Qt.Key_P)
            keyClick(Qt.Key_Space)
            keyClick(Qt.Key_P, Qt.ShiftModifier)
            keyClick(Qt.Key_3)
            // QtTest types Shift+P as "p": the case is the harness's.
            compare(input.text.toLowerCase(), "p p3", "the keys are the text's: " + input)
            compare(win.actionsA, [], "no scope key fires while " + input + " has the focus")
            compare(win.releasedA, [], "nor a release")
        }
        // The panel's own keys come back with the focus.
        focusOn(win.tileA)
        keyClick(Qt.Key_P)
        compare(win.actionsA, ["flag.pick"])
    }

    function test_held_space_gives_one_action_and_one_release() { // spec: APP-143
        const win = makePage()
        focusOn(win.tileA)
        keyPress(Qt.Key_Space)
        compare(win.actionsA, ["view.quick_look"], "the press")
        // Held: the key repeats as presses marked auto-repeat (TestInput sends them as a held key does),
        // each with a release marked so too, which the harness has no way to send: it goes to the
        // handler itself.
        for (let i = 0; i < 3; ++i) {
            verify(win.a.keyReleased({key: Qt.Key_Space, modifiers: Qt.NoModifier, isAutoRepeat: true, accepted: false}),
                   "an auto-repeated release is the panel's")
            TestInput.keyRepeat(win, Qt.Key_Space)
        }
        compare(win.actionsA, ["view.quick_look"], "one action while held")
        compare(win.releasedA, [], "no release while held")
        keyRelease(Qt.Key_Space)
        compare(win.actionsA, ["view.quick_look"], "one action")
        compare(win.releasedA, ["view.quick_look"], "and one release")
        // Pressed again, it fires again.
        keyClick(Qt.Key_Space)
        compare(win.actionsA, ["view.quick_look", "view.quick_look"])
        compare(win.releasedA, ["view.quick_look", "view.quick_look"])
    }

    // A hold the panel can't see end, because the keyboard went elsewhere, ends there: one release,
    // and the key-up that follows is no one's. (The other way a hold ends, the window going inactive,
    // can't be driven here: the offscreen platform reports every window active, whatever is asked.)
    function test_a_hold_ends_when_the_focus_leaves() { // spec: APP-143
        const win = makePage()
        // The focus moves to another panel while Space is held.
        focusOn(win.tileA)
        keyPress(Qt.Key_Space)
        compare(win.actionsA, ["view.quick_look"])
        focusOn(win.tileB)
        compare(win.releasedA, ["view.quick_look"], "the hold ends as the focus leaves")
        keyRelease(Qt.Key_Space)
        compare(win.releasedA, ["view.quick_look"], "the key-up gives nothing more")
        compare(win.actionsB, [], "nor anything in the panel that has the focus")
        compare(win.releasedB, [])
        // A focus move within the panel keeps the hold.
        focusOn(win.tileA)
        keyPress(Qt.Key_Space)
        focusOn(win.readOnlyText)
        compare(win.releasedA, ["view.quick_look"], "still held inside the panel")
        keyRelease(Qt.Key_Space)
        compare(win.releasedA, ["view.quick_look", "view.quick_look"], "released by its key-up")
    }

    // A focused button keeps Space, its own key (it clicks once, no quick look); the scope's other keys
    // still reach the panel through it.
    function test_a_focused_button_keeps_space() { // spec: APP-143
        const win = makePage()
        focusOn(win.button)
        keyClick(Qt.Key_Space)
        compare(win.clicks, 1, "Space clicks the button once")
        compare(win.actionsA, [], "and gives no quick look")
        keyClick(Qt.Key_P)
        compare(win.actionsA, ["flag.pick"], "P still fires through the button")
        compare(win.clicks, 1)
    }

    // A focused combo box keeps the letters it searches by: none of the scope's keys fires, and the
    // combo box still chooses by them.
    function test_a_focused_combo_box_keeps_its_keys() { // spec: APP-143
        const win = makePage()
        focusOn(win.combo)
        compare(win.combo.currentText, "alpha")
        keyClick(Qt.Key_P)
        compare(win.combo.currentText, "pear", "P chooses the entry that starts with p")
        keyClick(Qt.Key_B)
        compare(win.combo.currentText, "beta", "B the one with b")
        compare(win.actionsA, [], "no scope key fires while the combo box has the focus")
        compare(win.releasedA, [], "nor a release")
        // The panel's own keys come back with the focus.
        focusOn(win.tileA)
        keyClick(Qt.Key_P)
        compare(win.actionsA, ["flag.pick"])
    }

    // A panel whose root is a ScopeKeys takes the focus its Loader is given (as DockedPanel's
    // focusPanel() gives it): with nothing focusable inside, the ScopeKeys holds it and its keys still
    // fire; an item inside with `focus: true` still gets it, and the keys come up from there.
    Component {
        id: loaderPage
        Window {
            id: lwin
            width: 320
            height: 200
            visible: true
            property alias loader: loader
            property var actions: []
            property bool innerTakesFocus: false
            Loader {
                id: loader
                anchors.fill: parent
                focus: true
                sourceComponent: lwin.innerTakesFocus ? withInner : bare
            }
            Component {
                id: bare
                ScopeKeys {
                    scope: "browser_review"
                    bindings: tc.bindings
                    onAction: name => lwin.actions = lwin.actions.concat([name])
                }
            }
            Component {
                id: withInner
                ScopeKeys {
                    scope: "browser_review"
                    bindings: tc.bindings
                    onAction: name => lwin.actions = lwin.actions.concat([name])
                    Item {
                        objectName: "inner"
                        width: 40
                        height: 40
                        focus: true
                    }
                }
            }
        }
    }

    function test_a_scope_keys_root_takes_its_loaders_focus() { // spec: APP-143
        for (const innerTakesFocus of [false, true]) {
            const win = createTemporaryObject(loaderPage, tc, {innerTakesFocus: innerTakesFocus})
            verify(win, "the page")
            win.requestActivate()
            tryVerify(() => win.active, 5000, "the page is the active window")
            win.loader.forceActiveFocus(Qt.ShortcutFocusReason)
            tryVerify(() => win.loader.activeFocus, 2000, "the Loader has the focus")
            if (innerTakesFocus)
                compare(win.activeFocusItem.objectName, "inner", "the item with focus: true holds it")
            else
                compare(win.activeFocusItem, win.loader.item, "the ScopeKeys holds it")
            keyClick(Qt.Key_P)
            compare(win.actions, ["flag.pick"], "P fires in the loaded panel")
            win.destroy()
        }
    }

    function test_no_key_reaches_another_panel() { // spec: APP-143
        const win = makePage()
        focusOn(win.tileA)
        keyClick(Qt.Key_P)
        keyClick(Qt.Key_Space)
        compare(win.actionsA, ["flag.pick", "view.quick_look"])
        compare(win.actionsB, [], "panel B hears nothing of panel A's keys")
        focusOn(win.tileB)
        keyClick(Qt.Key_X)
        compare(win.actionsB, ["flag.reject"], "panel B's own key")
        compare(win.releasedB, ["flag.reject"])
        compare(win.actionsA, ["flag.pick", "view.quick_look"], "panel A hears nothing of panel B's")
    }
}
