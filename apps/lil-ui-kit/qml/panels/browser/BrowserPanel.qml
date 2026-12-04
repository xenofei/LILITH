// The Asset browser panel's placeholder; Task 14 replaces this file with the panel. It declares what
// the shell passes it (DockedPanel and ShellWindow.createDock), as the panel will.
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
