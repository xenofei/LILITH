// The Hardware panel's GPU memory (APP-127; CORE-059, Appendix H): the adapter's dedicated memory
// in use, of the card's total, with a bar, and the shared memory in use (system RAM the GPU holds,
// where a job spills to when the card is full), from PDH's `GPU Adapter Memory`
// (`Snapshot.gpu.memory`). While shown it is the panel's one memory display: the GPU card hides its
// NVML Memory row. Hidden, with no figure guessed, while those counters can't be read (`memory`
// null; the GPU card's NVML row is the memory then) and when there is no GPU.
import QtQuick
import Lilith.UiKit
import "HardwareFormat.js" as Format

LCard {
    id: root

    // `Snapshot.gpu`, or null.
    property var gpu: null
    readonly property var memory: gpu ? gpu.memory || null : null
    readonly property string dedicatedText: memory ? Format.gibOf(memory.dedicated_used_mib, gpu.vram_total_mib) : ""

    title: "GPU memory"
    visible: !!memory

    Column {
        width: parent.width
        spacing: 2

        ValueRow {
            label: "Dedicated"
            value: root.dedicatedText
        }

        Rectangle {
            objectName: "dedicatedBar"
            readonly property real share: root.memory && root.gpu.vram_total_mib > 0
                                          ? Math.max(0, Math.min(1, root.memory.dedicated_used_mib / root.gpu.vram_total_mib)) : 0
            width: parent.width
            height: 8
            radius: 2
            color: Theme.surfaceRaised
            Accessible.role: Accessible.ProgressBar
            Accessible.name: "Dedicated GPU memory: " + root.dedicatedText

            Rectangle {
                width: parent.width * parent.share
                height: parent.height
                radius: parent.radius
                color: Theme.accent
            }
        }

        ValueRow {
            label: "Shared"
            value: root.memory ? Format.gib(root.memory.shared_used_mib) : ""
        }
    }
}
