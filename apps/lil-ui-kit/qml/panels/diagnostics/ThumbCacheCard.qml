// The thumbnail cache (APP-038): its size and its cap (`diagnostics.thumbs`), read each time the
// panel is shown, and "Clear" (`diagnostics.clear_thumbs`), which removes every thumbnail of the
// default workspace's cache. After a clear the app's thumbnails are forgotten (Thumbs.reset), so
// every picture shown is asked for, and drawn, again. The cap is a suite.toml value with no setter
// here, so the card says where it is edited and when the core reads it.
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
    // Why the last clear failed, in words; "" when it didn't.
    property string clearProblem

    readonly property alias clearButton: clearButton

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
        clearProblem = ""
        CoreCall.call(core, "diagnostics.clear_thumbs", {}, {
            owner: root,
            ok: r => {
                root.clearing = false
                root.read.result = r.structured
                if (root.thumbs)
                    root.thumbs.reset()
            },
            error: e => {
                root.clearing = false
                root.clearProblem = "The thumbnail cache wasn't cleared: " + Words.errorText(root.core, e)
            }
        })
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
        LineText {
            visible: text !== ""
            tone: "warning"
            text: root.clearProblem !== "" ? root.clearProblem : Words.errorText(root.core, root.read.error)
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
    }
}
