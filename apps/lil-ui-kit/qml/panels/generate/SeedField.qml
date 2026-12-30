// The Generate panel's seed: a new one for each picture (Random), or a number you give (Fixed), from
// which the pictures of a request count up. After a request it offers the seeds it drew with, one
// for each picture in Review's order, so a picture can be drawn again or varied.
import QtQuick
import Lilith.UiKit
import "generateCall.js" as Call

Column {
    id: root

    property string mode: "random"
    // The number that is typed, and the seed it means: null when it is none the core takes.
    property alias text: field.text
    readonly property var seed: Call.seedOf(field.text)
    // The seeds the last request drew with, the first take's first.
    property var lastSeeds: []

    readonly property alias box: box
    readonly property alias field: field
    readonly property alias takeBox: takeBox
    readonly property alias useButton: useButton

    signal edited()

    function set(mode, seed) {
        root.mode = mode
        if (seed !== null && seed !== undefined)
            field.text = String(seed)
        box.currentIndex = mode === "fixed" ? 1 : 0
        edited()
    }

    spacing: Theme.spacing / 2

    LineText {
        tone: "muted"
        text: "Seed"
    }

    LComboBox {
        id: box
        width: Math.min(parent.width, 180)
        label: "Seed"
        model: ["Random", "Fixed"]
        onActivated: index => root.set(index === 1 ? "fixed" : "random", null)
    }

    LTextField {
        id: field
        visible: root.mode === "fixed"
        width: Math.min(parent.width, 180)
        label: "Seed number"
        placeholderText: "Type a number"
        inputMethodHints: Qt.ImhDigitsOnly
        onTextEdited: root.edited()
    }

    LComboBox {
        id: takeBox
        visible: root.lastSeeds.length > 1
        width: Math.min(parent.width, 240)
        label: "A seed of the last request"
        model: root.lastSeeds.map((seed, i) => "Take " + (i + 1) + ": " + seed)
    }

    LButton {
        id: useButton
        visible: root.lastSeeds.length > 0
        text: "Use this seed"
        Accessible.description: "Draws with the same seed as that picture"
        onClicked: root.set("fixed", root.lastSeeds[Math.max(0, takeBox.currentIndex)])
    }
}
