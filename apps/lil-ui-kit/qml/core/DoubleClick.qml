// Tells a double click from two clicks: two taps on the same thing, near each other, within the
// system's double-click time (Qt.styleHints). Timed by the clock rather than by TapHandler's
// tapCount, which reads the events' own timestamps (a test's events are spaced past the interval).
//
//   tapped(at, what)  a tap at point `at` on `what` (a string naming the thing; "" when there is only
//                     one): true when it is the second click of a double click
//   forget()          the next tap is a first one (a drag began)
import QtQml
import QtQuick

QtObject {
    property real _lastMs: 0
    property point _lastAt: Qt.point(0, 0)
    property string _lastWhat

    function tapped(at, what) {
        const now = Date.now()
        const reach = Qt.styleHints.mouseDoubleClickDistance
        const second = now - _lastMs <= Qt.styleHints.mouseDoubleClickInterval && String(what || "") === _lastWhat
                       && Math.abs(at.x - _lastAt.x) <= reach && Math.abs(at.y - _lastAt.y) <= reach
        _lastMs = second ? 0 : now
        _lastAt = at
        _lastWhat = String(what || "")
        return second
    }

    function forget() {
        _lastMs = 0
    }
}
