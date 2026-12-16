#pragma once
// What NotesBridge (src/qt/notes_bridge.rs; plan 4e, Task 8) asks of the objects QML hands it:
// the core (diagnostics.recent, the build stamp's properties), the shell's event log, the shim
// (LilShim's grabWindow and maskPicture, or a test's object with the same methods) and a test's
// starter ("Try this build"). Each is a QVariant holding a QObject; a call on anything else gives
// nothing. GUI thread only.

#include <QtCore/QString>
#include <QtCore/QVariant>

#include <cstdint>

#include "rust/cxx.h"

class NotesBridge;

namespace lil_qt {

class CoreLink;

// The bridge follows `core`'s call outcomes (CoreLink::bind): true when it holds a core.
bool bindNotesBridge(const CoreLink &link, const NotesBridge &bridge, const QVariant &core);

// `object`'s property `name` as text (a bool as "true" or "false"); empty without one.
QString notesProperty(const QVariant &object, const QString &name);

// shim.grabWindow(windowId, folder, n, crops), its crops given as a JSON array, its answer as
// JSON text: {error} when the shim has no such method.
QString notesGrab(const QVariant &shim, std::int64_t windowId, const QString &folder, std::int32_t n,
                  const QString &cropsJson);

// shim.maskPicture(folder, src, dst, rects), its rects given as a JSON array: false when the shim
// has no such method.
bool notesMask(const QVariant &shim, const QString &folder, const QString &src, const QString &dst,
               const QString &rectsJson);

// The last `count` rows of the list model `model` (its get(row) maps), oldest first, as a JSON
// array; "[]" for anything else.
QString notesModelRows(const QVariant &model, std::int32_t count);

// Calls bridge.pollDue(generation) in `ms` ms on the GUI thread, unless the bridge is gone.
void notesPollLater(const NotesBridge &bridge, std::uint32_t ms, std::uint64_t generation);

// starter.start(exe, channel), a test's stand-in for "Try this build"'s start: its answer as a
// bool, false when it has no such method.
bool notesStart(const QVariant &starter, const QString &exe, const QString &channel);

} // namespace lil_qt
