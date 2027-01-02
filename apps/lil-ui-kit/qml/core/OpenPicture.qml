// The app's one picture window (APP-112; Appendix J "Large pictures", "The picture window"): the window
// while it is open, and the PictureSource it shows. Whoever opens a picture while it is open takes it
// over, and it is shown in the same window.
//
//   show(from)             opens the window on the PictureSource `from`, or shows that one in it, and
//                          brings it to the front with the keyboard
//   close()                closes it, without a word about the keyboard (PictureSource.close does that)
//   bringForward(window)   any window of the app: shown again as it was when it was minimised, in front,
//                          with the keyboard
//   confirmPanel           the Confirmations panel, which the shell names, so that the picture window
//                          knows where a confirmation shows
pragma Singleton
import QtQuick
import Lilith.UiKit

QtObject {
    id: root

    property var window: null
    property var source: null
    property Item confirmPanel: null

    readonly property Component _maker: Component { PictureWindow {} }

    function show(from) {
        source = from
        if (window) {
            window.source = from
        } else {
            const made = _maker.createObject(null, {source: from})
            made.open()
            window = made
        }
        bringForward(window)
    }

    function close() {
        const gone = window
        // First, since what closing does may come back here.
        window = null
        source = null
        if (!gone)
            return
        gone.keepPlace()
        gone.visible = false
        gone.destroy()
    }

    function bringForward(window) {
        if (window.visibility === Window.Minimized)
            window.visibility = window._shownVisibility === undefined ? Window.Windowed : window._shownVisibility
        window.raise()
        window.requestActivate()
    }
}
