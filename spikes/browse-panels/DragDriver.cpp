#include "DragDriver.h"

#include <QGuiApplication>
#include <QMetaObject>
#include <QWindow>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdlib>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#include <windows.h>

namespace {

// Process-wide, so main.cpp's limit thread can see them.
std::atomic<bool> s_pressed{false};   // this driver sent LEFTDOWN and not yet LEFTUP
std::atomic<bool> s_stop{false};      // the hard limit: no further input from the drive thread
std::atomic<HWND> s_hwnd{nullptr};    // the spike's own window
std::atomic<bool> s_saved{false};     // a drive moved the cursor; s_savedX/Y is where it was
std::atomic<long> s_savedX{0};
std::atomic<long> s_savedY{0};

void moveTo(POINT p)
{
    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = std::max(2, GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int vh = std::max(2, GetSystemMetrics(SM_CYVIRTUALSCREEN));
    INPUT in{};
    in.type = INPUT_MOUSE;
    in.mi.dx = LONG(std::lround(double(p.x - vx) * 65535.0 / double(vw - 1)));
    in.mi.dy = LONG(std::lround(double(p.y - vy) * 65535.0 / double(vh - 1)));
    in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    SendInput(1, &in, sizeof(INPUT));
}

void button(DWORD flag)
{
    INPUT in{};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = flag;
    SendInput(1, &in, sizeof(INPUT));
}

void press()
{
    s_pressed = true;
    button(MOUSEEVENTF_LEFTDOWN);
}

// The button up, only for this driver's own press.
void releaseOwn()
{
    if (s_pressed.exchange(false))
        button(MOUSEEVENTF_LEFTUP);
}

// Escape, only into the spike's own window.
void escapeIfOurs()
{
    const HWND own = s_hwnd.load();
    if (!own || GetForegroundWindow() != own)
        return;
    INPUT in[2]{};
    in[0].type = INPUT_KEYBOARD;
    in[0].ki.wVk = VK_ESCAPE;
    in[1].type = INPUT_KEYBOARD;
    in[1].ki.wVk = VK_ESCAPE;
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(2, in, sizeof(INPUT));
}

bool leftDown()
{
    return (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0;
}

void sleepMs(int ms)
{
    std::this_thread::sleep_for(std::chrono::milliseconds(ms));
}

long distance(POINT a, POINT b)
{
    return std::max(std::abs(a.x - b.x), std::abs(a.y - b.y));
}

// Ends this driver's press. When the cursor is no longer where the drive put it (someone moved the
// mouse), the drag is cancelled first with Escape into the spike's own window, so that nothing is
// dropped under the cursor.
void endPress(POINT expected)
{
    POINT c{};
    if (s_pressed.load() && (!GetCursorPos(&c) || distance(c, expected) > 8)) {
        escapeIfOurs();
        sleepMs(30);
    }
    releaseOwn();
}

bool rootIs(POINT p, HWND own)
{
    const HWND under = WindowFromPoint(p);
    return under && GetAncestor(under, GA_ROOT) == own;
}

// Why the press may not happen, or an empty string.
const char *refusal(POINT a, POINT b, HWND own)
{
    POINT c{};
    if (!GetCursorPos(&c) || distance(c, a) > 2)
        return "refused: the cursor is not on the tile";
    if (!IsWindowVisible(own) || IsIconic(own))
        return "refused: the window is hidden or minimised";
    if (!rootIs(a, own))
        return "refused: another window is under the tile";
    if (!rootIs(b, own))
        return "refused: another window is under the drop target";
    return "";
}

void restoreSaved()
{
    if (s_saved.load())
        SetCursorPos(int(s_savedX.load()), int(s_savedY.load()));
}

} // namespace

DragDriver::~DragDriver()
{
    join();
    releaseOwn();
}

void DragDriver::join()
{
    if (m_thread.joinable())
        m_thread.join();
}

namespace {

enum class Hold { Still, Stopped, Moved };

// Holds the cursor at `p` for `ms`, checking every 15 ms that the hard limit has not been reached
// and that the cursor is still within 8 px of `p` (nobody moved the mouse). It waits before each
// look at the cursor, so an injected move to `p` has taken effect by the first one.
Hold holdStill(POINT p, int ms)
{
    for (int waited = 0;;) {
        if (s_stop.load())
            return Hold::Stopped;
        const int step = std::min(15, std::max(1, ms - waited));
        sleepMs(step);
        waited += step;
        POINT c{};
        if (!GetCursorPos(&c) || distance(c, p) > 8)
            return Hold::Moved;
        if (waited >= ms)
            return Hold::Still;
    }
}

} // namespace

bool DragDriver::drive(QObject *window, QPointF from, QPointF to, int hoverMs, int startWaitMs)
{
    auto *w = qobject_cast<QWindow *>(window);
    if (!w || QGuiApplication::platformName() == QStringLiteral("offscreen") || m_running.load() || s_stop.load()
        || leftDown())
        return false;
    join();
    const HWND hwnd = reinterpret_cast<HWND>(w->winId());
    const double dpr = w->devicePixelRatio();
    POINT a{LONG(std::lround(from.x() * dpr)), LONG(std::lround(from.y() * dpr))};
    POINT b{LONG(std::lround(to.x() * dpr)), LONG(std::lround(to.y() * dpr))};
    if (!IsWindow(hwnd) || !ClientToScreen(hwnd, &a) || !ClientToScreen(hwnd, &b))
        return false;
    s_hwnd = hwnd;
    if (!s_saved.load()) {
        POINT c{};
        GetCursorPos(&c);
        s_savedX = c.x;
        s_savedY = c.y;
        s_saved = true;
    }
    m_running = true;
    // The destructor joins this thread, so `this` outlives it; the queued call runs on the GUI thread.
    m_thread = std::thread([this, a, b, hoverMs, startWaitMs, hwnd] {
        const auto report = [this](const QString &result) {
            m_running = false;
            QMetaObject::invokeMethod(this, [this, result] { emit finished(result); }, Qt::QueuedConnection);
        };
        const QString stopped = QStringLiteral("aborted: the hard limit was reached");
        const QString moved = QStringLiteral("aborted: the cursor left the injected path (someone moved the mouse?)");
        // Ends the press after a failed hold: Escape first if the cursor was moved (endPress).
        const auto abort = [&](Hold h, POINT at) {
            endPress(at);
            report(h == Hold::Stopped ? stopped : moved);
        };
        if (s_stop.load())
            return report(stopped);
        moveTo(a);
        sleepMs(150);
        if (const char *why = refusal(a, b, hwnd); *why)
            return report(QString::fromLatin1(why));
        if (s_stop.load())
            return report(stopped);
        press();
        if (const Hold h = holdStill(a, 80); h != Hold::Still)
            return abort(h, a);
        // The first steps start the drag (each is far more than the drag distance). Then hold still
        // for `startWaitMs` while QDrag::exec starts: Qt asks the payload for its data there, on the
        // GUI thread, and each ask blocks for the payload's delay; a move or a release during that
        // block is lost to the drop target. Then the rest of the move, a hover, and the release.
        constexpr int steps = 40;
        constexpr int startSteps = 3;
        POINT last = a;
        for (int i = 1; i <= steps; ++i) {
            const double t = double(i) / steps;
            last = POINT{LONG(std::lround(a.x + (b.x - a.x) * t)), LONG(std::lround(a.y + (b.y - a.y) * t))};
            if (s_stop.load())
                return abort(Hold::Stopped, last);
            moveTo(last);
            if (const Hold h = holdStill(last, i == startSteps ? std::max(15, startWaitMs) : 15); h != Hold::Still)
                return abort(h, last);
        }
        if (const Hold h = holdStill(b, hoverMs); h != Hold::Still)
            return abort(h, b);
        endPress(b);
        report(QStringLiteral("done"));
    });
    return true;
}

void DragDriver::releaseNow()
{
    releaseOwn();
    escapeIfOurs();
}

void DragDriver::restoreCursor()
{
    join();
    restoreSaved();
}

QVariantMap DragDriver::windowInfo(QObject *window) const
{
    auto *w = qobject_cast<QWindow *>(window);
    if (!w || QGuiApplication::platformName() == QStringLiteral("offscreen"))
        return {};
    const HWND hwnd = reinterpret_cast<HWND>(w->winId());
    const auto rect = [](const RECT &r) { return QVariantList{int(r.left), int(r.top), int(r.right), int(r.bottom)}; };
    QVariantMap out{{QStringLiteral("dpr"), w->devicePixelRatio()}};
    RECT wr{};
    if (GetWindowRect(hwnd, &wr))
        out.insert(QStringLiteral("window_rect"), rect(wr));
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mi)) {
        out.insert(QStringLiteral("monitor_rect"), rect(mi.rcMonitor));
        out.insert(QStringLiteral("monitor_work_rect"), rect(mi.rcWork));
        out.insert(QStringLiteral("monitor_is_primary"), (mi.dwFlags & MONITORINFOF_PRIMARY) != 0);
    }
    out.insert(QStringLiteral("rects_are"), QStringLiteral("left, top, right, bottom in screen pixels"));
    return out;
}

void DragDriver::emergencyRelease()
{
    s_stop = true;
    if (s_pressed.load()) {
        releaseOwn();
        escapeIfOurs();
    }
}

void DragDriver::restoreSavedCursor()
{
    restoreSaved();
}
