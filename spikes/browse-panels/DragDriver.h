#pragma once
// DragDriver (QML singleton `SpikeProbe.Driver`, S0.5 only): plays the person's part of a drag
// with real input (SendInput), from a thread of its own, because the GUI thread is inside
// QDrag::exec (OLE's DoDragDrop) for most of it: the mouse onto `from`, the left button down, a
// move in 40 steps of 15 ms to `to`, `hoverMs` over the target, the button up. Coordinates are the
// window's (logical); the driver maps them to the screen through the window's HWND.

#include <QObject>
#include <QPointF>

#include <atomic>
#include <thread>

class DragDriver : public QObject
{
    Q_OBJECT

public:
    ~DragDriver() override;

    // False, and nothing done, if a drive is running or the left button is already down.
    Q_INVOKABLE bool drive(QObject *window, QPointF from, QPointF to, int hoverMs);
    Q_INVOKABLE bool running() const { return m_running.load(); }
    // A stuck drag: the button up and Escape (OLE's cancel).
    Q_INVOKABLE void releaseNow();
    // The cursor back where it was before the first drive.
    Q_INVOKABLE void restoreCursor();

    // For main.cpp's hard limit (any thread).
    static void emergencyRelease();

private:
    void join();

    std::thread m_thread;
    std::atomic<bool> m_running{false};
    bool m_saved = false;
    long m_savedX = 0;
    long m_savedY = 0;
};
