#include "lilshim/QmlTimerWatch.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QLoggingCategory>
#include <QMetaEnum>
#include <QQuickWindow>
#include <QSGRendererInterface>
#include <QTimer>
#include <QWindow>

#include <private/qabstractanimation_p.h>
#include <private/qsgrenderloop_p.h>

namespace lilshim {

namespace {

Q_LOGGING_CATEGORY(lcQmlTimer, "lil.shim.qmltimer")

QString graphicsApiName(QSGRendererInterface::GraphicsApi api)
{
    switch (api) {
    case QSGRendererInterface::Software: return QStringLiteral("Software");
    case QSGRendererInterface::OpenVG: return QStringLiteral("OpenVG");
    case QSGRendererInterface::OpenGL: return QStringLiteral("OpenGL");
    case QSGRendererInterface::Direct3D11: return QStringLiteral("Direct3D11");
    case QSGRendererInterface::Vulkan: return QStringLiteral("Vulkan");
    case QSGRendererInterface::Metal: return QStringLiteral("Metal");
    case QSGRendererInterface::Null: return QStringLiteral("Null");
    case QSGRendererInterface::Direct3D12: return QStringLiteral("Direct3D12");
    default: return QStringLiteral("Unknown");
    }
}

// What the window and the scene graph are doing, as Qt reports it.
QString windowTerms(QWindow *window)
{
    QString terms;
    if (window) {
        terms += QStringLiteral("exposed=%1 active=%2 visibility=%3")
                     .arg(window->isExposed() ? "true" : "false", window->isActive() ? "true" : "false",
                          QString::fromLatin1(QMetaEnum::fromType<QWindow::Visibility>().valueToKey(window->visibility())));
    } else {
        terms += QStringLiteral("exposed=none active=none visibility=none");
    }
    QSGRenderLoop *loop = QSGRenderLoop::instance();
    auto *quick = qobject_cast<QQuickWindow *>(window);
    const QSGRendererInterface *ri = quick ? quick->rendererInterface() : nullptr;
    QAnimationDriver *driver = loop ? loop->animationDriver() : nullptr;
    QUnifiedTimer *unified = QUnifiedTimer::instance(false);
    terms += QStringLiteral(" render_loop=%1 graphics_api=%2 QSG_RENDER_LOOP=%3 animation_driver_running=%4 running_animations=%5")
                 .arg(loop ? QString::fromLatin1(loop->metaObject()->className()) : QStringLiteral("none"),
                      ri ? graphicsApiName(ri->graphicsApi()) : QStringLiteral("none"),
                      qEnvironmentVariableIsSet("QSG_RENDER_LOOP") ? qEnvironmentVariable("QSG_RENDER_LOOP")
                                                                  : QStringLiteral("(unset)"),
                      driver ? (driver->isRunning() ? "true" : "false") : "none",
                      unified ? QString::number(unified->runningAnimationCount()) : QStringLiteral("none"));
    return terms;
}

QmlTimerWatch g_watch;
QElapsedTimer g_clock;

} // namespace

void QmlTimerWatch::beat(QWindow *window, qint64 nowMs)
{
    if (m_stalled)
        qCInfo(lcQmlTimer).noquote() << QStringLiteral("qml_timer_resumed: late_ms=%1").arg(nowMs - m_lastBeat - kQmlBeatMs);
    m_stalled = false;
    m_window = window;
    m_lastBeat = nowMs;
}

void QmlTimerWatch::tick(qint64 nowMs)
{
    const bool guiBusy = m_lastTick >= 0 && nowMs - m_lastTick - kQmlBeatMs > kQmlLateMs;
    m_lastTick = nowMs;
    if (guiBusy || m_stalled || m_lastBeat < 0)
        return;
    const qint64 late = nowMs - m_lastBeat - kQmlBeatMs;
    if (late <= kQmlLateMs)
        return;
    m_stalled = true;
    qCWarning(lcQmlTimer).noquote() << QStringLiteral("qml_timer_stall: late_ms=%1 ").arg(late) + windowTerms(m_window);
}

void startQmlTimerWatch()
{
    static bool started = false;
    if (started || !QCoreApplication::instance())
        return;
    started = true;
    if (!g_clock.isValid())
        g_clock.start();
    auto *timer = new QTimer(QCoreApplication::instance());
    timer->setInterval(int(kQmlBeatMs));
    QObject::connect(timer, &QTimer::timeout, [] { g_watch.tick(g_clock.elapsed()); });
    timer->start();
}

void qmlTimerBeat(QWindow *window)
{
    if (!g_clock.isValid())
        g_clock.start();
    g_watch.beat(window, g_clock.elapsed());
}

} // namespace lilshim
