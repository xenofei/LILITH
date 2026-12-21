// Diagnostics' own health card (QA-117; Appendix M "Diagnostics watches itself") on
// `diagnostics.health`'s answer in the core's own shape (CoreShapes.js): each count is shown,
// a count above zero is a warning line, and a store that keeps the run in memory turns the card
// to a warning.
import QtQuick
import QtTest
import Lilith.UiKit
import "CoreShapes.js" as Shapes

TestCase {
    id: tc
    name: "HealthCard"
    when: windowShown
    width: 600
    height: 400

    // The card alone in a window (a TestCase itself isn't visible, so neither would a line be).
    Component {
        id: hostComponent
        Window {
            readonly property alias card: card
            width: 600
            height: 400
            visible: true

            HealthCard {
                id: card
                width: 560
            }
        }
    }

    // A card showing `health` (left unset when undefined).
    function cardOf(health) {
        const host = createTemporaryObject(hostComponent, tc)
        verify(host, "the card's window")
        if (health !== undefined)
            host.card.health = health
        return host.card
    }

    function line(card, name) {
        const found = findChild(card, name)
        verify(found, "the card has its " + name + " line")
        return found
    }

    function test_the_card_shows_each_count() { // spec: QA-117
        const card = cardOf(Shapes.diagnosticsHealth({
            dropped: {client_queue_full: 2, payload_too_large: 0, store_queue_full: 1},
            unknown_kinds: 3,
            store_write_failures: 4,
            clock_jumps: 5,
            heartbeats: [
                {id: "disk_filling", last_run: "2026-12-20T10:00:00.000Z", interval_s: 60, late: true},
                {id: "git_floor", last_run: null, interval_s: 21600, late: false}
            ]
        }))
        compare(line(card, "store").text, "Store: 12.3 MB of its 100 MB cap")
        compare(line(card, "pinned").text, "Evidence kept for open findings: 1.5 MB of its 50 MB cap")
        compare(line(card, "storeWriteFailures").text, "Store writes that failed: 4")
        compare(line(card, "dropped").text, "Events dropped: 3 (2 when an app fell behind, 1 when Diagnostics' store fell behind)")
        compare(line(card, "unknownKinds").text, "Events of an unknown kind: 3")
        compare(line(card, "late").text, "1 check is late")
        compare(line(card, "clockJumps").text, "Clock jumps: 5")
        // A count above zero is a warning; the clock jumps are a marker, never one.
        for (const name of ["storeWriteFailures", "dropped", "unknownKinds", "late"])
            compare(line(card, name).tone, "warning", name)
        compare(line(card, "clockJumps").tone, "")
        // On the file: the card is no warning.
        verify(!card.warning)
        verify(!line(card, "memoryOnly").visible)
        verify(Qt.colorEqual(card.border.color, Theme.surfaceRaised))
    }

    function test_nothing_wrong_is_plain() { // spec: QA-117
        const card = cardOf(Shapes.diagnosticsHealth())
        compare(line(card, "dropped").text, "Events dropped: 0")
        compare(line(card, "late").text, "No check is late")
        for (const name of ["storeWriteFailures", "dropped", "unknownKinds", "late"])
            compare(line(card, name).tone, "", name)
        verify(!card.warning)
    }

    function test_a_store_in_memory_turns_the_card_to_a_warning() { // spec: QA-117, QA-105
        const card = cardOf(Shapes.diagnosticsHealth({store: "memory_only", store_write_failures: 1}))
        verify(card.warning)
        const memory = line(card, "memoryOnly")
        verify(memory.visible)
        compare(memory.tone, "warning")
        verify(memory.text.indexOf("in memory only") >= 0, memory.text)
        verify(Qt.colorEqual(card.border.color, Theme.warning))
        compare(line(card, "storeWriteFailures").text, "Store writes that failed: 1")
    }

    function test_before_the_first_read_each_count_is_not_known() { // spec: QA-117
        const card = cardOf(undefined)
        compare(line(card, "store").text, "Store: not known")
        compare(line(card, "dropped").text, "Events dropped: not known")
        compare(line(card, "late").text, "Late checks: not known")
        verify(!card.warning)
    }
}
