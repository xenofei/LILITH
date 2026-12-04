// The Asset browser panel's placeholder; Task 14 replaces this file with the panel. It declares what
// the shell passes it (DockedPanel and ShellWindow.createDock), as the panel will.
import QtQuick
import Lilith.UiKit

PlaceholderPanel {
    // The app's state folder (Panels.js wantsStateDir).
    property string stateDir
    // True from the first time its dock is open (P4c-R18): the panel's reads start then.
    property bool shown
    // The shell's one Selection.
    property Selection selection: null
}
