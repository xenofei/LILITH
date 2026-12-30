// CoreCall's watch on a call's owner (CoreCall.js): made as the owner's child, it is destroyed
// with the owner and then calls `gone`, which cancels the call. Its `slowTimer` runs a long call's
// `slow` once (PDF-R23), and goes with it.
import QtQml

QtObject {
    id: watch

    property var gone: null
    property var slow: null

    readonly property Timer slowTimer: Timer {
        repeat: false
        onTriggered: {
            const s = watch.slow
            watch.slow = null
            if (s)
                s()
        }
    }

    Component.onDestruction: if (gone) gone()
}
