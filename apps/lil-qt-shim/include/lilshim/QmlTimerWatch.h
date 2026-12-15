#pragma once
// Whether QML Timers stall while C++ timers run (Task 38, part 5; log-only). A QML Timer is an
// animation job, advanced by the animation driver, which the threaded render loop drives from a
// window's frames; a C++ QTimer is not. So the shell beats a 1 s QML Timer (qmlTimerBeat), and a
// 1 s C++ QTimer (startQmlTimerWatch) compares against it:
// - when the QML beat is more than kQmlLateMs late, one warning
//   "qml_timer_stall: late_ms=... exposed=... active=... visibility=... render_loop=...
//   graphics_api=... QSG_RENDER_LOOP=... animation_driver_running=... running_animations=...";
// - when it beats again, one line "qml_timer_resumed: late_ms=...".
// A C++ tick that is itself more than kQmlLateMs late decides nothing: the GUI thread was busy,
// which the stall watchdog logs (gui_stall).

#include "lilshim/shim_global.h"

#include <QPointer>
#include <QtGlobal>

class QWindow;

namespace lilshim {

constexpr qint64 kQmlBeatMs = 1000;
constexpr qint64 kQmlLateMs = 3000;

// The decision, on a clock the caller gives (a test's fake one, or the app's).
class LILSHIM_EXPORT QmlTimerWatch
{
public:
    // The QML beat came at `nowMs`, from `window` (the shell's).
    void beat(QWindow *window, qint64 nowMs);
    // The C++ beat at `nowMs`.
    void tick(qint64 nowMs);

private:
    QPointer<QWindow> m_window;
    qint64 m_lastBeat = -1;
    qint64 m_lastTick = -1;
    bool m_stalled = false;
};

// Starts the C++ heartbeat on the GUI thread, after the application object exists; later calls
// do nothing.
LILSHIM_EXPORT void startQmlTimerWatch();

// The shell's QML beat, from `window`.
LILSHIM_EXPORT void qmlTimerBeat(QWindow *window);

} // namespace lilshim
