#pragma once
// DragDriver (QML singleton `SpikeProbe.Driver`, S0.5 only): plays the person's part of a drag
// with real input (SendInput), from a thread of its own, because the GUI thread is inside
// QDrag::exec (OLE's DoDragDrop) for most of it: the mouse onto `from`, the left button down, a
// move in 40 steps of 15 ms to `to` with a hold of `startWaitMs` after the third step (the drag's
// start), `hoverMs` over the target, the button up. Coordinates are the window's (logical); the
// driver maps them to the screen through the window's HWND.
//
// Safety (task review I2 to I4): before the press the cursor must be within 2 px of `from`, the
// root window under `from` and under `to` must be the spike's own, and that window visible and not
// minimised; otherwise nothing is pressed and `finished` says "refused: ...". During the move and
// every hold, a cursor more than 8 px from the last injected point (a person moved the mouse)
// cancels the drag (Escape into the spike's window) and releases the button at once, ending with
// "aborted: ...". A button-up is only ever sent for this driver's own press
// (`s_pressed`), and Escape only when the spike's window has the foreground. Nothing at all is sent
// on the offscreen platform: drive() refuses there, and every other path is gated by s_pressed or
// by a cursor this driver moved.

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
    // A stuck drag: the button up if this driver holds it down; Escape only if the spike's window
    // has the foreground.
    Q_INVOKABLE void releaseNow();
    // The cursor back where it was before the first drive (nothing if no drive moved it).
    Q_INVOKABLE void restoreCursor();
    // The window's rectangle and its monitor's rectangle and work area, in screen pixels, for the
    // results (no names). Empty on the offscreen platform.
    Q_INVOKABLE QVariantMap windowInfo(QObject *window) const;

    // For main.cpp's hard limit (any thread): stops a running drive; sends nothing unless this
    // driver holds the button down (then the button up, and Escape only if the spike's window has
    // the foreground).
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
