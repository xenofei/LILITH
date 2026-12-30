// Diagnostics' own health (QA-117; Appendix M "Diagnostics watches itself"): each count of
// `diagnostics.health` on one card, the events dropped by reason, those of an unknown kind, the
// store's failed writes, its size and its pinned evidence against their caps, how many checks are
// late and the clock jumps, all in words: a drop's reason as what happened, a late heartbeat only
// counted (its `diagnostics.heartbeat_missed` finding names it, with its page). A store that keeps this run in memory (`store` "memory_only") turns the
// card to a warning. It only shows `health`, `diagnostics.health`'s structured result or a
// `diagnostics` `health` event's fields; the panel reads and follows it.
import QtQuick
import Lilith.UiKit
import "DiagnosticsText.js" as Words
import "../hardware/HardwareFormat.js" as Format

LCard {
    id: root

    // diagnostics.health's structured result, null until it is read.
    property var health: null

    readonly property bool warning: !!health && health.store === "memory_only"
    readonly property int lateCount: health ? health.heartbeats.filter(h => h.late).length : 0
    readonly property int droppedCount: {
        if (!health)
            return 0
        let n = 0
        for (const reason in health.dropped)
            n += health.dropped[reason]
        return n
    }

    // Bytes in decimal megabytes, as the caps are set: "12.3 MB of its 100 MB cap".
    function megabytes(bytes) {
        return Format.oneDecimal(bytes / 1000000) + " MB"
    }

    // A count line's text: "<label>: <n>", with "not known" before the first read.
    function countLine(label, n) {
        return label + ": " + (health ? Format.group(n) : Words.notKnown)
    }

    // A drop's reason as what happened, after its count.
    function reasonWords(reason) {
        switch (reason) {
        case "client_queue_full": return "when an app fell behind"
        case "payload_too_large": return "too large to send"
        case "store_queue_full": return "when Diagnostics' store fell behind"
        default: return "for another reason"
        }
    }

    readonly property string droppedLine: {
        const line = countLine("Events dropped", droppedCount)
        if (!health || droppedCount === 0)
            return line
        const reasons = []
        for (const reason in health.dropped) {
            if (health.dropped[reason] > 0)
                reasons.push(Format.group(health.dropped[reason]) + " " + reasonWords(reason))
        }
        return line + " (" + reasons.join(", ") + ")"
    }

    readonly property string lateLine: !health ? "Late checks: " + Words.notKnown
                                       : lateCount === 0 ? "No check is late"
                                       : lateCount === 1 ? "1 check is late"
                                       : Format.group(lateCount) + " checks are late"

    title: "Diagnostics' own health"
    border.color: warning ? Theme.warning : Theme.surfaceRaised

    Column {
        width: parent.width
        spacing: 2

        LineText {
            objectName: "memoryOnly"
            visible: root.warning
            tone: "warning"
            text: "Diagnostics can't write its store, so it keeps this run's findings in memory only: "
                  + "they are lost when the core exits. Save a bundle to keep them."
        }
        LineText {
            objectName: "store"
            text: root.health
                  ? "Store: " + root.megabytes(root.health.store_bytes) + " of its "
                    + root.megabytes(root.health.store_cap) + " cap"
                  : "Store: " + Words.notKnown
        }
        LineText {
            objectName: "pinned"
            text: root.health
                  ? "Evidence kept for open findings: " + root.megabytes(root.health.pinned_bytes) + " of its "
                    + root.megabytes(root.health.pinned_cap) + " cap"
                  : "Evidence kept for open findings: " + Words.notKnown
        }
        LineText {
            objectName: "storeWriteFailures"
            tone: root.health && root.health.store_write_failures > 0 ? "warning" : ""
            text: root.countLine("Store writes that failed", root.health ? root.health.store_write_failures : 0)
        }
        LineText {
            objectName: "dropped"
            tone: root.droppedCount > 0 ? "warning" : ""
            text: root.droppedLine
        }
        LineText {
            objectName: "unknownKinds"
            tone: root.health && root.health.unknown_kinds > 0 ? "warning" : ""
            text: root.countLine("Events of an unknown kind", root.health ? root.health.unknown_kinds : 0)
        }
        LineText {
            objectName: "late"
            tone: root.lateCount > 0 ? "warning" : ""
            text: root.lateLine
        }
        LineText {
            objectName: "clockJumps"
            text: root.countLine("Clock jumps", root.health ? root.health.clock_jumps : 0)
        }
    }
}
