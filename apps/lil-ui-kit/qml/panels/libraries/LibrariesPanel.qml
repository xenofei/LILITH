// The Libraries panel's placeholder; Task 26 replaces this file with the panel. It declares what
// the shell passes it (DockedPanel and ShellWindow.createDock), as the panel will.
import QtQuick
import Lilith.UiKit

PlaceholderPanel {
    // True from the first time its dock is open (P4c-R18): the panel's reads start then.
    property bool shown
}
