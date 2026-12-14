#include "lilshim/ContextMenuKey.h"

#include <QAbstractNativeEventFilter>
#include <QContextMenuEvent>
#include <QCoreApplication>
#include <QKeyEvent>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#  define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

namespace lilshim {

namespace {

// An application event filter: a keyboard context menu event for one of the app's windows goes to
// that window as the Menu key instead.
class ContextMenuKey : public QObject
{
public:
    using QObject::QObject;

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (event->type() != QEvent::ContextMenu || !watched->isWindowType()
            || static_cast<QContextMenuEvent *>(event)->reason() != QContextMenuEvent::Keyboard)
            return false;
        QKeyEvent press(QEvent::KeyPress, Qt::Key_Menu, Qt::NoModifier);
        QCoreApplication::sendEvent(watched, &press);
        QKeyEvent release(QEvent::KeyRelease, Qt::Key_Menu, Qt::NoModifier);
        QCoreApplication::sendEvent(watched, &release);
        event->setAccepted(press.isAccepted());
        return true;
    }
};

// A native event filter: F10's release, after a keyboard WM_CONTEXTMENU that F10's press brought
// (Shift+F10), goes no further. Qt kept no record of that press (it left it to DefWindowProc), so
// it leaves the release to DefWindowProc too, which takes it as F10 pressed and released and sends
// SC_KEYMENU: the window goes into menu mode, which eats the next key, the Escape meant for the
// menu. Any key's press starts over, so F10 alone and the Menu key are left as they were.
class ContextMenuKeyRelease : public QAbstractNativeEventFilter
{
public:
    bool nativeEventFilter(const QByteArray &eventType, void *message, qintptr *result) override
    {
        if (eventType != "windows_generic_MSG")
            return false;
        const MSG *msg = static_cast<const MSG *>(message);
        switch (msg->message) {
        case WM_KEYDOWN:
        case WM_SYSKEYDOWN:
            m_menuFromKey = false;
            return false;
        case WM_CONTEXTMENU:
            // lParam -1: from the keyboard (a right click's carries the cursor's position).
            if (DWORD(msg->lParam) == 0xffffffff)
                m_menuFromKey = true;
            return false;
        case WM_KEYUP:
        case WM_SYSKEYUP:
            if (msg->wParam != VK_F10 || !m_menuFromKey)
                return false;
            m_menuFromKey = false;
            // A posted key message comes with no result pointer: QEventDispatcherWin32::processEvents
            // passes 0 (writing through it crashed the app in browser-check run 7).
            if (result)
                *result = 0;
            return true;
        default:
            return false;
        }
    }

private:
    bool m_menuFromKey = false;
};

} // namespace

void installContextMenuKey()
{
    static bool installed = false;
    if (installed || !QCoreApplication::instance())
        return;
    installed = true;
    QCoreApplication::instance()->installEventFilter(new ContextMenuKey(QCoreApplication::instance()));
    // Kept for the life of the process, as the application's dispatcher keeps it.
    QCoreApplication::instance()->installNativeEventFilter(new ContextMenuKeyRelease);
}

} // namespace lilshim
