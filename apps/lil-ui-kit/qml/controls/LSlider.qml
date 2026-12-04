// A slider (APP-156): role Slider (the template's), `label` as its accessible name, in the tab
// chain. With `stops` (ascending numbers, such as Theme.tileSizes) it takes only those values: it
// runs from the first stop to the last, the arrow keys step to the next or previous stop, Home and
// End go to the first and the last, and a drag or a click lands on the nearest stop. Without
// stops it is the template's slider (`from`, `to`, `stepSize`). `moved()` (the template's) is
// emitted for every change the user makes, from the keyboard too.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "../core/CoreGate.js" as CoreGate

T.Slider {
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

    // What the slider sets, as a screen reader says it.
    property string label
    // The only values it takes, ascending; empty for a continuous slider.
    property var stops: []

    // The stop nearest to `v`.
    function nearestStop(v) {
        let best = stops[0]
        for (const s of stops) {
            if (Math.abs(s - v) < Math.abs(best - v))
                best = s
        }
        return best
    }

    function _stepTo(v) {
        if (v === value)
            return
        value = v
        moved()
    }

    from: stops.length > 0 ? stops[0] : 0
    to: stops.length > 0 ? stops[stops.length - 1] : 1
    // A press, a drag and a click land on the nearest stop.
    onMoved: {
        if (stops.length > 0 && value !== nearestStop(value))
            value = nearestStop(value)
    }

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitHandleWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitHandleHeight + topPadding + bottomPadding)
    padding: Theme.spacing / 2
    focusPolicy: Qt.StrongFocus

    Accessible.name: label

    // Before the template's own keys: with stops, the arrows go stop by stop.
    Keys.onPressed: event => {
        if (stops.length === 0)
            return
        const i = stops.indexOf(nearestStop(value))
        if (event.key === Qt.Key_Right || event.key === Qt.Key_Up)
            _stepTo(stops[Math.min(i + 1, stops.length - 1)])
        else if (event.key === Qt.Key_Left || event.key === Qt.Key_Down)
            _stepTo(stops[Math.max(i - 1, 0)])
        else if (event.key === Qt.Key_Home)
            _stepTo(stops[0])
        else if (event.key === Qt.Key_End)
            _stepTo(stops[stops.length - 1])
        else
            return
        event.accepted = true
    }

    background: Item {
        implicitWidth: 25 * Theme.spacing
        implicitHeight: 2 * Theme.fontSize
        x: control.leftPadding
        y: control.topPadding
        width: control.availableWidth
        height: control.availableHeight
        opacity: control.enabled ? 1 : 0.6

        Rectangle {
            id: track
            x: control.handle.width / 2
            y: (parent.height - height) / 2
            width: parent.width - control.handle.width
            height: Theme.spacing / 2
            radius: height / 2
            color: Theme.surfaceRaised

            Rectangle {
                width: control.visualPosition * parent.width
                height: parent.height
                radius: parent.radius
                color: Theme.accent
            }
        }

        // A tick under each stop.
        Repeater {
            model: control.stops
            Rectangle {
                required property var modelData
                readonly property real at: (modelData - control.from) / (control.to - control.from)
                x: track.x + at * track.width - width / 2
                y: track.y + track.height + Theme.spacing / 4
                width: Theme.focusWidth
                height: Theme.spacing / 2
                color: Theme.textMuted
            }
        }
    }

    handle: Rectangle {
        implicitWidth: Theme.fontSize + Theme.spacing / 2
        implicitHeight: implicitWidth
        x: control.leftPadding + control.visualPosition * (control.availableWidth - width)
        y: control.topPadding + (control.availableHeight - height) / 2
        radius: width / 2
        color: control.pressed ? Theme.textMuted : Theme.text
        border.color: control.visualFocus ? Theme.focus : Theme.surfaceRaised
        border.width: control.visualFocus ? Theme.focusWidth : 1
        opacity: control.enabled ? 1 : 0.6
    }
}
