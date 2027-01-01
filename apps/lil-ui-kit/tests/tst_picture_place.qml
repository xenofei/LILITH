// Where the picture window opens (APP-112; Appendix J "The picture window", "App state"): in the
// middle of the panel's screen over three quarters of it, then where it was last, as `picture_window`
// in browser.json says; what moves it is written a moment after, once. The place itself is worked out
// in lil_qt's picture_window.rs, with its own tests for screens that are gone, smaller or scaled.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

ReviewCase {
    id: tc
    name: "PicturePlace"

    function rect(w) {
        return [w.x, w.y, w.width, w.height]
    }

    function kept(dir) {
        return JSON.parse(ShellState.pictureWindow(dir))
    }

    function put(w, x, y, width, height) {
        w.x = x
        w.y = y
        w.width = width
        w.height = height
    }

    function test_it_opens_where_it_was_last() { // spec: APP-112, APP-157
        const dir = TestFiles.newDir("place")
        const t = review(dir)
        const w = openWindow(t)
        compare(rect(w), [160, 100, 960, 600], "the middle of a screen of 1280 x 800")
        put(w, 40, 60, 700, 500)
        verify(!kept(dir), "not written at each step")
        tryVerify(() => !!kept(dir), 3000, "written a moment after")
        compare(kept(dir), {x: 40, y: 60, width: 700, height: 500, screen: Screen.name, maximized: false})
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        compare(rect(openWindow(t)), [40, 60, 700, 500])
        // Closed right after it was moved: where it was then.
        put(win(t), 50, 60, 710, 500)
        win(t).close()
        compare(kept(dir).width, 710)
    }

    function test_maximised_keeps_the_size_below_it() { // spec: APP-112, APP-157
        const dir = TestFiles.newDir("place")
        const t = review(dir)
        put(openWindow(t), 40, 60, 700, 500)
        tryVerify(() => !!kept(dir), 3000)
        win(t).visibility = Window.Maximized
        win(t).close()
        compare(kept(dir), {x: 40, y: 60, width: 700, height: 500, screen: Screen.name, maximized: true})
        closedOnto(t, () => t.panel.grid)
        const w = openWindow(t)
        compare(w.visibility, Window.Maximized)
        w.visibility = Window.Windowed
        tryVerify(() => rect(w).join() === "40,60,700,500", 2000, String(rect(w)))
    }

    function test_out_of_view_and_unreadable_data() {
        return [
            {tag: "its screen is gone", kept: {x: 5000, y: 60, width: 700, height: 500, screen: "gone", maximized: false},
             opens: [290, 150, 700, 500]},
            {tag: "larger than the screen", kept: {x: 0, y: 0, width: 3000, height: 2000, screen: Screen.name, maximized: false},
             opens: [0, 0, 1280, 800]},
            {tag: "no place", raw: "{\"version\": 1, \"picture_window\": {\"x\": \"left\"}}", opens: [160, 100, 960, 600]}
        ]
    }

    function test_out_of_view_and_unreadable(row) { // spec: APP-112, APP-003
        const dir = TestFiles.newDir("place")
        if (row.raw)
            verify(TestFiles.write(dir + "/browser.json", row.raw))
        else
            compare(ShellState.setPictureWindow(dir, JSON.stringify(row.kept)), "")
        compare(rect(openWindow(review(dir))), row.opens)
    }
}
