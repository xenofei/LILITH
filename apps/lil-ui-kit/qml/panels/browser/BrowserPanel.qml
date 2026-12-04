// The Asset browser panel's placeholder; Task 14 replaces this file with the panel. It declares what
// the shell passes it (DockedPanel and ShellWindow.createDock), as the panel will: each with a
// literal default or none, never a binding and never `required` (a required one isn't initialised,
// and the panel fails to load). `selection` arrives after Component.onCompleted, before `shown` turns
// true.
import QtQuick
import Lilith.UiKit

PlaceholderPanel {
    // The app's state folder (Panels.js wantsStateDir).
    property string stateDir
    // True from the first time the panel is on the screen (visible in front of its tabs, in a shown
    // window), then for good (P4c-R18): the panel's reads start then.
    property bool shown
    // The shell's one Selection.
    property Selection selection: null
}
