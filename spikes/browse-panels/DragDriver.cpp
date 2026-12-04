#include "DragDriver.h"

#include <QWindow>

#include <algorithm>
#include <chrono>
#include <cmath>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#include <windows.h>

namespace {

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

void escape()
{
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

} // namespace

DragDriver::~DragDriver()
{
    join();
    if (leftDown())
        button(MOUSEEVENTF_LEFTUP);
}

void DragDriver::join()
{
    if (m_thread.joinable())
        m_thread.join();
}

bool DragDriver::drive(QObject *window, QPointF from, QPointF to, int hoverMs)
{
    auto *w = qobject_cast<QWindow *>(window);
    if (!w || m_running.load() || leftDown())
        return false;
    join();
    const HWND hwnd = reinterpret_cast<HWND>(w->winId());
    const double dpr = w->devicePixelRatio();
    POINT a{LONG(std::lround(from.x() * dpr)), LONG(std::lround(from.y() * dpr))};
    POINT b{LONG(std::lround(to.x() * dpr)), LONG(std::lround(to.y() * dpr))};
    if (!ClientToScreen(hwnd, &a) || !ClientToScreen(hwnd, &b))
        return false;
    if (!m_saved) {
        POINT c{};
        GetCursorPos(&c);
        m_savedX = c.x;
        m_savedY = c.y;
        m_saved = true;
    }
    m_running = true;
    m_thread = std::thread([this, a, b, hoverMs] {
        moveTo(a);
        sleepMs(150);
        button(MOUSEEVENTF_LEFTDOWN);
        sleepMs(80);
        constexpr int steps = 40;
        for (int i = 1; i <= steps; ++i) {
            const double t = double(i) / steps;
            moveTo(POINT{LONG(std::lround(a.x + (b.x - a.x) * t)), LONG(std::lround(a.y + (b.y - a.y) * t))});
            sleepMs(15);
        }
        sleepMs(hoverMs);
        button(MOUSEEVENTF_LEFTUP);
        m_running = false;
    });
    return true;
}

void DragDriver::releaseNow()
{
    emergencyRelease();
}

void DragDriver::restoreCursor()
{
    join();
    if (m_saved)
        SetCursorPos(int(m_savedX), int(m_savedY));
}

void DragDriver::emergencyRelease()
{
    if (leftDown())
        button(MOUSEEVENTF_LEFTUP);
    escape();
}
