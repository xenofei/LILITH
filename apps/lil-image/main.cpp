// lil-image.exe, the image app (APP-001). Rust settles the start before Qt is initialised
// (lil_qt::boot), and Qt sees only what the plan hands it (Checkpoint A I-3, as ruled at review).
// Every failure below is a refusal: exit 2, before the application object exists.
//   0. DLL searches are locked to this exe's folder and System32 (SetDefaultDllDirectories, and
//      SetDllDirectoryW(L"") takes the current folder out), so a DLL planted on PATH or in the
//      current folder never loads, whatever name Qt or a driver asks for (opengl32sw.dll, say).
//   1. lil_qt::boot() reads the raw command line (P4a-R3) and refuses anything but its grammar
//      (lil_qt::args: the switches and one link or file). It also refuses a start without an
//      absolute exe folder.
//   2. The variables that choose where Qt, QML, the scene graph, WebEngine or the Vulkan loader
//      load code, QML or data from, which exe WebEngine starts, or that open debugging, all names
//      under their prefixes (lil_qt::qt_env_to_clear), are removed from the process environment,
//      and checked gone. So is TZ: QML's local time must be the calendar the core and the bridge
//      use, Windows' (CORE-012).
//   3. The names (the caches and the WebEngine profile follow them), AA_ShareOpenGLContexts
//      (APP-137) and the library path (this exe's folder only) are set; qt.conf beside the exe
//      pins Qt's other folders to it.
//   3b. lil_qt::claim_instance() (APP-013, APP-014), once the environment is clean and the log
//      has started: a second launch hands its arguments to the running instance and exits 0
//      here, and a toast's Deny with no window is sent and exits 0 here (P4a-R9); otherwise this
//      process serves the app's pipe (or the confirm window's, P4a-R11).
//   4. QGuiApplication is built from the program name alone: no Qt option reaches it.
// "Before Qt is initialised", not "before any Qt code": Qt's DLLs run their own static
// initialisers when the process loads them, before main, and this file's Q_IMPORT_QML_PLUGIN
// lines and cxx-qt's generated initialisers run before main too. They only register plugin and
// type functions and read no environment variable; a static initialiser that reads one must not
// be added.
// So it runs from a deploy folder (build/<preset>/deploy), never from bin/: its own folder is
// where Qt's platform plugin must be.
//
// Logs (ARCH-117, ARCH-119): once the environment is clean, lil_qt::init_logs starts the app's
// log, <logs dir>\lil-image.<date>.log, with the panic hook; every line of the Qt log bridge, Qt's
// own messages among them (with their qt_category), goes there as well as to stderr.
// The core session (APP-024): lil_qt::serve_core makes the QML singleton Core connect as
// ui:image, starting a core if none runs, and the engine makes Core at once. Under --smoke-exit
// Core is made without a session, so it starts no core: the deploy check measures the start
// and reads the `core_object` line, which says the deployed Lilith.Core module loaded.
// The shell (APP-001, P4a-R16): ShellWindow gets Core, the app's state folder
// (lil_qt::app_state_dir), where it restores and saves its layout, and the shared panels' state
// folder (lil_qt::shared_state_dir, Appendix J "Shared panels keep one state"), where the Asset
// browser's and the Jobs panel's state live for every app. The GUI-thread stall watchdog
// logs stalls once the window is interactive (lilshim/StallWatchdog.h), and reports a frozen
// interface, and the detector's heartbeat, to the core through lil_qt's session, from its own
// thread (lil_qt::report_ui_frozen, lil_qt::report_frozen_heartbeat; Appendix M "App reports");
// the font database is filled off the GUI thread.
//
// Launches (P4a-R21): this start's own and each forwarded one reach ShellWindow.handleLaunchJson
// through lil_qt::deliverLaunchesTo once the window is loaded. Once the event loop has ended,
// lil_qt::release_instance stops taking launches (a new one becomes the instance itself) before
// the window goes, and starts again any the window never took.
//
// The confirm window (APP-048, P4a-R11): a confirm-window start (--confirm, a confirm/ link with no
// app running) loads ConfirmWindow, not the shell, without the app's state folder: "LILITH — Confirm".
//
// Switches: --no-activate shows the window without taking the focus (its taskbar button
// flashes); --smoke-exit quits with 0 once the first frame is shown and the event loop has gone
// idle (tools/deploy/check-deploy.ps1). The log bridge writes `first_frame` and `interactive` as
// JSON lines on stderr (APP-136). Under --smoke-exit the `start` line also says whether the DLL
// search can still find `lil-search-probe.dll` (searched by bare name and mapped as data, never
// run), which the deploy check plants on PATH and in the current folder.
#include "lilshim/Activation.h"
#include "lilshim/ContextMenuKey.h"
#include "lilshim/DockFactory.h"
#include "lilshim/ExportSink.h"
#include "lilshim/Fonts.h"
#include "lilshim/LogBridge.h"
#include "lilshim/PreviewProvider.h"
#include "lilshim/QmlTimerWatch.h"
#include "lilshim/SessionWatch.h"
#include "lilshim/StallWatchdog.h"

#include "lil_qt/src/qt/boot.cxxqt.h"
#include "lil_qt/src/qt/launch_sink.h"
#include "lil_qt/src/qt/layout.cxxqt.h"
#include "lil_qt/src/qt/mod.cxxqt.h"
#include "lil_qt/src/qt/preview_sink.h"

#include <kddockwidgets/Config.h>
#include <kddockwidgets/qtquick/Platform.h>

#include <QAbstractEventDispatcher>
#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonObject>
#include <QQmlApplicationEngine>
#include <QQuickWindow>
#include <QSGRendererInterface>
#include <QTimer>
#include <QtQml/qqmlextensionplugin.h>

#include <atomic>
#include <cstdio>
#include <string>
#include <vector>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#  define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#ifdef QT_QML_DEBUG
#  error "QML debugging stays off in lil-image (Checkpoint A I-3)"
#endif

Q_IMPORT_QML_PLUGIN(Lilith_UiKitPlugin)
Q_IMPORT_QML_PLUGIN(Lilith_ShimPlugin)

namespace {

int refuse(const char *why)
{
    std::fprintf(stderr, "%s\n", why);
    return 2;
}

// Removes `name` from the CRT's tables (which Qt's qgetenv reads) and from the process
// environment (which child processes such as QtWebEngineProcess inherit). True only when both
// no longer have it.
bool clearVariable(const std::string &name)
{
    const int len = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, name.c_str(), -1, nullptr, 0);
    if (len <= 1)
        return false;
    std::wstring wide(size_t(len), L'\0');
    if (MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, name.c_str(), -1, wide.data(), len) != len)
        return false;
    if (_wputenv_s(wide.c_str(), L"") != 0)
        return false;
    size_t crtSize = 0;
    _wgetenv_s(&crtSize, nullptr, 0, wide.c_str());
    SetLastError(ERROR_SUCCESS);
    const DWORD processSize = GetEnvironmentVariableW(wide.c_str(), nullptr, 0);
    return crtSize == 0 && processSize == 0 && GetLastError() == ERROR_ENVVAR_NOT_FOUND;
}

QString fromRust(const rust::String &s)
{
    return QString::fromUtf8(s.data(), qsizetype(s.size()));
}

// The log bridge's sink: each line into the app's log (lil_qt::log_line), which reports a Qt
// message of warning level or above as ui.qt_warning (QA-118).
void toAppLog(const char *line, qsizetype size)
{
    lil_qt::log_line(rust::Str(line, size_t(size)));
}

// The export sink: the exported copy behind a Copy's or a drag's token (lil_qt::export_file).
QString toExport(const QString &token)
{
    const QByteArray utf8 = token.toUtf8();
    return fromRust(lil_qt::export_file(rust::Str(utf8.constData(), size_t(utf8.size()))));
}

// The stall watchdog's reporter, on its watcher thread: the frozen interface's report, queued on
// lil_qt's session (lil_qt::report_ui_frozen), which returns at once.
void toFrozenReport(qint64 stalledMs)
{
    lil_qt::report_ui_frozen(std::uint64_t(stalledMs));
}

// The stall watchdog's heartbeat, on its watcher thread, queued the same way.
void toFrozenHeartbeat()
{
    lil_qt::report_frozen_heartbeat();
}

// The QML files the engine loads, for this session's good runs (lil_qt::note_qml_file).
void toQmlFile(const QString &url)
{
    const QByteArray utf8 = url.toUtf8();
    lil_qt::note_qml_file(rust::Str(utf8.constData(), size_t(utf8.size())));
}

QString graphicsApiName(QQuickWindow *window)
{
    const QSGRendererInterface *ri = window->rendererInterface();
    switch (ri ? ri->graphicsApi() : QSGRendererInterface::Unknown) {
    case QSGRendererInterface::Direct3D11: return QStringLiteral("d3d11");
    case QSGRendererInterface::Direct3D12: return QStringLiteral("d3d12");
    case QSGRendererInterface::OpenGL: return QStringLiteral("opengl");
    case QSGRendererInterface::Vulkan: return QStringLiteral("vulkan");
    case QSGRendererInterface::Software: return QStringLiteral("software");
    default: return QStringLiteral("other");
    }
}

} // namespace

int main(int, char **)
{
    // 0. DLL searches: this exe's folder and System32 only.
    if (!SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32)
        || !SetDllDirectoryW(L""))
        return refuse("LILITH didn't start: it couldn't restrict where DLLs load from.");

    // 1. The plan, before Qt is initialised.
    const lil_qt::QtBoot plan = lil_qt::boot();
    if (!plan.refused.empty())
        return refuse(std::string(plan.refused).c_str());

    // 2. The environment Qt, WebEngine and the Vulkan loader would read.
    for (const rust::String &name : plan.clear_env) {
        if (!clearVariable(std::string(name)))
            return refuse("LILITH didn't start: an environment variable Qt reads couldn't be cleared.");
    }

    // The app's log, now that nothing it reads can be redirected.
    const rust::String logsFailed = lil_qt::init_logs();
    if (!logsFailed.empty())
        std::fprintf(stderr, "LILITH's log didn't start: %s\n", std::string(logsFailed).c_str());

    // 3b. One instance: a launch handed to the running one ends here, before Qt.
    const int handedOver = lil_qt::claim_instance();
    if (handedOver >= 0)
        return handedOver;

    // 3. Names, attributes and the library path, before the application object exists.
    QCoreApplication::setOrganizationName(fromRust(plan.org));
    QCoreApplication::setApplicationName(fromRust(plan.app));
    QCoreApplication::setAttribute(Qt::AA_ShareOpenGLContexts);
    QCoreApplication::setLibraryPaths({fromRust(plan.app_dir)});

    // 4. Qt's argv: the program name alone. It outlives the application object.
    std::vector<std::string> qtArgs;
    for (const rust::String &arg : plan.qt_args)
        qtArgs.emplace_back(arg);
    std::vector<char *> qtArgv;
    for (std::string &arg : qtArgs)
        qtArgv.push_back(arg.data());
    qtArgv.push_back(nullptr);
    int qtArgc = int(qtArgs.size());
    QGuiApplication app(qtArgc, qtArgv.data());

    lilshim::installLogBridge();
    lilshim::setLogSink(&toAppLog);
    // The font database, filled off the GUI thread before the first show (spike 10 §8,
    // follow-up 4).
    lilshim::warmFonts();
    // env_left: what step 2 left of the cleared variables (none); the deploy check reads it,
    // with the platform, the import paths and the first frame's graphics API.
    QJsonArray envLeft;
    for (const rust::String &name : lil_qt::env_left())
        envLeft.append(fromRust(name));
    QJsonObject startFields{{"qt_version", QString::fromLatin1(qVersion())},
                            {"platform", QGuiApplication::platformName()},
                            {"env_left", envLeft},
                            {"no_activate", plan.no_activate},
                            {"smoke_exit", plan.smoke_exit}};
    if (plan.smoke_exit) {
        // Step 0's check: a bare-name search for the deploy check's probe, mapped as data only.
        HMODULE probe = LoadLibraryExW(L"lil-search-probe.dll", nullptr, LOAD_LIBRARY_AS_DATAFILE);
        startFields.insert(QStringLiteral("search_probe_found"), probe != nullptr);
        if (probe)
            FreeLibrary(probe);
    }
    lilshim::logEvent(QStringLiteral("start"), startFields);

    KDDockWidgets::initFrontend(KDDockWidgets::FrontendType::QtQuick);
    lilshim::DockFactory::install();
    // Shift+F10 opens what the Menu key opens (Windows sends it as a context menu event).
    lilshim::installContextMenuKey();
    // Task 38, part 5 (log-only): a 1 s C++ heartbeat that logs qml_timer_stall when the shell's
    // 1 s QML Timer falls more than 3 s behind it, and qml_timer_resumed when it beats again.
    lilshim::startQmlTimerWatch();

    // Live previews (APP-031): the bridge's frames go to the shim's provider, before the session
    // starts.
    lil_qt::setPreviewSink(&lilshim::putPreviewFrame, &lilshim::dropPreviewFrame);
    // Copy and drag-out (APP-070): the lazy file URL's copy is made by lil_qt.
    lilshim::setExportSink(&toExport);
    // A frozen interface (Appendix M "App reports"): the stall watchdog's report goes to the core.
    lilshim::setStallReporter(&toFrozenReport);
    lilshim::setStallHeartbeat(&toFrozenHeartbeat);

    // The engine's warnings (QQmlEngine::warnings) reach the log bridge's handler with their file
    // and line, as outputWarningsToStandardError (on by default) has it, so each is reported once
    // there (QA-118) and nothing else listens for them.
    QQmlApplicationEngine engine;
    // What this session runs, for the good runs of the app's own findings (Appendix M "App
    // sessions"): the files it loads and, below, that its shell was shown and took input.
    lilshim::watchQmlFiles(&engine, &toQmlFile);
    lilshim::watchFirstInput(&lil_qt::note_first_input);
    engine.addImageProvider(QStringLiteral("lilpreview"), new lilshim::PreviewProvider);
    lilshim::logEvent(QStringLiteral("qml_import_paths"),
                      {{"paths", QJsonArray::fromStringList(engine.importPathList())}});
    KDDockWidgets::QtQuick::Platform::instance()->setQmlEngine(&engine);

    // The core session: Core is made now, connected, rather than when QML first reads it.
    if (!plan.smoke_exit) {
        const rust::String why = lil_qt::serve_core();
        if (!why.empty())
            lilshim::logEvent(QStringLiteral("error"), {{"what", "no core session"}, {"why", fromRust(why)}});
    }
    // The theme's face, bundled, as the application font (APP-012), before anything is laid
    // out; if it fails to load, the system UI font, and the failure is logged.
    if (QObject *theme = engine.singletonInstance<QObject *>("Lilith.UiKit", "Theme"))
        lilshim::applyThemeFont(theme->property("fontFamily").toString());
    QObject *core = engine.singletonInstance<QObject *>("Lilith.Core", "Core");
    lilshim::logEvent(QStringLiteral("core_object"), {{"loaded", core != nullptr}});
    // The shell takes the core, the app's state folder, where its layout lives (P4a-R16), and the
    // shared panels' state folder; under --smoke-exit neither, so the deploy check neither reads
    // nor writes any state. A confirm-window start doesn't own the app's state, and has no shell.
    if (plan.confirm_mode) {
        engine.setInitialProperties({{QStringLiteral("core"), QVariant::fromValue(core)}});
    } else {
        const QString stateDir = plan.smoke_exit ? QString() : fromRust(lil_qt::app_state_dir());
        const QString sharedStateDir = plan.smoke_exit ? QString() : fromRust(lil_qt::shared_state_dir());
        engine.setInitialProperties({{QStringLiteral("core"), QVariant::fromValue(core)},
                                     {QStringLiteral("stateDir"), stateDir},
                                     {QStringLiteral("sharedStateDir"), sharedStateDir}});
    }
    const char *const windowType = plan.confirm_mode ? "ConfirmWindow" : "ShellWindow";
    engine.loadFromModule("Lilith.UiKit", windowType);
    auto *window = engine.rootObjects().isEmpty()
                       ? nullptr
                       : qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst());
    if (!window) {
        lilshim::logEvent(QStringLiteral("error"), {{"what", QString::fromLatin1(windowType) + " failed to load"}});
        // The instance ends as it would after the event loop: what it took starts again.
        lil_qt::release_instance();
        return 1;
    }

    // --smoke-exit quits once both have been logged.
    static std::atomic<int> seen{0};
    const bool smokeExit = plan.smoke_exit;
    auto reached = [smokeExit, &app] {
        if (++seen == 2 && smokeExit)
            QMetaObject::invokeMethod(&app, [] { QCoreApplication::exit(0); }, Qt::QueuedConnection);
    };

    // first_frame: the window's first frameSwapped (render thread).
    auto *frameOnce = new QMetaObject::Connection;
    const bool shell = !plan.confirm_mode;
    *frameOnce = QObject::connect(window, &QQuickWindow::frameSwapped, window, [frameOnce, reached, window, shell] {
        QObject::disconnect(*frameOnce);
        delete frameOnce;
        const double ms = lilshim::msSinceProcessStart();
        lilshim::logEvent(QStringLiteral("first_frame"),
                          {{"ms", ms}, {"graphics_api", graphicsApiName(window)}});
        lil_qt::note_start_time("first_frame", ms);
        if (shell)
            lil_qt::note_window_shown();
        reached();
    }, Qt::DirectConnection);

    lilshim::activate(window, !plan.no_activate);

    // Launches: this start's own, then each a second launch hands over (P4a-R21).
    lil_qt::deliverLaunchesTo(window);
    lil_qt::launches_ready();

    // interactive: the first time the event loop goes idle after the window was shown.
    auto *idleOnce = new QMetaObject::Connection;
    *idleOnce = QObject::connect(QAbstractEventDispatcher::instance(), &QAbstractEventDispatcher::aboutToBlock,
                                 &app, [idleOnce, reached] {
        QObject::disconnect(*idleOnce);
        delete idleOnce;
        // APP-137: WebEngine isn't in the process at this point.
        const double ms = lilshim::msSinceProcessStart();
        lilshim::logEvent(QStringLiteral("interactive"),
                          {{"ms", ms},
                           {"webengine_loaded", lilshim::isModuleLoaded(QStringLiteral("Qt6WebEngineCore.dll"))}});
        lil_qt::note_start_time("interactive", ms);
        // The GUI-thread stall watchdog (spike 10 §8, follow-up 3), from here on: the start's own
        // loading isn't a stall.
        lilshim::startStallWatchdog();
        reached();
    });

    const int rc = app.exec();
    // No launch is taken from here on, before the window and the engine go.
    lil_qt::deliverLaunchesTo(nullptr);
    lil_qt::release_instance();
    // The core session ends now, not with the engine: while the exports finish, the core no longer
    // counts this app as running, so an agent's open_in gets the launch command, not a window
    // that's gone. Its end first gives the app's queued reports a short flush.
    if (core && !QMetaObject::invokeMethod(core, "endSession", Qt::DirectConnection))
        lilshim::logEvent(QStringLiteral("error"), {{"what", "endSession not invoked"}});
    // An export under way finishes, or at the limit stops and cleans up, before the process ends.
    lil_qt::wait_for_exports();
    // What the app couldn't report before its session ended (the exports' own reports among it)
    // waits in its local data for the next start, this session behind it.
    lil_qt::save_unsent_reports(rc == 0);
    lilshim::logEvent(QStringLiteral("exit"), {{"code", rc}});
    return rc;
}
