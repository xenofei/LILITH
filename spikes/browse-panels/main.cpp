// Browse-panels spike (plan 4c, Task 0). See docs/spikes/13-browse-panels.md §3.
//
//   --mode <m>      gen-thumbs | first-page | scroll | thumbs | memory | keys | drag | drag-selftest
//   --out <file>    the mode's JSON result
//   --log <file>    the log bridge's JSON lines (the app watchdog's events among them)
//   --thumbs <dir>  the generated 256 px PNGs (<dir>/<nnnnn>.png)
//   --count <n>     gen-thumbs: how many (default 10000)
//   --size <px>     tile size (96 or 256)
//   --reuse <0|1>   GridView.reuseItems
//   --cache <0|1>   GridView.cacheBuffer: 0 or one screen (the grid's height)
//   --runs <n>      first-page and thumbs: timed runs (default 20)
//   --seconds <s>   scroll and memory: how long the whole list takes to pass (default 60)
//   --file <path>   drag and drag-selftest: the file whose URL the drag offers
//   --delays <list> drag and drag-selftest: retrieveData's delays in ms (default 0,50,500)
//   --limit <s>     drag: the hard limit, after which the process ends itself (default 50)
//
// Every mode but gen-thumbs starts the app's stall watchdog (lilshim::startStallWatchdog, the
// shim's own code) with the log bridge's sink kept in memory for the checks.

#include "DragDriver.h"
#include "Probe.h"
#include "SpikeDrag.h"

#include "lilshim/Fonts.h"
#include "lilshim/LogBridge.h"
#include "lilshim/StallWatchdog.h"

#include <kddockwidgets/Config.h>
#include <kddockwidgets/qtquick/Platform.h>

#include <QCommandLineParser>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QLinearGradient>
#include <QMutex>
#include <QGuiApplication>
#include <QImage>
#include <QPainter>
#include <QQmlApplicationEngine>
#include <QThread>
#include <QUrl>

#include <atomic>
#include <chrono>
#include <cstdio>
#include <mutex>
#include <thread>
#include <vector>

#ifndef NOMINMAX
#  define NOMINMAX
#endif
#include <windows.h>

namespace {

QFile *g_logFile = nullptr;

void sink(const char *line, qsizetype size)
{
    probeKeepLogLine(line, size);
    if (g_logFile) {
        static QBasicMutex lock;
        const std::lock_guard<QBasicMutex> guard(lock);
        g_logFile->write(line, size);
        g_logFile->write("\n", 1);
        g_logFile->flush();
    }
}

// One 256 x 256 thumbnail: a gradient in the asset's hue with deterministic noise (so the PNG
// is about as large as a picture's), and a flat disc at the centre in Probe::thumbCenterColor(n),
// which S0.3's grab checks.
QImage thumbnail(int n)
{
    QImage img(256, 256, QImage::Format_RGB32);
    const int hue = (n * 137) % 360;
    QPainter p(&img);
    QLinearGradient g(0, 0, 256, 256);
    g.setColorAt(0, QColor::fromHsv(hue, 120, 200));
    g.setColorAt(1, QColor::fromHsv((hue + 60) % 360, 220, 90));
    p.fillRect(img.rect(), g);
    p.end();
    quint32 s = quint32(n) * 2654435761u + 12345u;
    for (int y = 0; y < 256; ++y) {
        auto *row = reinterpret_cast<QRgb *>(img.scanLine(y));
        for (int x = 0; x < 256; ++x) {
            s = s * 1664525u + 1013904223u;
            const int d = int((s >> 24) & 31) - 16;
            const QRgb c = row[x];
            row[x] = qRgb(qBound(0, qRed(c) + d, 255), qBound(0, qGreen(c) + d, 255), qBound(0, qBlue(c) + d, 255));
        }
    }
    QPainter q(&img);
    q.setRenderHint(QPainter::Antialiasing);
    q.setPen(Qt::NoPen);
    q.setBrush(Probe::thumbCenterColor(n));
    q.drawEllipse(QPointF(128, 128), 56, 56);
    q.end();
    return img;
}

int genThumbs(const QString &dir, int count)
{
    QDir().mkpath(dir);
    const QString done = QDir(dir).filePath(QStringLiteral("done-%1.txt").arg(count));
    if (QFile::exists(done)) {
        std::printf("gen-thumbs: %d already in place\n", count);
        return 0;
    }
    const auto started = std::chrono::steady_clock::now();
    std::atomic<int> next{0};
    std::atomic<int> failed{0};
    std::atomic<qint64> bytes{0};
    const int workers = std::max(1, std::min(8, int(std::thread::hardware_concurrency()) / 2));
    std::vector<std::thread> pool;
    for (int w = 0; w < workers; ++w) {
        pool.emplace_back([&] {
            for (int n = next++; n < count; n = next++) {
                const QString path = QDir(dir).filePath(QStringLiteral("%1.png").arg(n, 5, 10, QLatin1Char('0')));
                if (!thumbnail(n).save(path, "PNG"))
                    ++failed;
                else
                    bytes += QFileInfo(path).size();
            }
        });
    }
    for (auto &t : pool)
        t.join();
    const double s = std::chrono::duration<double>(std::chrono::steady_clock::now() - started).count();
    std::printf("gen-thumbs: %d PNGs, %.1f MiB, %d failed, %.1f s, %d workers\n", count,
                double(bytes.load()) / 1048576.0, failed.load(), s, workers);
    if (failed.load())
        return 1;
    QFile marker(done);
    if (marker.open(QIODevice::WriteOnly))
        marker.write(QByteArray::number(count));
    return 0;
}

} // namespace

int main(int argc, char *argv[])
{
    QCoreApplication::setOrganizationName(QStringLiteral("LILITH-spike"));
    QCoreApplication::setApplicationName(QStringLiteral("browse-panels"));
    QGuiApplication app(argc, argv);

    QCommandLineParser parser;
    parser.addHelpOption();
    const QCommandLineOption modeOpt(QStringLiteral("mode"), QStringLiteral("What to run."), QStringLiteral("m"));
    const QCommandLineOption outOpt(QStringLiteral("out"), QStringLiteral("JSON result."), QStringLiteral("file"));
    const QCommandLineOption logOpt(QStringLiteral("log"), QStringLiteral("Log lines."), QStringLiteral("file"));
    const QCommandLineOption thumbsOpt(QStringLiteral("thumbs"), QStringLiteral("Thumbnail folder."), QStringLiteral("dir"));
    const QCommandLineOption countOpt(QStringLiteral("count"), QStringLiteral("Thumbnails to make."), QStringLiteral("n"), QStringLiteral("10000"));
    const QCommandLineOption sizeOpt(QStringLiteral("size"), QStringLiteral("Tile size."), QStringLiteral("px"), QStringLiteral("96"));
    const QCommandLineOption reuseOpt(QStringLiteral("reuse"), QStringLiteral("reuseItems."), QStringLiteral("0|1"), QStringLiteral("1"));
    const QCommandLineOption cacheOpt(QStringLiteral("cache"), QStringLiteral("cacheBuffer screens."), QStringLiteral("0|1"), QStringLiteral("0"));
    const QCommandLineOption runsOpt(QStringLiteral("runs"), QStringLiteral("Timed runs."), QStringLiteral("n"), QStringLiteral("20"));
    const QCommandLineOption secondsOpt(QStringLiteral("seconds"), QStringLiteral("Scroll time."), QStringLiteral("s"), QStringLiteral("60"));
    const QCommandLineOption fileOpt(QStringLiteral("file"), QStringLiteral("Dragged file."), QStringLiteral("path"));
    const QCommandLineOption delaysOpt(QStringLiteral("delays"), QStringLiteral("retrieveData delays."), QStringLiteral("list"), QStringLiteral("0,50,500"));
    const QCommandLineOption limitOpt(QStringLiteral("limit"), QStringLiteral("Drag hard limit."), QStringLiteral("s"), QStringLiteral("50"));
    parser.addOptions({modeOpt, outOpt, logOpt, thumbsOpt, countOpt, sizeOpt, reuseOpt, cacheOpt, runsOpt, secondsOpt,
                       fileOpt, delaysOpt, limitOpt});
    parser.process(app);
    const QString mode = parser.value(modeOpt);

    if (mode == QStringLiteral("gen-thumbs"))
        return genThumbs(parser.value(thumbsOpt), parser.value(countOpt).toInt());

    if (mode == QStringLiteral("drag") && QGuiApplication::platformName() == QStringLiteral("offscreen")) {
        std::printf("drag: refused on the offscreen platform (S0.5 needs a real window; unset QT_QPA_PLATFORM)\n");
        return 3;
    }

    if (parser.isSet(logOpt)) {
        g_logFile = new QFile(parser.value(logOpt));
        if (!g_logFile->open(QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text)) {
            delete g_logFile;
            g_logFile = nullptr;
        }
    }
    lilshim::setLogSink(sink);
    lilshim::installLogBridge();
    lilshim::startStallWatchdog();
    lilshim::logEvent(QStringLiteral("start"), {{"mode", mode}, {"platform", QGuiApplication::platformName()},
                                                 {"qt_version", QString::fromLatin1(qVersion())}});

    // S0.5's hard limit, on a thread of its own (the GUI thread may be inside DoDragDrop): the drive
    // stopped and, only if the driver holds the button, the button released and the drag cancelled
    // (Escape only into the spike's window); the cursor back if a drive moved it; then the process
    // ended.
    if (mode == QStringLiteral("drag")) {
        const int limitS = std::max(5, parser.value(limitOpt).toInt());
        std::thread([limitS] {
            std::this_thread::sleep_for(std::chrono::seconds(limitS));
            DragDriver::emergencyRelease();
            std::this_thread::sleep_for(std::chrono::seconds(3));
            DragDriver::restoreSavedCursor();
            std::fprintf(stderr, "drag: hard limit of %d s reached\n", limitS);
            TerminateProcess(GetCurrentProcess(), 4);
        }).detach();
    }

    // The bundled UI face, as lil-image sets it (Theme.fontFamily).
    lilshim::applyThemeFont(QStringLiteral("Inter"));
    KDDockWidgets::initFrontend(KDDockWidgets::FrontendType::QtQuick);

    auto *probe = new Probe;
    auto *driver = new DragDriver;
    qmlRegisterSingletonInstance("SpikeProbe", 1, 0, "Probe", probe);
    qmlRegisterSingletonInstance("SpikeProbe", 1, 0, "Driver", driver);
    qmlRegisterSingletonInstance("SpikeProbe", 1, 0, "SpikeDrag", SpikeDrag::instance());

    QQmlApplicationEngine engine;
    KDDockWidgets::QtQuick::Platform::instance()->setQmlEngine(&engine);

    QVariantList delays;
    for (const QString &d : parser.value(delaysOpt).split(QLatin1Char(','), Qt::SkipEmptyParts))
        delays.append(d.trimmed().toInt());
    const QString thumbs = QDir::fromNativeSeparators(parser.value(thumbsOpt));
    const QString file = parser.value(fileOpt);

    QString root;
    QVariantMap props{{QStringLiteral("outPath"), parser.value(outOpt)}};
    if (mode == QStringLiteral("keys")) {
        root = QStringLiteral("KeysSpike");
    } else if (mode == QStringLiteral("drag") || mode == QStringLiteral("drag-selftest")) {
        root = QStringLiteral("DragSpike");
        props.insert(QStringLiteral("selfTest"), mode == QStringLiteral("drag-selftest"));
        props.insert(QStringLiteral("fileUrl"), QUrl::fromLocalFile(file).toString());
        props.insert(QStringLiteral("delays"), delays);
    } else if (mode == QStringLiteral("first-page") || mode == QStringLiteral("scroll") || mode == QStringLiteral("thumbs")
               || mode == QStringLiteral("memory")) {
        root = QStringLiteral("GridSpike");
        props.insert(QStringLiteral("mode"), mode);
        props.insert(QStringLiteral("thumbDir"), thumbs);
        props.insert(QStringLiteral("tileSize"), parser.value(sizeOpt).toInt());
        props.insert(QStringLiteral("reuse"), parser.value(reuseOpt) == QStringLiteral("1"));
        props.insert(QStringLiteral("cacheScreens"), parser.value(cacheOpt).toInt());
        props.insert(QStringLiteral("runs"), parser.value(runsOpt).toInt());
        props.insert(QStringLiteral("scrollSeconds"), parser.value(secondsOpt).toDouble());
    } else {
        std::printf("unknown --mode '%s'\n", qPrintable(mode));
        return 2;
    }
    engine.setInitialProperties(props);
    engine.loadFromModule("BrowseSpike", root);
    if (engine.rootObjects().isEmpty()) {
        std::printf("%s failed to load\n", qPrintable(root));
        return 1;
    }
    const int rc = app.exec();
    lilshim::logEvent(QStringLiteral("exit"), {{"code", rc}});
    delete driver;
    return rc;
}
