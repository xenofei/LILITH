// The Loupe's Speed / Quality setting (APP-038; P4c-R27; Appendix J "browser.json"): a card "Large
// previews" with one choice, "Large view and quick look": Quality (the default: a larger picture is
// rendered as you zoom in) or Speed (the 512 px preview is scaled). It is kept in the app's
// browser.json as `loupe` (ShellState.loupeQuality / setLoupeQuality, which write that key alone),
// not the core's, so it works while the core isn't connected. It reads the stored value when the
// panel is shown (`read()`); a change is written at once; a refusal says "Not saved: <reason>" and
// the choice goes back. With no state folder the choice is off: "Not available here."
import QtQuick
import Lilith.Core
import Lilith.UiKit

LCard {
    id: root

    // The shared panels' state folder, where browser.json is; "" when there is none.
    property string stateDir
    // "quality" or "speed", as stored.
    property string value: "quality"
    // Why the last change wasn't written, or "".
    property string refusal

    readonly property alias choice: choice

    title: "Large previews"

    // The stored value, read now.
    function read() {
        value = stateDir === "" ? "quality" : ShellState.loupeQuality(stateDir)
        choice.currentIndex = value === "speed" ? 1 : 0
    }

    function _choose(index) {
        const want = index === 1 ? "speed" : "quality"
        if (want === value)
            return
        const why = ShellState.setLoupeQuality(stateDir, want)
        if (why === "") {
            value = want
            refusal = ""
        } else {
            refusal = "Not saved: " + why
            choice.currentIndex = value === "speed" ? 1 : 0
        }
    }

    onStateDirChanged: read()
    Component.onCompleted: read()

    Column {
        width: parent.width
        spacing: Theme.spacing / 2

        Text {
            width: parent.width
            text: "Large view and quick look"
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: Theme.text
            font.pixelSize: Theme.fontSize
        }

        LComboBox {
            id: choice
            objectName: "loupeQualityChoice"
            width: Math.min(parent.width, 240)
            label: "Large view and quick look"
            enabled: root.stateDir !== ""
            model: ["Quality", "Speed"]
            onActivated: index => root._choose(index)
        }

        Text {
            objectName: "loupeQualityLine"
            width: parent.width
            text: root.stateDir === "" ? "Not available here."
                : choice.currentIndex === 1 ? "Scales the preview: faster, and softer when zoomed."
                : "Renders a larger picture as you zoom in."
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        Text {
            objectName: "loupeQualityRefusal"
            width: parent.width
            visible: root.refusal !== ""
            text: root.refusal
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 3
            elide: Text.ElideRight
            color: Theme.danger
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }
    }
}
