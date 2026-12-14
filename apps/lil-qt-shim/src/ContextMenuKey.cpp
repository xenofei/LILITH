#include "lilshim/ContextMenuKey.h"

#include <QContextMenuEvent>
#include <QCoreApplication>
#include <QKeyEvent>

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

} // namespace

void installContextMenuKey()
{
    static bool installed = false;
    if (installed || !QCoreApplication::instance())
        return;
    installed = true;
    QCoreApplication::instance()->installEventFilter(new ContextMenuKey(QCoreApplication::instance()));
}

} // namespace lilshim
