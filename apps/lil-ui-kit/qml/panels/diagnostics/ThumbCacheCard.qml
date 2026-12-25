// The thumbnail cache (APP-038): its size and its cap (`diagnostics.thumbs`), read each time the
// panel is shown, and "Clear" (`diagnostics.clear_thumbs`), which removes every thumbnail of the
// default workspace's cache. After a clear the app's thumbnails are forgotten (Thumbs.reset), so
// every picture shown is asked for, and drawn, again. The cap is a suite.toml value with no setter
// here, so the card says where it is edited and when the core reads it.
//
// A clear is a long call (PDF-R22): after `slowWaitMs` with no answer the card says "This is
// taking longer than usual." (SlowWaitLine, PDF-R23), and "Stop waiting" drops the call (it goes
// on in the core, harmlessly), gives "Clear" back and reads the size again.
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "DiagnosticsText.js" as Words
import "../hardware/HardwareFormat.js" as Format

LCard {
    id: root

    required property var core
    property bool active: true
    // Thumbs, or a test's fake with reset().
    property var thumbs: Thumbs

    property bool clearing: false
    // Why the last clear failed (its ErrorBody); null when it didn't.
    property var clearError: null
    // The clear has waited `slowWaitMs` (CoreCall.SLOW_WAIT_MS; a test sets less).
    property bool slow: false
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS

    readonly property alias clearButton: clearButton
    readonly property alias slowLine: slowLine

    property var _clearCall: null

    // A size in the unit that reads: "500 B", "30 KiB", "144 MiB", "6.5 GiB".
    function sizeText(bytes) {
        const units = [[1073741824, " GiB"], [1048576, " MiB"], [1024, " KiB"]]
        for (const [size, unit] of units) {
            if (bytes >= size)
                return Format.oneDecimal(bytes / size) + unit
        }
        return Format.group(bytes) + " B"
    }

    readonly property string sizeLine: {
        const r = read.result
        if (!r)
            return "Size: " + Words.notKnown
        return "Size: " + sizeText(r.bytes) + " in " + MoneyText.count(String(r.entries))
               + (r.entries === 1 ? " thumbnail" : " thumbnails") + ", of a " + sizeText(r.cap_bytes) + " cap"
    }

    function clear() {
        clearing = true
        slow = false
        clearError = null
        _clearCall = CoreCall.call(core, "diagnostics.clear_thumbs", {}, {
            owner: root,
            slowAfterMs: root.slowWaitMs,
            slow: () => root.slow = true,
            ok: r => {
                root._ended()
                root.read.result = r.structured
                if (root.thumbs)
                    root.thumbs.reset()
            },
            error: e => {
                root._ended()
                root.clearError = e
            }
        })
    }

    // "Stop waiting": the clear is dropped here and "Clear" comes back; the size is read again.
    function stopWaiting() {
        if (!_clearCall)
            return
        _clearCall.cancel()
        _ended()
        read.read()
    }

    function _ended() {
        // "Stop waiting" goes: the keyboard, if it is there, goes to Clear.
        const held = slowLine.button.activeFocus
        _clearCall = null
        clearing = false
        slow = false
        if (held)
            clearButton.forceActiveFocus(Qt.TabFocusReason)
    }

    readonly property ToolRead read: ToolRead {
        core: root.core
        tool: "diagnostics.thumbs"
        active: root.active
    }

    title: "Thumbnail cache"

    Column {
        width: parent.width
        spacing: Theme.spacing

        LineText { text: root.sizeLine }
        LineText {
            tone: "muted"
            text: "Over the cap, the thumbnails used least recently go first, large ones before small ones. "
                  + "The cap is [thumbnails] cache_cap_mib in suite.toml, read when the core starts."
        }
        ErrorLine {
            core: root.core
            error: root.clearError || root.read.error
            prefix: root.clearError ? "The thumbnail cache wasn't cleared: " : ""
        }
        LButton {
            id: clearButton
            requiresCore: true
            core: root.core
            text: root.clearing ? "Clearing…" : "Clear"
            Accessible.name: "Clear the thumbnail cache"
            enabled: !root.clearing
            onClicked: root.clear()
        }
        SlowWaitLine {
            id: slowLine
            objectName: "thumbsSlowLine"
            shown: root.slow
            buttonDescription: "Stops waiting for the clear. The core carries on with it; the size is read again."
            onChosen: root.stopWaiting()
        }
    }
}
