#pragma once
// The GUI-thread stall watchdog (APP-135; spike 10 §8, follow-ups 3 and 4) and the font warm-up.
//
// startStallWatchdog() runs a heartbeat on the GUI thread (a coarse 20 ms timer) and a watcher
// thread beside it:
// - each stall of the GUI thread longer than kStallLogMs is logged once it ends, as
//   {"event": "gui_stall", "ms"} (spike 10 saw 14 such stalls a minute under ComfyUI load, so
//   they are expected and only logged);
// - while a stall lasts longer than kStallDumpMs, the watcher copies the GUI thread's registers
//   and the top of its stack and logs the return addresses it finds there as
//   {"event": "gui_stall_stack", "ms", "frames": ["<module>+0x<offset>", ...]}, at most once a
//   stall and once every kDumpEveryMs, so the 0.1 to 0.4 s stalls spike 10 couldn't explain
//   leave a trace (its watchdog dumped only after 5 s);
// - once a stall lasts longer than kFrozenMs, the watcher calls the stall reporter
//   (setStallReporter) from its own thread, once a stall, while the GUI thread is still stuck: a
//   frozen interface (Appendix M "App reports", PDF-R15; the app sends it to the core as
//   ui.frozen through lil_qt's session, never from the GUI thread). When the watcher itself
//   didn't run for over kWatcherGapMs (the PC slept, or the process was suspended), the time
//   before isn't the GUI thread's: the stall is counted again from that pass;
// - every kFrozenHeartbeatMs while it runs, from its first pass, the watcher calls the frozen
//   interface detector's heartbeat (setStallHeartbeat) the same way, so the core can tell the
//   detector still runs (QA-117).
// watchStep() is the watcher's decision on each pass, a pure function of the times it is given.
// warmFonts() populates Qt's font database on the global thread pool, off the GUI thread, so the
// first show doesn't (a first show once stalled 10.6 s in DirectWrite's font enumeration).

#include "lilshim/shim_global.h"

#include <QtGlobal>

namespace lilshim {

constexpr int kStallLogMs = 50;
constexpr int kStallDumpMs = 250;
constexpr int kDumpEveryMs = 60'000;
// QA-109's frozen interface: the GUI thread didn't answer for more than 5 s.
constexpr int kFrozenMs = 5'000;
constexpr int kWatcherGapMs = 1'000;
// Appendix M "Values": the frozen-interface detector's heartbeat, every 10 minutes.
constexpr qint64 kFrozenHeartbeatMs = 600'000;

// The stall reporter: called on the watcher's thread with how long the GUI thread has been
// stuck, in ms. It must return at once, whatever the GUI thread or the core does (lil-image
// points it at lil_qt::report_ui_frozen, which only queues the report).
using StallReporter = void (*)(qint64 stalledMs);

// Sets the reporter (null: none); any thread, any time.
LILSHIM_EXPORT void setStallReporter(StallReporter reporter);

// The frozen-interface detector's heartbeat: called on the watcher's thread; it must return at
// once (lil-image points it at lil_qt::report_frozen_heartbeat, which only queues it).
using StallHeartbeat = void (*)();

// Sets the heartbeat (null: none); any thread, any time.
LILSHIM_EXPORT void setStallHeartbeat(StallHeartbeat heartbeat);

// The watcher's state between passes (watchStep). Times are ms on the watchdog's clock.
struct WatchState
{
    // When the last pass ended.
    qint64 lastLoopMs = 0;
    // Where the stall clock restarted after the watcher's own gap; -1 for none.
    qint64 originMs = -1;
    // The beat of the stall last reported frozen; -1 for none.
    qint64 reportedFor = -1;
    // When the last heartbeat went; -1 for none (the first pass sends one).
    qint64 lastHeartbeatMs = -1;
};

// What a pass does.
struct WatchStep
{
    // Call the reporter, with stalledMs.
    bool report;
    // How long the GUI thread has been stuck, counted from its last beat, or from the pass that
    // ended a gap of the watcher's own when that is later.
    qint64 stalledMs;
    // Call the heartbeat.
    bool heartbeat;
};

// The watcher's decision for a pass at nowMs with the GUI thread's last beat at beatMs: a report
// once the stall passes frozenAfterMs, once a stall (a beat); a heartbeat every heartbeatMs. A
// pass more than kWatcherGapMs after the last one ended restarts the stall clock at nowMs. It
// changes `state` but not lastLoopMs, which the caller sets when the pass ends.
LILSHIM_EXPORT WatchStep watchStep(WatchState &state, qint64 nowMs, qint64 beatMs, qint64 frozenAfterMs,
                                   qint64 heartbeatMs);

// A test seam: the threshold the reporter is called at, in ms, instead of kFrozenMs. Only the
// QML test runner calls it, so its test of a frozen interface runs in less time than the
// product's 5 s.
LILSHIM_EXPORT void setFrozenAfterMsForTests(int ms);

// Call on the GUI thread, after the application object exists; later calls do nothing.
LILSHIM_EXPORT void startStallWatchdog();

// Call once, after the application object exists and before the QML engine loads the window.
// It logs {"event": "fonts_warm", "families", "ms"}.
LILSHIM_EXPORT void warmFonts();

// What the watchdog has logged so far (the bench test reads it).
struct StallCounts
{
    int stalls;
    int stacks;
};
LILSHIM_EXPORT StallCounts stallCounts();

} // namespace lilshim
