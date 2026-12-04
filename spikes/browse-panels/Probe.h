#pragma once
// Probe (QML singleton `SpikeProbe.Probe`): the spike's measures, on the QML benches' terms
// (apps/lil-ui-kit/tests/main.cpp, BenchProbe): one monotonic clock in milliseconds with
// sub-millisecond resolution; a 4 ms precise heartbeat whose lateness (each interval minus 4 ms) is
// the GUI-thread stall figure `gui_stall_p99_ms` bounds, with 1 ms timer resolution asked for while
// it runs; the interval between a window's frames (`frameSwapped`). Plus what the checks need:
// memory, key events, a grab's pixel, the graphics API, the app watchdog's log lines, files.

#include <QColor>
#include <QJsonArray>
#include <QObject>
#include <QPointer>
#include <QQuickWindow>
#include <QTimer>
#include <QVariantMap>

#include <vector>

class Probe : public QObject
{
    Q_OBJECT

public:
    Probe();

    Q_INVOKABLE double nowMs() const;
    // The log bridge's clock (ms since the process was created), the watchdog events' `t_ms`.
    Q_INVOKABLE double processMs() const;

    // The heartbeat and `window`'s frame intervals, until stopBeat().
    Q_INVOKABLE void startBeat(QObject *window);
    // {lateness: {n, p50, p95, p99, max, samples}, frames: {...}, sync: {...}, render: {...}}: sync
    // and render are each frame's beforeSynchronizing to afterSynchronizing and beforeRendering to
    // afterRendering (offscreen, the software renderer draws on the GUI thread; in the app it is
    // the render thread's).
    Q_INVOKABLE QVariantMap stopBeat();
    // The beats that were over 10 ms late since startBeat: [{at_ms (processMs), late_ms}].
    Q_INVOKABLE QVariantList lateBeats() const;

    // Emits swapped(ms) at each frameSwapped of `window`, on the GUI thread when the frame is
    // drawn there (offscreen's software loop); `guiThreadFrames` says which.
    Q_INVOKABLE void watchSwaps(QObject *window);
    Q_PROPERTY(bool guiThreadFrames READ guiThreadFrames NOTIFY swapped)
    bool guiThreadFrames() const { return m_guiThreadFrames; }

    // {working_set_mib, private_mib, peak_working_set_mib}.
    Q_INVOKABLE QVariantMap memory() const;

    Q_INVOKABLE bool writeText(const QString &path, const QString &text) const;
    Q_INVOKABLE QString env(const QString &name) const;
    Q_INVOKABLE QString platformName() const;

    // A real key event to `window` (QTest::keyClick: shortcut override, then press and release).
    Q_INVOKABLE void keyClick(QObject *window, int key);
    Q_INVOKABLE void activate(QObject *window);

    // `#rrggbb` of the window's grab at (x, y), "" if the grab failed.
    Q_INVOKABLE QString grabPixel(QObject *window, int x, int y);
    Q_INVOKABLE QString graphicsApi(QObject *window) const;

    // The app watchdog's counts and its log lines so far (as objects).
    Q_INVOKABLE QVariantMap stallCounts() const;
    Q_INVOKABLE QVariantList logLines() const;

    // Quits the event loop with `code` once control returns to it.
    Q_INVOKABLE void quit(int code);

    // The colour at the centre of generated thumbnail `n` (main.cpp draws it; S0.3 checks it).
    Q_INVOKABLE QString thumbCenter(int n) const;
    static QColor thumbCenterColor(int n);

    static QVariantMap stats(std::vector<double> v, bool withSamples);

signals:
    void swapped(double ms);

private:
    QTimer m_beat;
    qint64 m_lastBeat = -1;
    qint64 m_lastFrame = -1;
    std::vector<double> m_lateness;
    std::vector<double> m_frames;
    std::vector<double> m_sync;
    std::vector<double> m_render;
    double m_syncStart = -1;
    double m_renderStart = -1;
    QVariantList m_lateBeats;
    QMetaObject::Connection m_frameConnection;
    QList<QMetaObject::Connection> m_phaseConnections;
    QMetaObject::Connection m_swapConnection;
    bool m_period = false;
    bool m_guiThreadFrames = false;
};

// The log bridge's sink (main.cpp sets it): every line, kept for logLines().
void probeKeepLogLine(const char *line, qsizetype size);
