// A rating of 0 to 5 stars (APP-143, APP-156): role Slider, named "<label>, <n> of 5", one tab stop.
// Right or Up adds a star, Left or Down takes one away, the digits 0 to 5 set the rating, and a
// click on a star sets it to that star. `value` is the rating shown; a change the user makes sets
// it and emits `rated(value)`, which the owner writes.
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

    // 0 to 5.
    property int value: 0
    // What is rated, as a screen reader says it.
    property string label: "Rating"

    signal rated(int value)

    function rate(n) {
        const v = Math.max(0, Math.min(5, n))
        if (v === value)
            return
        value = v
        rated(v)
    }

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    padding: Theme.focusWidth
    focusPolicy: Qt.StrongFocus

    Accessible.role: Accessible.Slider
    Accessible.name: label + ", " + value + " of 5"
    Accessible.focusable: true

    Keys.onPressed: event => {
        if (event.key === Qt.Key_Right || event.key === Qt.Key_Up)
            rate(value + 1)
        else if (event.key === Qt.Key_Left || event.key === Qt.Key_Down)
            rate(value - 1)
        else if (event.key >= Qt.Key_0 && event.key <= Qt.Key_5 && !(event.modifiers & ~Qt.KeypadModifier))
            rate(event.key - Qt.Key_0)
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

    contentItem: Row {
        opacity: control.enabled ? 1 : 0.6

        Repeater {
            model: 5

            Text {
                required property int index
                text: index < control.value ? "★" : "☆"
                textFormat: Text.PlainText
                color: index < control.value ? Theme.warning : Theme.textMuted
                font.pixelSize: Theme.fontSize + Theme.spacing / 2
                width: Theme.fontSize + Theme.spacing
                horizontalAlignment: Text.AlignHCenter

                TapHandler {
                    enabled: control.enabled
                    onTapped: {
                        control.forceActiveFocus(Qt.MouseFocusReason)
                        control.rate(parent.index + 1)
                    }
                }
            }
        }
    }
}
