// One panel as a KDDockWidgets dock (APP-001): the dock's unique name is the panel's id, its
// title the panel's title, and its content the panel's QML (Panels.js), made with the panel's
// required properties `core` and `title`. Floating it moves the same content item into its own
// window, so the panel keeps its state (ARCH-116).
//
// Two more go only to a panel whose entry asks for them and that declares them, so a panel is
// never handed a property it doesn't have: `stateDir` (Panels.js `wantsStateDir`) and `shown`
// (`wantsShown`), both set before the panel's Component.onCompleted runs, and `shown` again when it
// turns true.
import QtQuick
import com.kdab.dockwidgets 2.0 as KDDW
import Lilith.UiKit
import "Panels.js" as Panels

KDDW.DockWidget {
    id: root

    // A Panels.js entry.
    required property var panel
    required property var core
    // The shell's state folder, for a panel that asks for it (Panels.js `wantsStateDir`).
    property string stateDir
    // False until the dock first opens, then true for good: plan 4c's panels start their reads then,
    // not at the shell's start (P4c-R18).
    property bool shown: false

    // The panel's own item, once loaded.
    readonly property Item content: loader.item
    // Whether the keyboard focus is in the panel.
    readonly property bool panelHasFocus: loader.activeFocus

    uniqueName: panel.id
    title: panel.title

    onIsOpenChanged: {
        if (isOpen)
            shown = true
    }
    onShownChanged: {
        if (loader.item && loader.takes(loader.item, "shown"))
            loader.item.shown = shown
    }

    // The item that holds this dock's tabs: two docks with the same one are tabs of one group. Null
    // while it is closed, when no one can say where it would come back.
    function tabHolder() {
        return loader.parent ? loader.parent.parent : null
    }

    // Gives the keyboard focus to the panel's first focusable item, else to the panel.
    function focusPanel() {
        if (!loader.item)
            return
        const first = loader.item.nextItemInFocusChain(true)
        if (first && first !== loader.item && isInside(first, loader.item))
            first.forceActiveFocus(Qt.ShortcutFocusReason)
        else
            loader.forceActiveFocus(Qt.ShortcutFocusReason)
    }

    function isInside(item, ancestor) {
        for (let p = item; p; p = p.parent) {
            if (p === ancestor)
                return true
        }
        return false
    }

    Loader {
        id: loader
        anchors.fill: parent
        focus: true

        // The panel item that has had its optional properties.
        property Item prepared: null

        // Whether `item` takes the optional property `name`: its entry asks and it declares it.
        function takes(item, name) {
            const asks = name === "stateDir" ? root.panel.wantsStateDir : name === "shown" ? root.panel.wantsShown : false
            return asks === true && name in item
        }

        // The Loader makes the panel its child before it sets the panel's initial properties and
        // completes it, so this runs first: a panel reads `stateDir` and `shown` in its
        // Component.onCompleted as it reads `core`. (Given as initial properties instead, one the
        // panel doesn't declare would be a warning.)
        onChildrenChanged: {
            const item = children.length > 0 ? children[0] : null
            if (!item || item === prepared)
                return
            prepared = item
            if (takes(item, "stateDir"))
                item.stateDir = root.stateDir
            if (takes(item, "shown"))
                item.shown = root.shown
        }

        Component.onCompleted: setSource(Panels.url(root.panel), {core: root.core, title: root.panel.title})
    }
}
