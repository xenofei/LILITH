#pragma once
// QmlTimerWatch, a QML type of module Lilith.Shim: lilshim::QmlTimerWatch's decision on the
// clock its caller gives (the test drives it with a fake one; the app's watch is
// lilshim::startQmlTimerWatch and LilShim.qmlTimerBeat).

#include "lilshim/QmlTimerWatch.h"

#include <QObject>
#include <QtQml/qqmlregistration.h>

class QmlTimerWatchBridge : public QObject
{
    Q_OBJECT
    QML_NAMED_ELEMENT(QmlTimerWatch)

public:
    using QObject::QObject;

    // The QML beat at `nowMs`, from `window` (a QWindow).
    Q_INVOKABLE void beat(QObject *window, double nowMs);
    // The C++ beat at `nowMs`.
    Q_INVOKABLE void tick(double nowMs);

private:
    lilshim::QmlTimerWatch m_watch;
};
