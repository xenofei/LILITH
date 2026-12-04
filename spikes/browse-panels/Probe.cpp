#include "Probe.h"

#include "lilshim/LogBridge.h"
#include "lilshim/StallWatchdog.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QFile>
#include <QGuiApplication>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMutex>
#include <QMutexLocker>
#include <QSGRendererInterface>
#include <QTest>
#include <QThread>

#include <algorithm>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#include <windows.h>
#include <psapi.h>
#include <timeapi.h>

namespace {

double clockMs()
{
    static const QElapsedTimer clock = [] {
        QElapsedTimer t;
        t.start();
        return t;
    }();
    return double(clock.nsecsElapsed()) / 1e6;
}

QMutex g_logLock;
std::vector<QByteArray> g_logLines;

} // namespace

void probeKeepLogLine(const char *line, qsizetype size)
{
    QMutexLocker lock(&g_logLock);
    g_logLines.emplace_back(line, size);
}

Probe::Probe()
{
    m_beat.setTimerType(Qt::PreciseTimer);
    m_beat.setInterval(4);
    connect(&m_beat, &QTimer::timeout, this, [this] {
        const qint64 now = qint64(clockMs() * 1e6);
        if (m_lastBeat >= 0) {
            const double late = std::max(0.0, double(now - m_lastBeat) / 1e6 - 4.0);
            m_lateness.push_back(late);
            if (late > 10.0)
                m_lateBeats.append(QVariantMap{{QStringLiteral("at_ms"), lilshim::msSinceProcessStart()},
                                               {QStringLiteral("late_ms"), late}});
        }
        m_lastBeat = now;
    });
    clockMs();
}

double Probe::nowMs() const
{
    return clockMs();
}

double Probe::processMs() const
{
    return lilshim::msSinceProcessStart();
}

QVariantList Probe::lateBeats() const
{
    return m_lateBeats;
}

QColor Probe::thumbCenterColor(int n)
{
    return QColor::fromHsv((n * 137) % 360, 200, 240);
}

QString Probe::thumbCenter(int n) const
{
    return thumbCenterColor(n).name();
}

void Probe::startBeat(QObject *window)
{
    stopBeat();
    m_lateness.clear();
    m_frames.clear();
    m_sync.clear();
    m_render.clear();
    m_lateBeats.clear();
    m_lastBeat = -1;
    m_lastFrame = -1;
    if (!m_period)
        m_period = timeBeginPeriod(1) == TIMERR_NOERROR;
    if (auto *w = qobject_cast<QQuickWindow *>(window)) {
        m_frameConnection = connect(w, &QQuickWindow::frameSwapped, this, [this] {
            const qint64 now = qint64(clockMs() * 1e6);
            if (m_lastFrame >= 0)
                m_frames.push_back(double(now - m_lastFrame) / 1e6);
            m_lastFrame = now;
        }, Qt::DirectConnection);
        m_phaseConnections = {
            connect(w, &QQuickWindow::beforeSynchronizing, this, [this] { m_syncStart = clockMs(); }, Qt::DirectConnection),
            connect(w, &QQuickWindow::afterSynchronizing, this, [this] {
                if (m_syncStart >= 0)
                    m_sync.push_back(clockMs() - m_syncStart);
            }, Qt::DirectConnection),
            connect(w, &QQuickWindow::beforeRendering, this, [this] { m_renderStart = clockMs(); }, Qt::DirectConnection),
            connect(w, &QQuickWindow::afterRendering, this, [this] {
                if (m_renderStart >= 0)
                    m_render.push_back(clockMs() - m_renderStart);
            }, Qt::DirectConnection)};
    }
    m_beat.start();
}

QVariantMap Probe::stopBeat()
{
    m_beat.stop();
    disconnect(m_frameConnection);
    for (const auto &c : std::as_const(m_phaseConnections))
        disconnect(c);
    m_phaseConnections.clear();
    m_syncStart = -1;
    m_renderStart = -1;
    if (m_period) {
        timeEndPeriod(1);
        m_period = false;
    }
    return {{QStringLiteral("lateness"), stats(m_lateness, true)}, {QStringLiteral("frames"), stats(m_frames, true)},
            {QStringLiteral("sync"), stats(m_sync, false)}, {QStringLiteral("render"), stats(m_render, false)}};
}

QVariantMap Probe::stats(std::vector<double> v, bool withSamples)
{
    QVariantList samples;
    if (withSamples) {
        samples.reserve(qsizetype(v.size()));
        for (double x : v)
            samples.append(std::round(x * 1000.0) / 1000.0);
    }
    std::sort(v.begin(), v.end());
    const auto at = [&v](double q) { return v.empty() ? 0.0 : v[std::min(v.size() - 1, size_t(q * double(v.size())))]; };
    QVariantMap out{{QStringLiteral("n"), qulonglong(v.size())}, {QStringLiteral("p50"), at(0.5)},
                    {QStringLiteral("p95"), at(0.95)}, {QStringLiteral("p99"), at(0.99)},
                    {QStringLiteral("max"), v.empty() ? 0.0 : v.back()}};
    if (withSamples)
        out.insert(QStringLiteral("samples"), samples);
    return out;
}

void Probe::watchSwaps(QObject *window)
{
    disconnect(m_swapConnection);
    auto *w = qobject_cast<QQuickWindow *>(window);
    if (!w)
        return;
    m_swapConnection = connect(w, &QQuickWindow::frameSwapped, this, [this] {
        const double t = clockMs();
        if (QThread::currentThread() == thread()) {
            m_guiThreadFrames = true;
            emit swapped(t);
        } else {
            m_guiThreadFrames = false;
            QMetaObject::invokeMethod(this, [this, t] { emit swapped(t); }, Qt::QueuedConnection);
        }
    }, Qt::DirectConnection);
}

QVariantMap Probe::memory() const
{
    PROCESS_MEMORY_COUNTERS_EX pmc{};
    pmc.cb = sizeof(pmc);
    GetProcessMemoryInfo(GetCurrentProcess(), reinterpret_cast<PROCESS_MEMORY_COUNTERS *>(&pmc), sizeof(pmc));
    const double mib = 1024.0 * 1024.0;
    return {{QStringLiteral("working_set_mib"), double(pmc.WorkingSetSize) / mib},
            {QStringLiteral("private_mib"), double(pmc.PrivateUsage) / mib},
            {QStringLiteral("peak_working_set_mib"), double(pmc.PeakWorkingSetSize) / mib}};
}

bool Probe::writeText(const QString &path, const QString &text) const
{
    QFile f(path);
    return f.open(QIODevice::WriteOnly | QIODevice::Truncate) && f.write(text.toUtf8()) >= 0;
}

QString Probe::env(const QString &name) const
{
    return qEnvironmentVariable(name.toUtf8().constData());
}

QString Probe::platformName() const
{
    return QGuiApplication::platformName();
}

void Probe::keyClick(QObject *window, int key)
{
    if (auto *w = qobject_cast<QWindow *>(window))
        QTest::keyClick(w, Qt::Key(key));
}

void Probe::activate(QObject *window)
{
    if (auto *w = qobject_cast<QWindow *>(window))
        w->requestActivate();
}

QString Probe::grabPixel(QObject *window, int x, int y)
{
    auto *w = qobject_cast<QQuickWindow *>(window);
    if (!w)
        return {};
    const QImage img = w->grabWindow();
    if (img.isNull() || x < 0 || y < 0 || x >= img.width() || y >= img.height())
        return {};
    return QColor(img.pixel(x, y)).name();
}

QString Probe::graphicsApi(QObject *window) const
{
    auto *w = qobject_cast<QQuickWindow *>(window);
    if (!w || !w->rendererInterface())
        return QStringLiteral("unknown");
    switch (w->rendererInterface()->graphicsApi()) {
    case QSGRendererInterface::Software: return QStringLiteral("software");
    case QSGRendererInterface::OpenVG: return QStringLiteral("openvg");
    case QSGRendererInterface::OpenGL: return QStringLiteral("opengl");
    case QSGRendererInterface::Direct3D11: return QStringLiteral("d3d11");
    case QSGRendererInterface::Vulkan: return QStringLiteral("vulkan");
    case QSGRendererInterface::Metal: return QStringLiteral("metal");
    case QSGRendererInterface::Null: return QStringLiteral("null");
    case QSGRendererInterface::Direct3D12: return QStringLiteral("d3d12");
    default: return QStringLiteral("other");
    }
}

QVariantMap Probe::stallCounts() const
{
    const lilshim::StallCounts c = lilshim::stallCounts();
    return {{QStringLiteral("stalls"), c.stalls}, {QStringLiteral("stacks"), c.stacks}};
}

QVariantList Probe::logLines() const
{
    QVariantList out;
    QMutexLocker lock(&g_logLock);
    for (const QByteArray &line : g_logLines) {
        const QJsonDocument doc = QJsonDocument::fromJson(line);
        if (doc.isObject())
            out.append(doc.object().toVariantMap());
    }
    return out;
}

void Probe::quit(int code)
{
    QMetaObject::invokeMethod(QCoreApplication::instance(), [code] { QCoreApplication::exit(code); }, Qt::QueuedConnection);
}
