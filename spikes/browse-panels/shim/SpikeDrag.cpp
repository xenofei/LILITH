#include "SpikeDrag.h"

#include "lilshim/LogBridge.h"

#include <QCoreApplication>
#include <QDrag>
#include <QMutexLocker>
#include <QQuickItem>
#include <QThread>

namespace {
const QString kUriList = QStringLiteral("text/uri-list");
}

SpikeDrag *SpikeDrag::instance()
{
    static SpikeDrag *self = new SpikeDrag;
    return self;
}

QString SpikeDrag::exec(QQuickItem *source, const QString &fileUrl, int delayMs)
{
    auto *drag = new QDrag(source ? static_cast<QObject *>(source) : static_cast<QObject *>(this));
    drag->setMimeData(new LazyUrlMime(QUrl(fileUrl), delayMs));
    const double start = lilshim::msSinceProcessStart();
    lilshim::logEvent(QStringLiteral("drag_exec_start"), {{"delay_ms", delayMs}});
    const Qt::DropAction action = drag->exec(Qt::CopyAction, Qt::CopyAction);
    const double end = lilshim::msSinceProcessStart();
    const QString name = action == Qt::CopyAction ? QStringLiteral("copy")
                       : action == Qt::IgnoreAction ? QStringLiteral("ignore")
                                                    : QString::number(int(action));
    lilshim::logEvent(QStringLiteral("drag_exec_end"), {{"delay_ms", delayMs}, {"action", name}, {"ms", end - start}});
    {
        QMutexLocker lock(&m_lock);
        m_execs.append(QVariantMap{{QStringLiteral("start_ms"), start}, {QStringLiteral("end_ms"), end},
                                   {QStringLiteral("delay_ms"), delayMs}, {QStringLiteral("action"), name}});
    }
    drag->deleteLater();
    return name;
}

int SpikeDrag::retrieveDirect(const QString &fileUrl, int delayMs)
{
    LazyUrlMime mime{QUrl(fileUrl), delayMs};
    return int(mime.urls().size());
}

QVariantList SpikeDrag::execs() const
{
    QMutexLocker lock(&m_lock);
    return m_execs;
}

QVariantList SpikeDrag::retrievals() const
{
    QMutexLocker lock(&m_lock);
    return m_retrievals;
}

void SpikeDrag::noteRetrieval(const QVariantMap &r)
{
    QMutexLocker lock(&m_lock);
    m_retrievals.append(r);
}

LazyUrlMime::LazyUrlMime(const QUrl &url, int delayMs)
    : m_url(url), m_delayMs(delayMs)
{
}

QStringList LazyUrlMime::formats() const
{
    return {kUriList};
}

bool LazyUrlMime::hasFormat(const QString &mimeType) const
{
    return mimeType == kUriList;
}

QVariant LazyUrlMime::retrieveData(const QString &mimeType, QMetaType type) const
{
    const double start = lilshim::msSinceProcessStart();
    const bool gui = QThread::currentThread() == QCoreApplication::instance()->thread();
    QVariant out;
    if (mimeType == kUriList) {
        // The stand-in for exports::materialize: the copy's time, spent where Qt asks.
        if (m_delayMs > 0)
            QThread::msleep(ulong(m_delayMs));
        if (type.id() == QMetaType::QVariantList || type.id() == QMetaType::QUrl)
            out = QVariantList{QVariant(m_url)};
        else
            out = QByteArray(m_url.toEncoded() + "\r\n");
    }
    const double end = lilshim::msSinceProcessStart();
    lilshim::logEvent(QStringLiteral("drag_retrieve"), {{"mime", mimeType}, {"ms", end - start}, {"delay_ms", m_delayMs}});
    SpikeDrag::instance()->noteRetrieval({{QStringLiteral("mime"), mimeType},
                                          {QStringLiteral("type"), QString::fromLatin1(type.name())},
                                          {QStringLiteral("start_ms"), start},
                                          {QStringLiteral("end_ms"), end},
                                          {QStringLiteral("delay_ms"), m_delayMs},
                                          {QStringLiteral("thread_is_gui"), gui}});
    return out;
}
