#pragma once
// DragDriver (QML singleton `SpikeProbe.Driver`, S0.5 only): plays the person's part of a drag
// with real input (SendInput), from a thread of its own, because the GUI thread is inside
// QDrag::exec (OLE's DoDragDrop) for most of it: the mouse onto `from`, the left button down, a
// move in 40 steps of 15 ms to `to` with a hold of `startWaitMs` after the third step (the drag's
// start), `hoverMs` over the target, the button up. Coordinates are the window's (logical); the
// driver maps them to the screen through the window's HWND.
//
// Safety (task review I2 to I4, audit L1 to L3): just before the press the left button must be up,
// the cursor within 2 px of `from`, the root window under `from` and under `to` the spike's own,
// and that window visible and not minimised; otherwise nothing is pressed and `finished` says
// "refused: ...". During the move and every hold, a cursor more than 8 px from the last injected
// point (a person moved the mouse) or the stop flag ends with "aborted: ...". Every end that is not
// the planned drop takes the cancel path, in this order: QDrag::cancel() on the GUI thread (queued
// from other threads), Escape if the spike's window has the foreground, then the button-up. The
// planned drop itself re-checks, just before the button-up, that the cursor is in place and the
// root window under the drop point is still the spike's own; if not, it takes the cancel path.
// What gates the input: a button-up only for this driver's own press (`s_pressed`); Escape only when
// `s_hwnd` (set by drive()) has the foreground; SetCursorPos only to restore a position that drive()
// saved; moves and the press only on the drive thread. On the offscreen platform drive() refuses
// before setting any of these, so nothing at all is sent (QDrag::cancel() is not input).

#include <QObject>
#include <QPointF>
#include <QVariantMap>

#include <atomic>
#include <thread>

class DragDriver : public QObject
{
    Q_OBJECT

public:
    ~DragDriver() override;

    // False, and nothing done, if a drive is running, the left button is already down, the run
    // was stopped, or the platform is offscreen. The outcome comes later through `finished`.
    // `startWaitMs`: how long to hold still after the first three steps of the move, while
    // QDrag::exec starts (Qt asks the payload for its data there, blocking the GUI thread).
    // Every hold (after the press, at the start, over the target) checks the cursor every 15 ms.
    Q_INVOKABLE bool drive(QObject *window, QPointF from, QPointF to, int hoverMs, int startWaitMs);
    Q_INVOKABLE bool running() const { return m_running.load(); }
    // A stuck drag (GUI thread): QDrag::cancel(), Escape only if the spike's window has the
    // foreground, then the button up only if this driver holds it down.
    Q_INVOKABLE void releaseNow();
    // The cursor back where it was before the first drive (nothing if no drive moved it).
    Q_INVOKABLE void restoreCursor();
    // The window's rectangle and its monitor's rectangle and work area, in screen pixels, for the
    // results (no names). Empty on the offscreen platform.
    Q_INVOKABLE QVariantMap windowInfo(QObject *window) const;

    // For main.cpp's hard limit and parent watch (any thread): stops a running drive; sends nothing
    // unless this driver holds the button down (then the cancel path: a queued QDrag::cancel(),
    // Escape only if the spike's window has the foreground, the button up).
    static void emergencyRelease();
    // The cursor back where it was, only if a drive moved it (any thread).
    static void restoreSavedCursor();

signals:
    // "done", "refused: <why>" or "aborted: <why>"; emitted on the GUI thread.
    void finished(const QString &result);

private:
    void join();

    std::thread m_thread;
    std::atomic<bool> m_running{false};
};
