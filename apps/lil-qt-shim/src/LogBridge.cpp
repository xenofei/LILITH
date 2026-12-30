#include "lilshim/LogBridge.h"

#include <QJsonDocument>
#include <QMutex>
#include <QMutexLocker>

#include <atomic>
#include <cstdio>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#  define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

namespace {

QMutex s_writeLock;
std::atomic<lilshim::LogSink> s_sink{nullptr};

quint64 ticks(const FILETIME &ft)
{
    return (quint64(ft.dwHighDateTime) << 32) | ft.dwLowDateTime;
}

void writeLine(const QJsonObject &line)
{
    const QByteArray text = QJsonDocument(line).toJson(QJsonDocument::Compact);
    QMutexLocker lock(&s_writeLock);
    if (const lilshim::LogSink sink = s_sink.load())
        sink(text.constData(), text.size());
    std::fwrite(text.constData(), 1, size_t(text.size()), stderr);
    std::fputc('\n', stderr);
    std::fflush(stderr);
}

const char *typeName(QtMsgType type)
{
    switch (type) {
    case QtDebugMsg: return "debug";
    case QtInfoMsg: return "info";
    case QtWarningMsg: return "warning";
    case QtCriticalMsg: return "critical";
    case QtFatalMsg: return "fatal";
    }
    return "unknown";
}

void handler(QtMsgType type, const QMessageLogContext &context, const QString &msg)
{
    QJsonObject fields{{"type", QString::fromLatin1(typeName(type))},
                       {"category", QString::fromLatin1(context.category ? context.category : "")},
                       {"msg", msg}};
    // The file and line a message names: a QML warning's URL and line, which the QML engine
    // puts in the context (its `warnings` reach this handler too), the URL written as Latin-1
    // (QQmlEnginePrivate's dumpwarning), so it is read as Latin-1. A warning's place
    // (lil_qt::diagnostics::log_qt_message, QA-118); a Qt message of a release build names none.
    if (context.file && *context.file) {
        fields.insert(QStringLiteral("file"), QString::fromLatin1(context.file));
        fields.insert(QStringLiteral("line"), context.line);
    }
    lilshim::logEvent(QStringLiteral("qt_msg"), fields);
}

} // namespace

namespace lilshim {

void installLogBridge()
{
    qInstallMessageHandler(handler);
}

void setLogSink(LogSink sink)
{
    s_sink.store(sink);
}

void logEvent(const QString &event, const QJsonObject &fields)
{
    QJsonObject line{{"t_ms", msSinceProcessStart()}, {"event", event}};
    for (auto it = fields.begin(); it != fields.end(); ++it)
        line.insert(it.key(), it.value());
    writeLine(line);
}

double msSinceProcessStart()
{
    FILETIME created, exited, kernel, user, now;
    if (!GetProcessTimes(GetCurrentProcess(), &created, &exited, &kernel, &user))
        return -1;
    GetSystemTimePreciseAsFileTime(&now);
    // FILETIME counts 100 ns units.
    return double(ticks(now) - ticks(created)) / 10000.0;
}

} // namespace lilshim
