// The QML Timer watch (Task 38, part 5; log-only): the shell beats a 1 s QML Timer and the app's
// 1 s C++ heartbeat compares against it. QmlTimerWatch is the same decision on a fake clock, so
// nothing here waits: one qml_timer_stall warning once the QML beat is more than 3 s late, with
// the window's and the render loop's state, then one qml_timer_resumed line when it beats again;
// nothing before the first beat, and nothing from a C++ tick that was itself late (the GUI thread
// was busy, which gui_stall logs).
import QtQuick
import QtTest
import Lilith.Shim

TestCase {
    id: tc
    name: "QmlTimerWatch"
    when: windowShown
    width: 200
    height: 100

    Component {
        id: watchComponent
        QmlTimerWatch {}
    }

    function watchLines() {
        return TestFiles.capturedMessages().filter(m => m.indexOf("qml_timer_") === 0)
    }

    function init() {
        TestFiles.captureMessages()
    }

    function cleanup() {
        TestFiles.stopCapture()
    }

    function test_a_late_beat_is_one_stall_warning_then_one_resumed_line() {
        const watch = createTemporaryObject(watchComponent, tc)
        watch.beat(tc.Window.window, 0)
        // 3 s late at 4000 is not more than 3 s.
        for (let t = 1000; t <= 4000; t += 1000)
            watch.tick(t)
        compare(watchLines(), [])

        watch.tick(5000)
        watch.tick(6000)
        watch.tick(7000)
        let lines = watchLines()
        compare(lines.length, 1, lines.join("\n"))
        verify(lines[0].indexOf("qml_timer_stall: late_ms=4000 ") === 0, lines[0])
        for (const term of ["exposed=true", "active=", "visibility=", "render_loop=", "graphics_api=",
                            "QSG_RENDER_LOOP=", "animation_driver_running=", "running_animations="])
            verify(lines[0].indexOf(" " + term) > 0, term + " in " + lines[0])

        watch.beat(tc.Window.window, 7500)
        watch.tick(8000)
        lines = watchLines()
        compare(lines.length, 2, lines.join("\n"))
        compare(lines[1], "qml_timer_resumed: late_ms=6500")

        // A second stall is a second warning.
        for (let t = 9000; t <= 13000; t += 1000)
            watch.tick(t)
        lines = watchLines()
        compare(lines.length, 3, lines.join("\n"))
        verify(lines[2].indexOf("qml_timer_stall: late_ms=3500 ") === 0, lines[2])
    }

    function test_nothing_before_the_first_beat() {
        const watch = createTemporaryObject(watchComponent, tc)
        for (let t = 1000; t <= 10000; t += 1000)
            watch.tick(t)
        compare(watchLines(), [])
    }

    function test_a_late_cpp_tick_decides_nothing() {
        const watch = createTemporaryObject(watchComponent, tc)
        watch.beat(tc.Window.window, 0)
        watch.tick(1000)
        // The GUI thread was busy 5 s: the C++ tick is late too, so the QML beat isn't judged.
        watch.tick(7000)
        compare(watchLines(), [])
        // The next on-time tick judges it.
        watch.tick(8000)
        const lines = watchLines()
        compare(lines.length, 1, lines.join("\n"))
        verify(lines[0].indexOf("qml_timer_stall: late_ms=7000 ") === 0, lines[0])
    }
}
