#include "QmlTimerWatchBridge.h"

#include <QWindow>

void QmlTimerWatchBridge::beat(QObject *window, double nowMs)
{
    m_watch.beat(qobject_cast<QWindow *>(window), qint64(nowMs));
}

void QmlTimerWatchBridge::tick(double nowMs)
{
    m_watch.tick(qint64(nowMs));
}
