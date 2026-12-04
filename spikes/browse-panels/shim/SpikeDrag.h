#pragma once
// S0.5: a drag started from QML through the shim (P4c-R19, APP-069). The spike's shim DLL holds
// this beside the app's own StallWatchdog.cpp and LogBridge.cpp (compiled unchanged from
// apps/lil-qt-shim/src), so the drag runs under the app's watchdog.
//
// SpikeDrag.exec(source, fileUrl, delayMs) runs QDrag::exec with a LazyUrlMime: its formats are
// offered at once, but the file URL is made only when something asks for it (retrieveData), after
// `delayMs` of work on the calling thread, the stand-in for exports::materialize's copy. Every
// exec and every retrieveData call is recorded on the log bridge's clock
// (lilshim::msSinceProcessStart, the clock of the watchdog's events).

#include <QtCore/qglobal.h>

#include <QMimeData>
#include <QMutex>
#include <QObject>
#include <QUrl>
#include <QVariantList>

#if defined(BROWSE_SHIM_BUILD)
#  define BROWSE_SHIM_EXPORT Q_DECL_EXPORT
#else
#  define BROWSE_SHIM_EXPORT Q_DECL_IMPORT
#endif

class QQuickItem;

class BROWSE_SHIM_EXPORT SpikeDrag : public QObject
{
    Q_OBJECT

public:
    static SpikeDrag *instance();

    // Runs QDrag::exec (copy only, as spike 07 chose) with `source`'s window; returns the action
    // ("copy", "ignore") once the drag has ended.
    Q_INVOKABLE QString exec(QQuickItem *source, const QString &fileUrl, int delayMs);

    // A LazyUrlMime's urls(), asked here directly, with no drag (the offscreen self-test).
    Q_INVOKABLE int retrieveDirect(const QString &fileUrl, int delayMs);

    // [{start_ms, end_ms, action}], [{mime, type, start_ms, end_ms, delay_ms, thread_is_gui}].
    Q_INVOKABLE QVariantList execs() const;
    Q_INVOKABLE QVariantList retrievals() const;

    void noteRetrieval(const QVariantMap &r);

private:
    mutable QMutex m_lock;
    QVariantList m_execs;
    QVariantList m_retrievals;
};

class BROWSE_SHIM_EXPORT LazyUrlMime : public QMimeData
{
    Q_OBJECT

public:
    LazyUrlMime(const QUrl &url, int delayMs);

    QStringList formats() const override;
    bool hasFormat(const QString &mimeType) const override;

protected:
    QVariant retrieveData(const QString &mimeType, QMetaType type) const override;

private:
    QUrl m_url;
    int m_delayMs;
};
