#pragma once
// What a session of the app ran (Appendix M "App sessions", QA-114), told to lil_qt, which keeps it:
// that the app took input, and which QML and JavaScript files its engine loaded. The app's main sets
// both sinks (lil-image and the QML test runner).

#include "lilshim/shim_global.h"

#include <QString>

class QQmlEngine;

namespace lilshim {

// Calls `sink` once, on the GUI thread, at the first key press, click or touch from the system
// after this call. Needs the application object.
LILSHIM_EXPORT void watchFirstInput(void (*sink)());

// Calls `sink` once for each URL `engine` loads a QML or JavaScript file from, from the thread that
// loads it.
// Call it before the engine loads anything; it changes no URL.
LILSHIM_EXPORT void watchQmlFiles(QQmlEngine *engine, void (*sink)(const QString &url));

} // namespace lilshim
