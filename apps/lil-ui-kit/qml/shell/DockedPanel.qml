// One panel as a KDDockWidgets dock (APP-001): the dock's unique name is the panel's id, its
// title the panel's title, and its content the panel's QML (Panels.js), made with the panel's
// required properties `core` and `title`. Floating it moves the same content item into its own
// window, so the panel keeps its state (ARCH-116).
//
// Two more go only to a panel whose entry asks for them and that declares them, so a panel is
// never handed a property it doesn't have: `stateDir` (Panels.js `wantsStateDir`) and `shown`
// (`wantsShown`), both set before the panel's Component.onCompleted runs, and `shown` again when it
// turns true. The early values ride on QQmlIncubator::setInitialState: QQuickLoader sets the parent
// item inside it, so the Loader's onChildrenChanged below runs there. A panel must declare `stateDir`
// and `shown` (and `selection`) with a literal default or none, never a binding: a binding default is
// evaluated after that hook and overwrites the value. Never `required` either: the hook's assignment
// doesn't count as initialising a required property, so the panel fails to load. (`selection` is set
// by ShellWindow.createDock, after the panel's Component.onCompleted, unlike these two.)
//
// `shown` is false until the panel is first on the screen, then true for good (P4c-R18): its content
// visible (Item.visible, which is false for a tab behind another and for a closed dock) with a size,
// in a window that shows and isn't minimised, for 50 ms, so a tab the layout passes through on its
// way to its place doesn't count. A tab open behind Home at the shell's start isn't shown, nor a
// panel in a window that starts minimised until the window is restored.
import QtQuick
import com.kdab.dockwidgets 2.0 as KDDW
import Lilith.UiKit
import "Panels.js" as Panels

KDDW.DockWidget {
    id: root

    // A Panels.js entry.
    required property var panel
    required property var core
    // The shell's state folder, for a panel that asks for it (Panels.js `wantsStateDir`): the
    // shared panels' folder for one Panels.js marks `sharedState`, else the app's.
    property string stateDir
    // False until the panel is first on the screen, then true for good: plan 4c's panels start their
    // reads then, not at the shell's start (P4c-R18).
    property bool shown: false

    // The panel's own item, once loaded. (The loader is gone first as the dock is deleted.)
    readonly property Item content: loader ? loader.item : null
    // Whether the keyboard focus is in the panel, or in the picture window while that
    // shows the panel's picture (a panel that has one has it as `pictureWindow`, a PictureSource).
    readonly property bool panelHasFocus: loader ? loader.activeFocus || _pictureHasFocus : false
    readonly property bool _pictureHasFocus: {
        const shows = content && "pictureWindow" in content ? content.pictureWindow.window : null
        return !!shows && shows.activeFocusItem !== null
    }

    uniqueName: panel.id
    title: panel.title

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

    // Each term of the loader's on-screen test with its value, and whether the settle timer runs: the
    // shell's warning when a panel it brought to the front isn't shown (ShellWindow.showPanel).
    function onScreenTerms() {
        const item = loader.item
        const win = loader.Window.window
        const visibilities = ["Hidden", "AutomaticVisibility", "Windowed", "Minimized", "Maximized", "FullScreen"]
        return "isOpen=" + root.isOpen + " item=" + (item !== null) + " item.visible=" + (item ? item.visible : false)
               + " width=" + (item ? item.width : 0) + " height=" + (item ? item.height : 0)
               + " window=" + (win !== null) + " window.visible=" + (win ? win.visible : false)
               + " window.visibility=" + (win ? (visibilities[win.visibility] || win.visibility) : "none")
               + " window.active=" + (win ? win.active : false) + " settle.running=" + settle.running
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
        // Whether the panel is on the screen now: in front of its tabs, in a window that shows and
        // isn't minimised.
        readonly property bool onScreen: root.isOpen && item !== null && item.visible && item.width > 0
                                         && item.height > 0 && Window.window !== null && Window.window.visible
                                         && Window.window.visibility !== Window.Minimized

        onOnScreenChanged: {
            if (onScreen && !root.shown)
                settle.restart()
        }

        Timer {
            id: settle
            interval: 50
            onTriggered: {
                if (loader.onScreen)
                    root.shown = true
            }
        }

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
