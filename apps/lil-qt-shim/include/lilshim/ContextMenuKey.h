#pragma once
// Shift+F10 as the Menu key (APP-156).

#include "lilshim/shim_global.h"

namespace lilshim {

// On Windows, Shift+F10 never reaches the app as a key press: Qt's key mapper leaves it to
// DefWindowProc, whose WM_CONTEXTMENU Qt hands the window as a keyboard context menu event at the
// window's top-left. From this call on, such an event goes to its window as the Menu key instead, so
// whatever opens a menu on the Menu key (AssetGrid at its current tile, LMenu below its
// contextTarget) opens it on Shift+F10 too, where the Menu key would. A right click's context menu
// event is left as it is. F10's release after it goes no further: DefWindowProc would put the window
// in menu mode (SC_KEYMENU), which eats the Escape meant for the menu. Call it once, with the
// application made.
LILSHIM_EXPORT void installContextMenuKey();

} // namespace lilshim
