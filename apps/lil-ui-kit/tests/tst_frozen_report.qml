// A frozen interface (Appendix M "App reports"; QA-109, QA-117, QA-118, PDF-R15): once the GUI
// thread is stuck past the threshold, the stall watchdog reports it from its own thread, once,
// while the GUI thread is still stuck; a shorter block reports nothing. The report goes where
// lil-image sends it, lil_qt::report_ui_frozen, which queues it on the core session's runtime
// (here there is no session, so it is dropped and counted; lil_qt's own test sends one). The
// detector's heartbeat goes the same way, from the watcher's first pass.
//
// The product's threshold is 5 s, and its check a 6 s block (one report) and a 4 s block (none).
// The shim's test seam (StallReports.setFrozenAfterMs) sets a 2 s threshold here: the blocked
// case blocks until the report comes (so it is made while blocked by construction), with a 10 s
// deadline, and the short block is 0.8 times the threshold. The watcher's decision itself
// (lilshim::watchStep) is checked with numbers. Offscreen, label qml.
import QtQuick
import QtTest
import Lilith.Shim

TestCase {
    name: "FrozenReport"

    readonly property int frozenAfterMs: 2000
    readonly property int deadlineMs: 10000

    function initTestCase() {
        StallReports.setFrozenAfterMs(frozenAfterMs)
        LilShim.startStallWatchdog()
    }

    // Blocks the GUI thread until a report comes or the deadline passes: whether it came.
    function blockUntilReported(before) {
        const start = Date.now()
        while (StallReports.reports().count === before) {
            if (Date.now() - start > deadlineMs)
                return false
        }
        return true
    }

    // Blocks the GUI thread for `ms` ms.
    function block(ms) {
        const start = Date.now()
        while (Date.now() - start < ms) {
            // Blocks the GUI thread.
        }
    }

    function test_a_block_past_the_threshold_is_one_report_made_while_still_blocked() { // spec: QA-109, QA-118
        wait(300)
        const before = StallReports.reports().count
        verify(blockUntilReported(before), "no report within " + deadlineMs + " ms of blocking")
        wait(300)
        const after = StallReports.reports()
        compare(after.count - before, 1, "one report")
        verify(after.lastMs > frozenAfterMs, "stuck for " + after.lastMs + " ms")
    }

    function test_a_block_under_the_threshold_is_no_report() { // spec: QA-109, QA-118
        wait(300)
        const before = StallReports.reports().count
        block(frozenAfterMs * 0.8)
        wait(300)
        compare(StallReports.reports().count, before, "no report")
    }

    function test_the_heartbeat_goes_from_the_first_pass() { // spec: QA-117
        tryVerify(() => StallReports.reports().heartbeats >= 1, 2000, "a heartbeat")
    }

    // The watcher's decision, pass by pass ([now, beat]), with the threshold 5000 and the
    // heartbeat every 600000; the state carries over.
    function steps(passes, start) {
        let state = start
        const out = []
        for (const [now, beat] of passes) {
            const step = StallReports.watchStep(state, now, beat, 5000, 600000)
            state = step.state
            out.push(step)
        }
        return out
    }

    function test_the_decision_reports_just_past_the_threshold_only() { // spec: QA-109
        // The GUI thread's last beat at 1000; a pass every 25 ms.
        const out = steps([[5975, 1000], [6000, 1000], [6025, 1000], [6050, 1000]],
                          {lastLoopMs: 5950})
        compare(out.map(s => s.report), [false, false, true, false])
        compare(out[2].stalledMs, 5025)
    }

    function test_the_decision_reports_once_a_stall() { // spec: QA-109
        // Once for the stall from beat 1000. A gap of the watcher's own (6125 to 9000) restarts
        // the clock at 9000, and it is the same stall; a new beat at 9010 is a new stall, which a
        // gap from 9025 to 15000 restarts again at 15000.
        const out = steps([[6100, 1000], [6125, 1000], [9000, 1000], [9025, 9010], [15000, 9010]],
                          {lastLoopMs: 6075})
        compare(out.map(s => s.report), [true, false, false, false, false])
    }

    function test_the_decision_counts_a_stall_from_the_end_of_the_watchers_gap() { // spec: QA-109
        // The watcher didn't run from 1000 to 60000 (the PC slept); the GUI thread's last beat
        // was at 990. The stall is counted from 60000, so it isn't reported at once...
        let out = steps([[60000, 990]], {lastLoopMs: 1000})
        compare(out[0].report, false)
        compare(out[0].stalledMs, 0)
        // ...but a real freeze after it is, once, past 5000 ms from the gap's end.
        const passes = []
        for (let now = 60025; now <= 65100; now += 25)
            passes.push([now, 990])
        out = steps(passes, out[0].state)
        const reported = out.filter(s => s.report)
        compare(reported.length, 1)
        compare(reported[0].stalledMs, 5025)
    }

    function test_the_decision_sends_a_heartbeat_every_interval() { // spec: QA-117
        const out = steps([[25, 0], [50, 0], [600024, 600010], [600025, 600010], [600050, 600040],
                           [1200025, 1200010]], {lastLoopMs: 0})
        compare(out.map(s => s.heartbeat), [true, false, false, true, false, true])
    }
}
