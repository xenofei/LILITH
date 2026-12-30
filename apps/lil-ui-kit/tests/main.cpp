// The Qt Quick Test runner for apps/lil-ui-kit/tests (QA-068). CTest runs each tst_*.qml in its
// own process (`-input <file>`), under QT_QPA_PLATFORM=offscreen (the qml and grabs presets).
#include "lilshim/ContextMenuKey.h"
#include "lilshim/DockFactory.h"
#include "lilshim/ExportSink.h"
#include "lilshim/Fonts.h"
#include "lilshim/PreviewProvider.h"
#include "lilshim/SessionWatch.h"
#include "lilshim/StallWatchdog.h"

#include "lil_qt/src/qt/boot.cxxqt.h"
#include "lil_qt/src/qt/launch_sink.h"
#include "lil_qt/src/qt/mod.cxxqt.h"
#include "lil_qt/src/qt/preview_feed.cxxqt.h"
#include "lil_qt/src/qt/preview_sink.h"

#include <kddockwidgets/Config.h>
#include <kddockwidgets/qtquick/Platform.h>

#include <algorithm>
#include <cmath>
#include <atomic>
#include <cstring>
#include <vector>
#include <string>
#include <thread>

#include <QAccessible>
#include <QAccessibleActionInterface>
#include <QAbstractEventDispatcher>
#include <QContextMenuEvent>
#include <QCoreApplication>
#include <QCryptographicHash>
#include <QDateTime>
#include <QDesktopServices>
#include <QKeyEvent>
#include <QNetworkAccessManager>
#include <QNetworkRequest>
#include <QQmlNetworkAccessManagerFactory>
#include <QDir>
#include <QElapsedTimer>
#include <QHash>
#include <QImage>
#include <QProcess>
#include <QQuickWindow>
#include <QThread>
#include <QMutex>
#include <QTimer>
#include <QFile>
#include <QFileInfo>
#include <QProcessEnvironment>
#include <QUrl>
#include <QQmlContext>
#include <QQmlEngine>
#include <QStandardPaths>
#include <QTemporaryDir>
#include <QtQml/qqmlextensionplugin.h>
#include <QtQuickTest>
// The application's own list of event filters (TestInput.appEventFilterCount).
#include <QtCore/private/qobject_p.h>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#  define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <timeapi.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "winmm.lib")

Q_IMPORT_QML_PLUGIN(Lilith_UiKitPlugin)
Q_IMPORT_QML_PLUGIN(Lilith_ShimPlugin)

// FakeCore.emitFromCore's way into the bridge's own event step (src/qt/preview_feed.rs), which
// Core's events go through: `BridgeHook.event(topic, kind, dataJson)` is the data QML then gets.
class BridgeHook : public QObject
{
    Q_OBJECT

public:
    using QObject::QObject;

    Q_INVOKABLE QString event(const QString &topic, const QString &kind, const QString &dataJson) const
    {
        const QByteArray t = topic.toUtf8();
        const QByteArray k = kind.toUtf8();
        const QByteArray d = dataJson.toUtf8();
        const rust::String out = lil_qt::preview_feed_event(rust::Str(t.constData(), size_t(t.size())),
                                                             rust::Str(k.constData(), size_t(k.size())),
                                                             rust::Str(d.constData(), size_t(d.size())));
        return QString::fromUtf8(out.data(), qsizetype(out.size()));
    }
};

// The benches' one clock (BenchPump and BenchProbe): milliseconds, monotonic, sub-millisecond.
static double benchNowMs()
{
    static const QElapsedTimer clock = [] {
        QElapsedTimer t;
        t.start();
        return t;
    }();
    return double(clock.nsecsElapsed()) / 1e6;
}

// BenchPump (a context property): the session's event pump for the benches (src/qt/runtime.rs). Each
// event posted goes, in order, through the bridge's own event step (preview_feed_event: a preview's
// base64 and image decode, inline) on one thread of its own, as Core's do on the pump, and then through
// the pump's throttle for a job's progress (src/throttle.rs: a `job:<id>` stream's first event at
// once, then at most one every 100 ms, the newest waiting one delivered when it is due), and is then
// signalled on the GUI thread as `delivered(topic, kind, dataJson, postedMs)`, `postedMs` being the
// benches' clock when it was posted (its receipt). So a progress event waits behind the previews posted
// before it, as in the app (the Task 17 and 23 carry), and the GUI thread does only what it does there.
// It is a re-implementation, not lil_qt::throttle::Coalescer, and simpler: it throttles every `job:`
// event, not only progress, and has neither the drop of a waiting update on a `status` or `retrying`
// event nor the 1 Hz limit on telemetry samples.
class BenchPump : public QObject
{
    Q_OBJECT

public:
    BenchPump()
    {
        m_worker.moveToThread(&m_thread);
        m_thread.start();
    }

    ~BenchPump() override
    {
        m_thread.quit();
        m_thread.wait();
    }

    Q_INVOKABLE double nowMs() const { return benchNowMs(); }

    Q_INVOKABLE void post(const QString &topic, const QString &kind, const QString &dataJson)
    {
        const double posted = nowMs();
        QMetaObject::invokeMethod(&m_worker, [this, topic, kind, dataJson, posted] {
            const QByteArray t = topic.toUtf8();
            const QByteArray k = kind.toUtf8();
            const QByteArray d = dataJson.toUtf8();
            const rust::String out = lil_qt::preview_feed_event(rust::Str(t.constData(), size_t(t.size())),
                                                                 rust::Str(k.constData(), size_t(k.size())),
                                                                 rust::Str(d.constData(), size_t(d.size())));
            const QString data = QString::fromUtf8(out.data(), qsizetype(out.size()));
            if (!topic.startsWith(QStringLiteral("job:"))) {
                deliver(topic, kind, data, posted);
                return;
            }
            // The throttle, on this thread: at once when 100 ms have passed since the stream's last
            // one, else the newest waits for its turn.
            Stream &s = m_streams[topic];
            const double now = nowMs();
            if (!s.waiting && now - s.last >= 100.0) {
                s.last = now;
                deliver(topic, kind, data, posted);
                return;
            }
            const bool scheduled = s.waiting;
            s.waiting = true;
            s.kind = kind;
            s.data = data;
            s.posted = posted;
            if (scheduled)
                return;
            const int wait = std::max(0, int(std::ceil(s.last + 100.0 - now)));
            QTimer::singleShot(wait, Qt::PreciseTimer, &m_worker, [this, topic] {
                Stream &due = m_streams[topic];
                due.waiting = false;
                due.last = nowMs();
                deliver(topic, due.kind, due.data, due.posted);
            });
        }, Qt::QueuedConnection);
    }

signals:
    void delivered(const QString &topic, const QString &kind, const QString &dataJson, double postedMs);

private:
    struct Stream
    {
        double last = -1e9;
        bool waiting = false;
        QString kind;
        QString data;
        double posted = 0;
    };

    // From the worker thread: the event goes to the GUI thread.
    void deliver(const QString &topic, const QString &kind, const QString &data, double posted)
    {
        QMetaObject::invokeMethod(this, [this, topic, kind, data, posted] {
            emit delivered(topic, kind, data, posted);
        }, Qt::QueuedConnection);
    }

    QThread m_thread;
    QObject m_worker;
    // The worker thread's own.
    QHash<QString, Stream> m_streams;
};

// Untrusted mode (QA-095; Appendix K, "The runner"): LIL_UNTRUSTED_QML set, as the note runner's
// checks and `lil dev notes land`'s suites set it, because they run QML a model wrote before the
// owner has read it. Read once, in main, before any QML runs. In it:
// - TestFiles.run and runQml and every TestLaunch call are refused, and no process starts;
// - TestFiles' file calls take only paths inside the test's own temporary folder and the build
//   output folders (LIL_GRAB_DIR, LIL_GRAB_DEFAULT_DIR), and reads also inside the worktree
//   (LIL_SOURCE_DIR, the source folder this runner was built from), each resolved in full
//   (.., links and junctions) first, and do their work on the resolved path;
// - TestFiles.env answers only LIL_* and QT_* variables, "" for any other;
// - the QML engine's network managers refuse every request but qrc: and file: in those folders;
// - Qt.openUrlExternally goes to a handler that opens nothing, for every common scheme, and the
//   platform is offscreen whatever QT_QPA_PLATFORM said;
// - QML_XHR_ALLOW_FILE_READ and _WRITE are taken away, and LocalStorage goes to the temporary
//   folder.
static bool s_untrusted = false;

static const char s_untrustedWhy[] =
    "LIL_UNTRUSTED_QML is set (the note runner's checks run QML a model wrote)";

static void refuse(const char *what, const QString &detail = {})
{
    qWarning("%s refused: %s%s%s", what, s_untrustedWhy, detail.isEmpty() ? "" : ": ",
             qPrintable(detail));
}

// The final path of `existing`, a path that exists, with every link and junction on it followed,
// as Windows opens it. "" when it can't be opened (a dangling link, say) or isn't on a drive.
static QString finalPathOf(const QString &existing)
{
    const std::wstring native = QDir::toNativeSeparators(existing).toStdWString();
    const HANDLE h = CreateFileW(native.c_str(), FILE_READ_ATTRIBUTES,
                                 FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr,
                                 OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr);
    if (h == INVALID_HANDLE_VALUE)
        return {};
    std::vector<wchar_t> buffer(32768);
    const DWORD n = GetFinalPathNameByHandleW(h, buffer.data(), DWORD(buffer.size()),
                                              FILE_NAME_NORMALIZED | VOLUME_NAME_DOS);
    CloseHandle(h);
    if (n == 0 || n >= buffer.size())
        return {};
    QString path = QString::fromWCharArray(buffer.data(), qsizetype(n));
    if (!path.startsWith(QStringLiteral("\\\\?\\")) || path.startsWith(QStringLiteral("\\\\?\\UNC\\")))
        return {};
    return QDir::fromNativeSeparators(path.mid(4));
}

// `path` resolved in full: made absolute with . and .. taken out (as Windows does before it opens
// a path), then its longest part that exists resolved through every link and junction, and the
// rest, which doesn't exist yet, put back after it. "" when it can't be: a device, pipe or network
// path (\\...), a dangling link, or a drive that isn't there.
static QString resolvedPath(const QString &path)
{
    if (path.isEmpty())
        return {};
    const std::wstring native = QDir::toNativeSeparators(path).toStdWString();
    std::vector<wchar_t> buffer(32768);
    const DWORD n = GetFullPathNameW(native.c_str(), DWORD(buffer.size()), buffer.data(), nullptr);
    if (n == 0 || n >= buffer.size())
        return {};
    QString full = QDir::fromNativeSeparators(QString::fromWCharArray(buffer.data(), qsizetype(n)));
    // Only drive paths: never \\?\, \\.\ (devices, pipes) or \\server\share.
    if (full.size() < 3 || !full.at(0).isLetter() || full.at(1) != QLatin1Char(':') || full.at(2) != QLatin1Char('/'))
        return {};
    while (full.size() > 3 && full.endsWith(QLatin1Char('/')))
        full.chop(1);
    QString existing = full;
    QStringList rest;
    while (GetFileAttributesW(QDir::toNativeSeparators(existing).toStdWString().c_str()) == INVALID_FILE_ATTRIBUTES) {
        if (existing.size() <= 3)
            return {};
        const qsizetype slash = existing.lastIndexOf(QLatin1Char('/'));
        rest.prepend(existing.mid(slash + 1));
        existing = slash <= 2 ? existing.left(3) : existing.left(slash);
    }
    const QString resolved = finalPathOf(existing);
    if (resolved.isEmpty())
        return {};
    return rest.isEmpty() ? resolved : QDir::cleanPath(resolved + QLatin1Char('/') + rest.join(QLatin1Char('/')));
}

// Whether the resolved `path` is `root` or inside it (Windows' paths: case ignored).
static bool isInside(const QString &path, const QString &root)
{
    return path.compare(root, Qt::CaseInsensitive) == 0
           || path.startsWith(root.endsWith(QLatin1Char('/')) ? root : root + QLatin1Char('/'), Qt::CaseInsensitive);
}

// The folders untrusted mode lets the QML tests write in, and read in (these and the worktree),
// resolved; set in main.
static QStringList s_writableRoots;
static QStringList s_readableRoots;

// The resolved `path` when untrusted mode allows it (for a write when `write`), else "". Outside
// untrusted mode, `path` as it is.
static QString allowedPath(const QString &path, bool write, const char *what)
{
    if (!s_untrusted)
        return path;
    const QString resolved = resolvedPath(path);
    if (!resolved.isEmpty()) {
        for (const QString &root : write ? s_writableRoots : s_readableRoots) {
            if (isInside(resolved, root))
                return resolved;
        }
    }
    refuse(what, QStringLiteral("%1 is outside the test's folders").arg(path));
    return {};
}

// Every network request the QML engine makes (an <img> in rich text among them), counted: a
// test of the controls checks that markup in their text loads nothing.
static std::atomic<int> s_networkRequests{0};
// The requests untrusted mode refused.
static std::atomic<int> s_refusedRequests{0};

// The URLs Qt.openUrlExternally handed to untrusted mode's handler, which opens nothing.
static QMutex s_swallowedLock;
static QStringList s_swallowed;

class InertUrlHandler : public QObject
{
    Q_OBJECT

public:
    Q_INVOKABLE void open(const QUrl &url)
    {
        {
            QMutexLocker lock(&s_swallowedLock);
            s_swallowed.append(url.toString());
        }
        refuse("Qt.openUrlExternally", url.toString());
    }
};

// Every common scheme Qt.openUrlExternally could hand to another program.
static const char *const s_inertSchemes[] = {
    "http", "https", "file", "mailto", "ftp", "ftps", "sftp", "ssh", "telnet", "news", "nntp", "ldap",
    "tel", "callto", "sip", "irc", "search", "search-ms", "shell", "javascript", "vbscript", "res", "mk",
    "its", "ms-its", "mhtml", "hcp", "microsoft-edge", "vscode", "onenote", "steam", "ms-settings",
    "ms-msdt", "ms-search", "ms-officecmd", "ms-word", "ms-excel", "ms-powerpoint", "ms-access",
    "ms-visio", "ms-project", "ms-publisher", "ms-infopath", "ms-spd", "ms-windows-store",
    "ms-appinstaller", "ms-photos", "ms-cxh", "ms-cxh-full", "ms-teams", "ms-screenclip",
    "ms-screensketch", "ms-calculator", "ms-clock", "ms-people", "ms-gamebar", "ms-availablenetworks",
    "ms-contact-support", "ms-get-started", "ms-actioncenter", "ms-default-location",
    "ms-drive-to", "ms-walk-to", "ms-inputapp", "ms-mobileplans", "ms-officeapp", "ms-quick-assist",
    "ms-remotedesktop", "ms-remotedesktop-launch", "ms-whiteboard", "ms-whiteboard-cmd", "ms-wcrv"};

// The messages logged while a test captures them (TestFiles.captureMessages): QtTest can catch a
// warning but not a `console.info`. Each message still goes on to the handler before (QtTest's).
// With each, the file and line its context names (TestFiles.capturedContexts): what the app's log
// bridge places a QML warning by (QA-118), read as it reads them (Latin-1).
static QMutex s_capturedLock;
static QStringList s_captured;
static QVariantList s_capturedContexts;
static bool s_capturing = false;
static QtMessageHandler s_handlerBefore = nullptr;

static void captureMessage(QtMsgType type, const QMessageLogContext &context, const QString &message)
{
    {
        QMutexLocker lock(&s_capturedLock);
        if (s_capturing) {
            s_captured.append(message);
            s_capturedContexts.append(QVariantMap{
                {QStringLiteral("message"), message},
                {QStringLiteral("file"), QString::fromLatin1(context.file ? context.file : "")},
                {QStringLiteral("line"), context.line}});
        }
    }
    if (s_handlerBefore)
        s_handlerBefore(type, context, message);
}

class CountingNam : public QNetworkAccessManager
{
public:
    using QNetworkAccessManager::QNetworkAccessManager;

protected:
    QNetworkReply *createRequest(Operation op, const QNetworkRequest &request, QIODevice *data) override
    {
        ++s_networkRequests;
        if (s_untrusted && !allowedInUntrustedMode(op, request.url())) {
            ++s_refusedRequests;
            refuse("A network request", request.url().toString());
            // A scheme no manager knows: the reply fails at once (ProtocolUnknownError).
            QNetworkRequest refused(request);
            refused.setUrl(QUrl(QStringLiteral("lil-refused:")));
            return QNetworkAccessManager::createRequest(op, refused, data);
        }
        return QNetworkAccessManager::createRequest(op, request, data);
    }

private:
    // qrc:, and file: inside the folders untrusted mode lets the tests read (write, for anything
    // but GET and HEAD).
    static bool allowedInUntrustedMode(Operation op, const QUrl &url)
    {
        if (url.scheme() == QLatin1String("qrc"))
            return true;
        if (!url.isLocalFile())
            return false;
        const bool write = op != GetOperation && op != HeadOperation;
        return !allowedPath(url.toLocalFile(), write, "A file: request").isEmpty();
    }
};

class CountingNamFactory : public QQmlNetworkAccessManagerFactory
{
public:
    QNetworkAccessManager *create(QObject *parent) override { return new CountingNam(parent); }
};

// TestFiles (a context property): the file access the QML tests need, all of it under one
// temporary folder per test process (Task 18's layout tests), and the environment. In untrusted
// mode its calls are fenced (s_untrusted, above): a refused call does nothing and answers as for a
// file that isn't there (false, null, "", 0 or an empty list).
class TestFiles : public QObject
{
    Q_OBJECT

public:
    // This process's temporary folder.
    QString root() const { return m_root.path(); }

    // A new, empty folder under this process's temporary folder ("" when untrusted mode refuses a
    // `name` that leads out of it).
    Q_INVOKABLE QString newDir(const QString &name)
    {
        const QString path = m_root.filePath(QStringLiteral("%1-%2").arg(name).arg(++m_dirs));
        if (s_untrusted && allowedPath(path, true, "TestFiles.newDir").isEmpty())
            return {};
        QDir().mkpath(path);
        return path;
    }

    Q_INVOKABLE bool write(const QString &path, const QString &text)
    {
        const QString to = allowedPath(path, true, "TestFiles.write");
        if (to.isEmpty())
            return false;
        QFile f(to);
        return f.open(QIODevice::WriteOnly | QIODevice::Truncate) && f.write(text.toUtf8()) >= 0;
    }

    // The file's text, or null when there is none.
    Q_INVOKABLE QVariant read(const QString &path) const
    {
        const QString from = allowedPath(path, false, "TestFiles.read");
        if (from.isEmpty())
            return {};
        QFile f(from);
        if (!f.open(QIODevice::ReadOnly))
            return {};
        return QString::fromUtf8(f.readAll());
    }

    // A file of `bytes` zero bytes (written fast: the system only reads it back as zeros).
    Q_INVOKABLE bool writeSized(const QString &path, qint64 bytes)
    {
        const QString to = allowedPath(path, true, "TestFiles.writeSized");
        if (to.isEmpty())
            return false;
        QFile f(to);
        return f.open(QIODevice::WriteOnly | QIODevice::Truncate) && f.resize(bytes);
    }

    Q_INVOKABLE qint64 size(const QString &path) const
    {
        const QString of = allowedPath(path, false, "TestFiles.size");
        return of.isEmpty() ? 0 : QFileInfo(of).size();
    }

    // Copies a file (tst_clipboard's sealed fixture into its workspace); false when it didn't.
    Q_INVOKABLE bool copy(const QString &from, const QString &to) const
    {
        const QString source = allowedPath(from, false, "TestFiles.copy");
        const QString target = source.isEmpty() ? QString() : allowedPath(to, true, "TestFiles.copy");
        return !target.isEmpty() && QFile::copy(source, target);
    }

    // This runner again, on the QML file at `url`, with `LIL_CLOSE_DIR` set to `dir`: its exit code,
    // once the whole process has ended. -1 in untrusted mode, which starts no process.
    Q_INVOKABLE int runQml(const QUrl &url, const QString &dir) const
    {
        if (s_untrusted) {
            refuse("TestFiles.runQml", QStringLiteral("no process was started"));
            return -1;
        }
        QProcess child;
        QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
        env.insert(QStringLiteral("LIL_CLOSE_DIR"), dir);
        child.setProcessEnvironment(env);
        child.setProgram(QCoreApplication::applicationFilePath());
        child.setArguments({QStringLiteral("-input"), url.toLocalFile()});
        child.setProcessChannelMode(QProcess::ForwardedChannels);
        child.start();
        if (!child.waitForFinished(120000))
            return -1;
        return child.exitCode();
    }

    // The file: URL of a local path (QUrl::fromLocalFile), so a path holding "#" or "%" stays a path.
    Q_INVOKABLE QUrl fileUrl(const QString &path) const { return QUrl::fromLocalFile(path); }

    Q_INVOKABLE QStringList list(const QString &dir) const
    {
        const QString of = allowedPath(dir, false, "TestFiles.list");
        if (of.isEmpty())
            return {};
        return QDir(of).entryList(QDir::Files | QDir::Hidden, QDir::Name);
    }

    // The variable `name`; in untrusted mode only LIL_* and QT_* ones, "" for any other.
    Q_INVOKABLE QString env(const QString &name) const
    {
        if (s_untrusted && !name.startsWith(QLatin1String("LIL_")) && !name.startsWith(QLatin1String("QT_")))
            return {};
        return qEnvironmentVariable(name.toUtf8().constData());
    }

    Q_INVOKABLE bool mkpath(const QString &path) const
    {
        const QString of = allowedPath(path, true, "TestFiles.mkpath");
        return !of.isEmpty() && QDir().mkpath(of);
    }

    // Removes a file the test wrote (tst_real_core's imported picture); true when it is gone.
    Q_INVOKABLE bool remove(const QString &path) const
    {
        const QString of = allowedPath(path, true, "TestFiles.remove");
        return !of.isEmpty() && (QFile::remove(of) || !QFile::exists(of));
    }

    // How many network requests the QML engine has made so far.
    Q_INVOKABLE int networkRequests() const { return s_networkRequests; }

    // How many of them untrusted mode refused.
    Q_INVOKABLE int refusedRequests() const { return s_refusedRequests; }

    // The URLs Qt.openUrlExternally gave untrusted mode's handler, which opened none of them.
    Q_INVOKABLE QStringList swallowedUrls() const
    {
        QMutexLocker lock(&s_swallowedLock);
        return s_swallowed;
    }

    // Captures every message logged from now on, until stopCapture (the shell's log lines).
    Q_INVOKABLE void captureMessages()
    {
        QMutexLocker lock(&s_capturedLock);
        s_captured.clear();
        s_capturedContexts.clear();
        s_capturing = true;
        if (!m_capturing) {
            m_capturing = true;
            s_handlerBefore = qInstallMessageHandler(captureMessage);
        }
    }

    Q_INVOKABLE QStringList capturedMessages() const
    {
        QMutexLocker lock(&s_capturedLock);
        return s_captured;
    }

    // The messages captured, each {message, file, line}: the file and line its context names
    // ("" and 0 for none).
    Q_INVOKABLE QVariantList capturedContexts() const
    {
        QMutexLocker lock(&s_capturedLock);
        return s_capturedContexts;
    }

    Q_INVOKABLE void stopCapture()
    {
        QMutexLocker lock(&s_capturedLock);
        s_capturing = false;
        s_captured.clear();
        s_capturedContexts.clear();
    }

    // The ARGB of pixel (x, y) of the picture file `path`, or null when it can't be read or the
    // pixel is outside it (tst_notes_capture's masked pictures).
    Q_INVOKABLE QVariant pixel(const QString &path, int x, int y) const
    {
        const QString of = allowedPath(path, false, "TestFiles.pixel");
        if (of.isEmpty())
            return {};
        const QImage image(of);
        if (image.isNull() || !image.rect().contains(x, y))
            return {};
        return QVariant(double(image.pixel(x, y)));
    }

    // A file's bytes as base64, or "" when it can't be read (the benches' preview frames).
    Q_INVOKABLE QString readBase64(const QString &path) const
    {
        const QString of = allowedPath(path, false, "TestFiles.readBase64");
        if (of.isEmpty())
            return {};
        QFile f(of);
        if (!f.open(QIODevice::ReadOnly))
            return {};
        return QString::fromLatin1(f.readAll().toBase64());
    }

    // A file's SHA-256 as 64 lower-case hex digits, or "" when it can't be read (tst_clipboard's
    // sealed files: Copy hands out only bytes with the recorded hash).
    Q_INVOKABLE QString sha256(const QString &path) const
    {
        const QString of = allowedPath(path, false, "TestFiles.sha256");
        if (of.isEmpty())
            return {};
        QFile f(of);
        QCryptographicHash hash(QCryptographicHash::Sha256);
        if (!f.open(QIODevice::ReadOnly) || !hash.addData(&f))
            return {};
        return QString::fromLatin1(hash.result().toHex());
    }

    // Runs `program` with `args` in this process's environment and waits for it (at most 120 s):
    // {code, out} with stdout and stderr together, code -1 when it didn't finish (tst_real_core's
    // `lil` commands). In untrusted mode it starts nothing: {code: -1, out: "", refused: why}.
    Q_INVOKABLE QVariantMap run(const QString &program, const QStringList &args) const
    {
        if (s_untrusted) {
            const QString why = QStringLiteral("TestFiles.run refused: %1; no process was started")
                                    .arg(QLatin1String(s_untrustedWhy));
            refuse("TestFiles.run", program);
            return {{QStringLiteral("code"), -1}, {QStringLiteral("out"), QString()},
                    {QStringLiteral("refused"), why}};
        }
        QProcess child;
        child.setProcessChannelMode(QProcess::MergedChannels);
        child.start(program, args);
        const bool finished = child.waitForFinished(120000);
        if (!finished)
            child.kill();
        return {{QStringLiteral("code"), finished && child.exitStatus() == QProcess::NormalExit ? child.exitCode() : -1},
                {QStringLiteral("out"), QString::fromUtf8(child.readAll())}};
    }

private:
    QTemporaryDir m_root;
    int m_dirs = 0;
    // The message handler is installed (once; it stays, passing every message on).
    bool m_capturing = false;
};

// BenchProbe (a context property): the benches' measures of the GUI thread, as spike 10's shim took
// them (S0.6): a 4 ms precise heartbeat's lateness (each interval minus 4 ms) and the interval
// between a window's frames (`frameSwapped`), in ms with microsecond resolution. While it measures,
// this process asks Windows for 1 ms timer resolution (timeBeginPeriod, undone at stop and gone with
// the process), so the figures are the GUI thread's lateness and not the system timer's 15.6 ms
// steps; the app's own timers run at whatever resolution the system has.
class BenchProbe : public QObject
{
    Q_OBJECT

public:
    BenchProbe()
    {
        m_beat.setTimerType(Qt::PreciseTimer);
        m_beat.setInterval(4);
        connect(&m_beat, &QTimer::timeout, this, [this] {
            const qint64 now = m_clock.nsecsElapsed();
            if (m_lastBeat >= 0)
                m_lateness.push_back(std::max(0.0, double(now - m_lastBeat) / 1e6 - 4.0));
            m_lastBeat = now;
        });
        m_clock.start();
    }

    // Starts measuring: the heartbeat, and the frames of `window` (a QQuickWindow), if any.
    Q_INVOKABLE void start(QObject *window)
    {
        stop();
        m_lateness.clear();
        m_frames.clear();
        m_lastBeat = -1;
        m_lastFrame = -1;
        if (!m_period)
            m_period = timeBeginPeriod(1) == TIMERR_NOERROR;
        if (auto *w = qobject_cast<QQuickWindow *>(window)) {
            m_frameConnection = connect(w, &QQuickWindow::frameSwapped, this, [this] {
                const qint64 now = m_clock.nsecsElapsed();
                if (m_lastFrame >= 0)
                    m_frames.push_back(double(now - m_lastFrame) / 1e6);
                m_lastFrame = now;
            }, Qt::DirectConnection);
        }
        m_beat.start();
    }

    // Stops: {lateness: {n, p50, p99, max}, frames: {n, p50, p99, max}}.
    Q_INVOKABLE QVariantMap stop()
    {
        m_beat.stop();
        disconnect(m_frameConnection);
        if (m_period) {
            timeEndPeriod(1);
            m_period = false;
        }
        return {{QStringLiteral("lateness"), stats(m_lateness)}, {QStringLiteral("frames"), stats(m_frames)}};
    }

    // Milliseconds on the benches' clock (BenchPump's too), with sub-millisecond resolution.
    Q_INVOKABLE double nowMs() const { return benchNowMs(); }

private:
    static QVariantMap stats(std::vector<double> v)
    {
        std::sort(v.begin(), v.end());
        const auto at = [&v](double q) { return v.empty() ? 0.0 : v[std::min(v.size() - 1, size_t(q * double(v.size())))]; };
        return {{QStringLiteral("n"), qulonglong(v.size())}, {QStringLiteral("p50"), at(0.5)},
                {QStringLiteral("p99"), at(0.99)}, {QStringLiteral("max"), v.empty() ? 0.0 : v.back()}};
    }

    QElapsedTimer m_clock;
    QTimer m_beat;
    qint64 m_lastBeat = -1;
    qint64 m_lastFrame = -1;
    std::vector<double> m_lateness;
    std::vector<double> m_frames;
    QMetaObject::Connection m_frameConnection;
    bool m_period = false;
};

// SessionProbe (a context property): what the shim's session watch told (Appendix M "App sessions"),
// for tst_app_session.
class SessionProbe : public QObject
{
    Q_OBJECT

public:
    static void input() { ++s_inputs; }
    static void qmlFile(const QString &url)
    {
        QMutexLocker lock(&s_mutex);
        s_files.append(url);
    }
    Q_INVOKABLE void watchInput() const { lilshim::watchFirstInput(&SessionProbe::input); }
    Q_INVOKABLE int inputs() const { return s_inputs.load(); }
    // How many times a file of this name was told.
    Q_INVOKABLE int loaded(const QString &name) const
    {
        QMutexLocker lock(&s_mutex);
        return int(std::count_if(s_files.cbegin(), s_files.cend(),
                                 [&](const QString &url) { return url.endsWith(QLatin1Char('/') + name); }));
    }

private:
    static inline std::atomic<int> s_inputs{0};
    static inline QMutex s_mutex;
    static inline QStringList s_files;
};

// StallReports (a context property): the stall watchdog's frozen-interface reports and heartbeats,
// made as lil-image makes them (lilshim::setStallReporter to lil_qt::report_ui_frozen and
// lilshim::setStallHeartbeat to lil_qt::report_frozen_heartbeat, which here, with no core
// session, drop each and count it), so tst_frozen_report can count them while the GUI thread is
// still blocked. setFrozenAfterMs is the shim's test seam for the threshold (the product's is
// 5 s); watchStep runs the watcher's decision (lilshim::watchStep) on given times.
class StallReports : public QObject
{
    Q_OBJECT

public:
    // The reporter, on the watchdog's thread.
    static void report(qint64 stalledMs)
    {
        s_lastAtMs.store(QDateTime::currentMSecsSinceEpoch());
        s_lastMs.store(stalledMs);
        ++s_count;
        lil_qt::report_ui_frozen(std::uint64_t(stalledMs));
    }

    // The heartbeat, on the watchdog's thread.
    static void heartbeat()
    {
        ++s_heartbeats;
        lil_qt::report_frozen_heartbeat();
    }

    Q_INVOKABLE void setFrozenAfterMs(int ms) const { lilshim::setFrozenAfterMsForTests(ms); }

    // {count, lastAtMs: when the last was made (ms since the epoch, as Date.now()), lastMs: how
    // long the GUI thread had been stuck then, heartbeats}.
    Q_INVOKABLE QVariantMap reports() const
    {
        return {{QStringLiteral("count"), s_count.load()},
                {QStringLiteral("lastAtMs"), double(s_lastAtMs.load())},
                {QStringLiteral("lastMs"), double(s_lastMs.load())},
                {QStringLiteral("heartbeats"), s_heartbeats.load()}};
    }

    // One pass of lilshim::watchStep: `state` {lastLoopMs, originMs, reportedFor,
    // lastHeartbeatMs} in, {report, stalledMs, heartbeat, state} out (`state` with lastLoopMs
    // set to nowMs, as the watcher sets it when the pass ends).
    Q_INVOKABLE QVariantMap watchStep(const QVariantMap &state, double nowMs, double beatMs,
                                      double frozenAfterMs, double heartbeatMs) const
    {
        lilshim::WatchState s;
        s.lastLoopMs = qint64(state.value(QStringLiteral("lastLoopMs")).toDouble());
        s.originMs = qint64(state.value(QStringLiteral("originMs"), -1).toDouble());
        s.reportedFor = qint64(state.value(QStringLiteral("reportedFor"), -1).toDouble());
        s.lastHeartbeatMs = qint64(state.value(QStringLiteral("lastHeartbeatMs"), -1).toDouble());
        const lilshim::WatchStep step =
            lilshim::watchStep(s, qint64(nowMs), qint64(beatMs), qint64(frozenAfterMs), qint64(heartbeatMs));
        s.lastLoopMs = qint64(nowMs);
        return {{QStringLiteral("report"), step.report},
                {QStringLiteral("stalledMs"), double(step.stalledMs)},
                {QStringLiteral("heartbeat"), step.heartbeat},
                {QStringLiteral("state"),
                 QVariantMap{{QStringLiteral("lastLoopMs"), double(s.lastLoopMs)},
                             {QStringLiteral("originMs"), double(s.originMs)},
                             {QStringLiteral("reportedFor"), double(s.reportedFor)},
                             {QStringLiteral("lastHeartbeatMs"), double(s.lastHeartbeatMs)}}}};
    }

private:
    static inline std::atomic<int> s_heartbeats{0};
    static inline std::atomic<int> s_count{0};
    static inline std::atomic<qint64> s_lastAtMs{0};
    static inline std::atomic<qint64> s_lastMs{0};
};

// TestLaunch (a context property): lil-image's own launch path for tst_launch (review I-5),
// on a test channel of the process's own. The second launch is this runner started again with
// `--forward-launch <rest>`, which runs lil_qt::boot_from and claim_instance as main.cpp's step
// 3b does and exits with their code (main, below). In untrusted mode every call is refused: a launch
// reaches another process (the second launch, and through the channel's pipe an instance that
// already runs).
class TestLaunch : public QObject
{
    Q_OBJECT

public:
    // A fresh test channel for this process and the launches it starts: its root under the
    // temporary folder, with roaming, local and profile.
    Q_INVOKABLE bool useTestChannel()
    {
        if (s_untrusted) {
            refuse("TestLaunch.useTestChannel");
            return false;
        }
        if (!m_root.isValid())
            return false;
        for (const char *dir : {"roaming", "local", "profile"})
            QDir().mkpath(m_root.filePath(QString::fromLatin1(dir)));
        qputenv("LIL_CHANNEL", QStringLiteral("test-qml%1").arg(QCoreApplication::applicationPid(), 0, 16).toUtf8());
        qputenv("LIL_TEST_ROOT", QDir::toNativeSeparators(m_root.path()).toUtf8());
        return true;
    }

    // This process claims the app's pipe: -1 when it is the instance (main.cpp's step 3b).
    Q_INVOKABLE int claim(const QString &rest)
    {
        if (s_untrusted) {
            refuse("TestLaunch.claim");
            return 2;
        }
        const QByteArray line = ("\"tst\" " + rest).toUtf8();
        const lil_qt::QtBoot plan = lil_qt::boot_from(rust::Str(line.constData(), size_t(line.size())));
        if (!plan.refused.empty())
            return 2;
        return lil_qt::claim_instance();
    }

    // Launches go to `window` from now on (main.cpp, once its window is loaded).
    Q_INVOKABLE void deliverTo(QObject *window)
    {
        if (s_untrusted) {
            refuse("TestLaunch.deliverTo");
            return;
        }
        lil_qt::deliverLaunchesTo(window);
        lil_qt::launches_ready();
    }

    // A second launch with the command line's rest `rest`: its exit code.
    Q_INVOKABLE int secondLaunch(const QString &rest) const
    {
        if (s_untrusted) {
            refuse("TestLaunch.secondLaunch", QStringLiteral("no process was started"));
            return -1;
        }
        return QProcess::execute(QCoreApplication::applicationFilePath(), {QStringLiteral("--forward-launch"), rest});
    }

    // The instance's end (main.cpp, after the event loop).
    Q_INVOKABLE void release()
    {
        if (s_untrusted) {
            refuse("TestLaunch.release");
            return;
        }
        lil_qt::deliverLaunchesTo(nullptr);
        lil_qt::release_instance();
    }

private:
    QTemporaryDir m_root;
};

// TestInput (a context property): input that reaches a control the way it does in the app, with no
// window on screen (tst_confirmations, tst_cap_prompt).
class TestInput : public QObject
{
    Q_OBJECT

public:
    // What UI Automation's Invoke does (QWindowsUiaInvokeProvider::Invoke): false when `item` has
    // no press action.
    Q_INVOKABLE bool accessiblePress(QObject *item) const
    {
        QAccessibleInterface *iface = QAccessible::queryAccessibleInterface(item);
        QAccessibleActionInterface *actions = iface ? iface->actionInterface() : nullptr;
        if (!actions || !actions->actionNames().contains(QAccessibleActionInterface::pressAction()))
            return false;
        actions->doAction(QAccessibleActionInterface::pressAction());
        return true;
    }

    // A key's auto-repeat press, as a key held down makes.
    Q_INVOKABLE void keyRepeat(QObject *window, int key) const
    {
        QKeyEvent event(QEvent::KeyPress, key, Qt::NoModifier, QString(), true);
        QCoreApplication::sendEvent(window, &event);
    }

    // What Windows' Shift+F10 gives the app: Qt's key mapper doesn't make it a key press (no shortcut
    // asks for Shift+F10), so DefWindowProc sends WM_CONTEXTMENU, which Qt hands the window as a
    // keyboard context menu event at (0, 0) (QWindowsContext::handleContextMenuEvent, then
    // QGuiApplicationPrivate::processContextMenuEvent).
    Q_INVOKABLE void keyboardContextMenu(QObject *window) const
    {
        QContextMenuEvent event(QContextMenuEvent::Keyboard, QPoint(0, 0), QPoint(0, 0), Qt::ShiftModifier);
        QCoreApplication::sendEvent(window, &event);
    }

    // One Windows message to `window`, as the app's native event filters see it (the event
    // dispatcher's filters, which see a posted key message before it is dispatched and a sent
    // WM_CONTEXTMENU in the window procedure): whether a filter took it, so that neither Qt nor
    // DefWindowProc gets it. Nothing is dispatched. `lParam` -1 is a keyboard WM_CONTEXTMENU's.
    // A key message comes with no result pointer, as QEventDispatcherWin32::processEvents gives
    // it (qeventdispatcher_win.cpp: filterNativeEvent(..., &msg, 0)); a sent message with one, as
    // QWindowsContext::filterNativeEvent gives it.
    Q_INVOKABLE bool nativeMessage(QObject *window, int message, int wParam, int lParam) const
    {
        auto *w = qobject_cast<QWindow *>(window);
        MSG msg{};
        msg.hwnd = w ? reinterpret_cast<HWND>(w->winId()) : nullptr;
        msg.message = UINT(message);
        msg.wParam = WPARAM(wParam);
        msg.lParam = LPARAM(lParam);
        qintptr result = 0;
        QAbstractEventDispatcher *dispatcher = QAbstractEventDispatcher::instance();
        const bool posted = message >= WM_KEYFIRST && message <= WM_KEYLAST;
        return dispatcher
               && dispatcher->filterNativeEvent(QByteArrayLiteral("windows_generic_MSG"), &msg, posted ? nullptr : &result);
    }

    // Posts a move, a press and a release to a hidden window of this thread. Nothing shows, and
    // the event dispatcher takes them as it takes a program's PostMessage to the app's window.
    Q_INVOKABLE bool postClickToHiddenWindow() const
    {
        const HWND hidden = hiddenWindow();
        return hidden && PostMessageW(hidden, WM_MOUSEMOVE, 0, 0) && PostMessageW(hidden, WM_LBUTTONDOWN, MK_LBUTTON, 0)
               && PostMessageW(hidden, WM_LBUTTONUP, 0, 0);
    }

    // Sends a press and a release to that window from another thread, as another program's
    // SendMessage does. It returns at once: this thread answers them from its event loop.
    Q_INVOKABLE bool sendClickFromAnotherThread() const
    {
        const HWND hidden = hiddenWindow();
        if (!hidden)
            return false;
        std::thread([hidden] {
            SendMessageW(hidden, WM_LBUTTONDOWN, MK_LBUTTON, 0);
            SendMessageW(hidden, WM_LBUTTONUP, 0, 0);
        }).detach();
        return true;
    }

    // How many event filters the application has (tst_note_picker): the live ones in its own
    // list, so a filter left installed shows.
    Q_INVOKABLE int appEventFilterCount() const
    {
        const QObjectPrivate *d = QObjectPrivate::get(QCoreApplication::instance());
        if (!d->extraData)
            return 0;
        int n = 0;
        for (const QPointer<QObject> &filter : d->extraData->eventFilters) {
            if (filter)
                ++n;
        }
        return n;
    }

    // `window` (a QQuickWindow) grabbed offscreen with grabWindow(), cropped at `rect` (device
    // pixels: {x, y, width, height}) (tst_note_picker): {imageWidth, imageHeight, imageDpr (the
    // picture's own ratio), width, height, argb: [a QRgb per pixel, row by row]}.
    Q_INVOKABLE QVariantMap grabCrop(QObject *window, const QVariantMap &rect) const
    {
        auto *quick = qobject_cast<QQuickWindow *>(window);
        if (!quick)
            return {};
        const QImage image = quick->grabWindow();
        const QRect r(rect.value(QStringLiteral("x")).toInt(), rect.value(QStringLiteral("y")).toInt(),
                      rect.value(QStringLiteral("width")).toInt(), rect.value(QStringLiteral("height")).toInt());
        const QImage crop = image.copy(r).convertToFormat(QImage::Format_ARGB32);
        QVariantList argb;
        argb.reserve(qsizetype(crop.width()) * crop.height());
        for (int y = 0; y < crop.height(); ++y) {
            for (int x = 0; x < crop.width(); ++x)
                argb.append(uint(crop.pixel(x, y)));
        }
        return {{QStringLiteral("imageWidth"), image.width()},
                {QStringLiteral("imageHeight"), image.height()},
                {QStringLiteral("imageDpr"), image.devicePixelRatio()},
                {QStringLiteral("width"), crop.width()},
                {QStringLiteral("height"), crop.height()},
                {QStringLiteral("argb"), argb}};
    }

private:
    // A window of this thread, never shown.
    static HWND hiddenWindow()
    {
        static const HWND hidden = [] {
            WNDCLASSW cls{};
            cls.lpfnWndProc = DefWindowProcW;
            cls.lpszClassName = L"LILITH-test-hidden";
            RegisterClassW(&cls);
            return CreateWindowExW(0, cls.lpszClassName, L"", 0, 0, 0, 10, 10, nullptr, nullptr, nullptr, nullptr);
        }();
        return hidden;
    }
};

// The export sink, as lil-image sets it (tst_clipboard's lazy file URL).
QString toExport(const QString &token)
{
    const QByteArray utf8 = token.toUtf8();
    const rust::String path = lil_qt::export_file(rust::Str(utf8.constData(), size_t(utf8.size())));
    return QString::fromUtf8(path.data(), qsizetype(path.size()));
}

class Setup : public QObject
{
    Q_OBJECT

public:
    // TestFiles' temporary folder.
    QString filesRoot() const { return m_files.root(); }

public slots:
    void applicationAvailable()
    {
        if (s_untrusted) {
            for (const char *scheme : s_inertSchemes)
                QDesktopServices::setUrlHandler(QString::fromLatin1(scheme), &m_inert, "open");
        }
        QCoreApplication::setOrganizationName(QStringLiteral("LILITH-qmltest"));
        QCoreApplication::setApplicationName(QStringLiteral("image"));
        // The writable locations (the WebEngine profile, the QML cache) move to Qt's test
        // folders, away from the channels' own data folders.
        QStandardPaths::setTestModeEnabled(true);
        KDDockWidgets::initFrontend(KDDockWidgets::FrontendType::QtQuick);
        lilshim::DockFactory::install();
        lilshim::installContextMenuKey();
        lil_qt::setPreviewSink(&lilshim::putPreviewFrame, &lilshim::dropPreviewFrame);
        lilshim::setExportSink(&toExport);
        // As lil-image does: the stall watchdog's frozen-interface reports (tst_frozen_report).
        lilshim::setStallReporter(&StallReports::report);
        lilshim::setStallHeartbeat(&StallReports::heartbeat);
        // tst_real_core (crates/lil-qt/tests/qml_real_core.rs starts this runner as lil-image.exe,
        // beside a test channel's lil-core.exe): the Core singleton connects to that channel's core
        // as lil-image's does, before the QML engine makes it. No other test sets this.
        if (qEnvironmentVariableIsSet("LIL_QML_REAL_CORE")) {
            const rust::String why = lil_qt::serve_core();
            if (!why.empty())
                qWarning("serve_core: %s", std::string(why).c_str());
        }
    }

    void qmlEngineAvailable(QQmlEngine *engine)
    {
        lilshim::watchQmlFiles(engine, &SessionProbe::qmlFile);
        KDDockWidgets::QtQuick::Platform::instance()->setQmlEngine(engine);
        engine->setNetworkAccessManagerFactory(&m_nam);
        if (s_untrusted)
            engine->setOfflineStoragePath(m_files.root() + QStringLiteral("/offline-storage"));
        // Lilith.Web is a dynamic module in <bin>/Lilith/Web, beside this executable.
        engine->addImportPath(QCoreApplication::applicationDirPath());
        engine->addImageProvider(QStringLiteral("lilpreview"), new lilshim::PreviewProvider);
        engine->rootContext()->setContextProperty(QStringLiteral("BridgeHook"), new BridgeHook(engine));
        engine->rootContext()->setContextProperty(QStringLiteral("TestFiles"), &m_files);
        engine->rootContext()->setContextProperty(QStringLiteral("TestLaunch"), &m_launch);
        engine->rootContext()->setContextProperty(QStringLiteral("TestInput"), &m_input);
        engine->rootContext()->setContextProperty(QStringLiteral("BenchProbe"), &m_probe);
        engine->rootContext()->setContextProperty(QStringLiteral("BenchPump"), &m_pump);
        engine->rootContext()->setContextProperty(QStringLiteral("StallReports"), &m_stallReports);
        engine->rootContext()->setContextProperty(QStringLiteral("SessionProbe"), &m_sessionProbe);
        // The theme's bundled face as the application font, as lil-image sets it.
        if (QObject *theme = engine->singletonInstance<QObject *>("Lilith.UiKit", "Theme"))
            lilshim::applyThemeFont(theme->property("fontFamily").toString());
    }

private:
    TestFiles m_files;
    TestLaunch m_launch;
    TestInput m_input;
    BenchProbe m_probe;
    BenchPump m_pump;
    StallReports m_stallReports;
    SessionProbe m_sessionProbe;
    CountingNamFactory m_nam;
    InertUrlHandler m_inert;
};

// APP-137: set before the application object, which quick_test_main_with_setup creates, so
// WebEngine can load later through a Loader.
static const bool s_shareContexts = [] {
    QCoreApplication::setAttribute(Qt::AA_ShareOpenGLContexts);
    return true;
}();

// QUICK_TEST_MAIN_WITH_SETUP's main, with tst_launch's second launch first: `--forward-launch
// <rest>` runs lil-image's step 3b on the command line `"tst" <rest>`, before any Qt object, and
// exits with its code (3 when it became the instance instead, which that test never wants).
int main(int argc, char **argv)
{
    // Untrusted mode (s_untrusted, above), read once, before anything else.
    s_untrusted = qEnvironmentVariableIsSet("LIL_UNTRUSTED_QML");
    if (s_untrusted) {
        if (argc >= 2 && std::strcmp(argv[1], "--forward-launch") == 0)
            return 2;
        qunsetenv("QML_XHR_ALLOW_FILE_READ");
        qunsetenv("QML_XHR_ALLOW_FILE_WRITE");
        if (!qEnvironmentVariable("QT_QPA_PLATFORM").startsWith(QLatin1String("offscreen")))
            qputenv("QT_QPA_PLATFORM", "offscreen");
    }
    if (argc >= 2 && std::strcmp(argv[1], "--forward-launch") == 0) {
        const std::string line = std::string("\"tst\" ") + (argc >= 3 ? argv[2] : "");
        const lil_qt::QtBoot plan = lil_qt::boot_from(rust::Str(line.data(), line.size()));
        if (!plan.refused.empty())
            return 2;
        const int code = lil_qt::claim_instance();
        return code >= 0 ? code : 3;
    }
    // As lil-image does (lil_qt::qt_env_to_clear): QML's local time is Windows', whatever TZ the
    // shell that started the tests has.
    qunsetenv("TZ");
    // "Try this build" only records what it would start: no test starts an app. Its tried roots
    // go in this runner's own temporary folder, never in the real one, where the owner's are.
    QTemporaryDir triedRoots;
    if (!triedRoots.isValid())
        return 1;
    const QByteArray triedFolder = QDir::toNativeSeparators(triedRoots.path()).toUtf8();
    lil_qt::record_tried_starts(rust::Str(triedFolder.constData(), size_t(triedFolder.size())));
    Setup setup;
    if (s_untrusted) {
        // Writes: TestFiles' temporary folder and the build output folders; reads: those and the
        // worktree. A folder that can't be resolved is left out.
        QStringList writable{setup.filesRoot(), qEnvironmentVariable("LIL_GRAB_DIR"),
                             qEnvironmentVariable("LIL_GRAB_DEFAULT_DIR")};
        for (const QString &dir : writable) {
            const QString resolved = resolvedPath(dir);
            if (!resolved.isEmpty())
                s_writableRoots.append(resolved);
        }
        s_readableRoots = s_writableRoots;
        const QString worktree = resolvedPath(QStringLiteral(LIL_SOURCE_DIR));
        if (!worktree.isEmpty())
            s_readableRoots.append(worktree);
    }
    const int rc = quick_test_main_with_setup(argc, argv, "lil_ui_kit", nullptr, &setup);
    // As lil-image does after its event loop.
    lil_qt::wait_for_exports();
    return rc;
}

#include "main.moc"
