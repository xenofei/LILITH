#include "lilshim/SessionWatch.h"

#include <QCoreApplication>
#include <QEvent>
#include <QMutex>
#include <QQmlAbstractUrlInterceptor>
#include <QQmlEngine>
#include <QSet>
#include <QUrl>

namespace {

class FirstInput : public QObject
{
public:
    FirstInput(void (*sink)(), QObject *parent) : QObject(parent), m_sink(sink) {}

protected:
    bool eventFilter(QObject *, QEvent *event) override
    {
        const auto type = event->type();
        if (event->spontaneous()
            && (type == QEvent::KeyPress || type == QEvent::MouseButtonPress || type == QEvent::TouchBegin)) {
            m_sink();
            QCoreApplication::instance()->removeEventFilter(this);
            deleteLater();
        }
        return false;
    }

private:
    void (*m_sink)();
};

class QmlFiles : public QQmlAbstractUrlInterceptor
{
public:
    explicit QmlFiles(void (*sink)(const QString &)) : m_sink(sink) {}

    // Called from the GUI thread and the QML loader's.
    QUrl intercept(const QUrl &url, DataType type) override
    {
        if (type == QmlFile || type == JavaScriptFile) {
            QMutexLocker lock(&m_mutex);
            if (!m_seen.contains(url)) {
                m_seen.insert(url);
                lock.unlock();
                m_sink(url.toString());
            }
        }
        return url;
    }

private:
    void (*m_sink)(const QString &);
    QMutex m_mutex;
    QSet<QUrl> m_seen;
};

} // namespace

namespace lilshim {

void watchFirstInput(void (*sink)())
{
    auto *app = QCoreApplication::instance();
    app->installEventFilter(new FirstInput(sink, app));
}

void watchQmlFiles(QQmlEngine *engine, void (*sink)(const QString &url))
{
    // The engine doesn't take it, and may call it until it ends: it lasts as long as the process.
    engine->addUrlInterceptor(new QmlFiles(sink));
}

} // namespace lilshim
