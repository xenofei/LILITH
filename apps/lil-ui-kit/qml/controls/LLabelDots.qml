// A colour label (APP-143, APP-156): a dot for none and one for each of the five labels, red,
// yellow, green, blue and purple, in Theme's label colours. A list for assistive tools: role List,
// named `label`, one tab stop; each dot is a ListItem named by its colour ("None", "Red", ...), and
// the chosen one is selected. Right or Down moves to the next of none and the five labels, Left or
// Up to the previous, round the six; a click on a dot chooses it.
//
// Controlled: `value` is "" (none) or a label's name, as the owner gives it, and the dots show only
// that. A change the user makes emits `labelled(value)` with the new label and doesn't set `value`;
// the owner writes it and its binding brings it back, so a binding of `value` is never replaced:
//     LLabelDots { value: asset.label; onLabelled: label => core.setLabel(asset.id, label) }
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "../core/CoreGate.js" as CoreGate

T.Control {
    id: control

    // Disabled unless the core is ready, whatever `enabled` says: the rule and how its core is
    // found are in CoreGate.js. Later panels mark their actions with this.
    property bool requiresCore: false
    property var core: null
    // A binding of its own, not the default `true`. `enabled` reads the effective value, so a gate
    // that takes over under a disabled parent would otherwise save `false` as this control's own,
    // and restore it for good. It must read a property: one with no dependency doesn't survive.
    enabled: control.requiresCore || true

    Binding {
        target: control
        property: "enabled"
        when: control.requiresCore && !CoreGate.ready(control)
        value: false
        restoreMode: Binding.RestoreBindingOrValue
    }

    // The five labels, in order.
    readonly property var labels: ["red", "yellow", "green", "blue", "purple"]
    // "" for none, else one of `labels`: the owner's. The control never sets it.
    property string value: ""
    // What is labelled, as a screen reader says it.
    property string label: "Label"

    signal labelled(string value)

    function colourOf(name) {
        return name === "red" ? Theme.labelRed
             : name === "yellow" ? Theme.labelYellow
             : name === "green" ? Theme.labelGreen
             : name === "blue" ? Theme.labelBlue
             : name === "purple" ? Theme.labelPurple : "transparent"
    }

    // Asks the owner for the label `name`: emits `labelled` when that differs from `value`.
    function choose(name) {
        if (name !== value)
            labelled(name)
    }

    // Asks for the label one step from `value` through none and the five labels, round.
    function step(by) {
        const all = [""].concat(labels)
        const i = Math.max(0, all.indexOf(value))
        choose(all[(i + by + all.length) % all.length])
    }

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    padding: Theme.focusWidth + Theme.spacing / 4
    focusPolicy: Qt.StrongFocus

    Accessible.role: Accessible.List
    Accessible.name: label
    Accessible.focusable: true

    Keys.onPressed: event => {
        if (event.key === Qt.Key_Right || event.key === Qt.Key_Down)
            step(1)
        else if (event.key === Qt.Key_Left || event.key === Qt.Key_Up)
            step(-1)
        else
            return
        event.accepted = true
    }

    // The ring for the keyboard's focus only: a click focuses it without one.
    background: Rectangle {
        radius: Theme.radius
        color: "transparent"
        border.color: Theme.focus
        border.width: control.visualFocus ? Theme.focusWidth : 0
    }

    // A click on a dot chooses it. One handler on the list, not one on each dot: a dot is a list
    // item, not a control of its own (A11yWalk).
    TapHandler {
        enabled: control.enabled
        onTapped: point => {
            const at = control.contentItem.mapFromItem(control, point.position)
            const dot = control.contentItem.childAt(at.x, at.y)
            if (!dot || dot.modelData === undefined)
                return
            control.forceActiveFocus(Qt.MouseFocusReason)
            control.choose(dot.modelData)
        }
    }

    contentItem: Row {
        spacing: Theme.spacing / 2
        opacity: control.enabled ? 1 : 0.6

        Repeater {
            model: [""].concat(control.labels)

            // A dot, ringed when it is the chosen one; none is an empty ring crossed out.
            Rectangle {
                id: dot
                required property string modelData
                readonly property bool chosen: control.value === modelData
                width: Theme.fontSize + Theme.spacing / 2
                height: width
                radius: width / 2
                color: Theme.surface
                border.color: chosen ? Theme.text : "transparent"
                border.width: Theme.focusWidth

                Accessible.role: Accessible.ListItem
                Accessible.name: modelData === "" ? "None"
                                 : modelData.charAt(0).toUpperCase() + modelData.slice(1)
                Accessible.selectable: true
                Accessible.selected: chosen

                Rectangle {
                    anchors.centerIn: parent
                    width: parent.width - 2 * Theme.focusWidth - Theme.spacing / 4
                    height: width
                    radius: width / 2
                    color: control.colourOf(dot.modelData)
                    border.color: Theme.textMuted
                    border.width: dot.modelData === "" ? 1 : 0
                }

                Rectangle {
                    visible: dot.modelData === ""
                    anchors.centerIn: parent
                    width: parent.width - 2 * Theme.focusWidth
                    height: 1
                    rotation: -45
                    color: Theme.textMuted
                }
            }
        }
    }
}
