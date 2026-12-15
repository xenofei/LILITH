#pragma once
// The export sink (APP-070, P4c-R19): how the shim's lazy file URL reaches lil_qt's
// exports::export_file. The app's main sets it (lil-image and the QML test runner, each to a
// function that calls lil_qt::export_file); the shim never forms a path itself. `token` names a
// file the app prepared; the answer is the exported copy's path, or "" when there is none. It is
// called on the GUI thread, inside OLE's ask for the data (and Qt's clipboard flush at quit).

#include "lilshim/shim_global.h"

#include <QString>

namespace lilshim {

using ExportSink = QString (*)(const QString &token);

// Sets the sink (null: none, and then the file URL is not offered at all).
LILSHIM_EXPORT void setExportSink(ExportSink sink);
LILSHIM_EXPORT ExportSink exportSink();

} // namespace lilshim
