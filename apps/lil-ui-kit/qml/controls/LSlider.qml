// A slider (APP-156): role Slider (the template's), in the tab chain.
//
// With `stops` (two or more ascending numbers, such as Theme.tileSizes) it takes only those values,
// equally spaced: the template runs over their indices (`from` 0, `to` the last index, `stepSize`
// 1, always snapped), so the arrow keys step to the next or previous stop, Home and End go to the
// first and the last, and a drag or a click lands on the nearest stop. It is controlled:
// `stopValue` is the value in the stops' unit that the owner gives it, and the slider shows the
// stop nearest to it (`shownStop`). A change of stop the user makes emits `stopMoved(value)` once,
// with the new stop, and doesn't set `stopValue`; the template's own writes keep the owner's
// binding, so the slider follows the owner again at its next change:
//     LSlider { label: "Thumbnail size"; stops: Theme.tileSizes; stopValue: view.tileSize
//               onStopMoved: size => view.tileSize = size }
// Its accessible name is "<label>, <stop>", as the template's value is the stop's index.
//
// With fewer than two stops it is the template's slider (`from`, `to`, `stepSize`, `value`,
// `moved()`), named `label`; the template's writes keep a binding of `value` too.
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
    // The only values it takes, ascending; fewer than two for a continuous slider.
    property var stops: []
    // With stops: the owner's value, in the stops' unit. The slider never sets it.
    property real stopValue: _stepped ? stops[0] : 0
    // With stops: the stop it shows now.
    readonly property real shownStop: _stepped
        ? stops[Math.max(0, Math.min(stops.length - 1, Math.round(value)))] : value

    // With stops: the user moved it to another stop, `value` (in the stops' unit).
    signal stopMoved(real value)

    readonly property bool _stepped: !!stops && stops.length >= 2

    // The stop nearest to `v` (`v` itself without stops).
    function nearestStop(v) {
        if (!_stepped)
            return v
        let best = stops[0]
        for (const s of stops) {
            if (Math.abs(s - v) < Math.abs(best - v))
                best = s
        }
        return best
    }

    to: _stepped ? stops.length - 1 : 1
    stepSize: _stepped ? 1 : 0
    snapMode: _stepped ? T.Slider.SnapAlways : T.Slider.NoSnap
    value: _stepped ? stops.indexOf(nearestStop(stopValue)) : 0
    // The template emits it only when its snapped value changes, so once per stop.
    onMoved: {
        if (_stepped)
            stopMoved(shownStop)
    }

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitHandleWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitHandleHeight + topPadding + bottomPadding)
    padding: Theme.spacing / 2
    focusPolicy: Qt.StrongFocus

    Accessible.name: _stepped ? label + ", " + shownStop : label

    // With stops, the keys step through the template's own increase() and decrease(), which keep
    // the owner's binding as its other writes do: Right and Up to the next stop, Left and Down to
    // the previous, Home and End to the first and the last.
    Keys.onPressed: event => {
        if (!_stepped)
            return
        const up = event.key === Qt.Key_Right || event.key === Qt.Key_Up
        const down = event.key === Qt.Key_Left || event.key === Qt.Key_Down
        const times = event.key === Qt.Key_Home || event.key === Qt.Key_End ? stops.length : 1
        if (!up && !down && times === 1)
            return
        const was = value
        for (let i = 0; i < times; ++i) {
            if (up || event.key === Qt.Key_End)
                increase()
            else
                decrease()
        }
        if (value !== was)
            moved()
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
            model: control._stepped ? control.stops : []
            Rectangle {
                required property var modelData
                required property int index
                readonly property real at: index / (control.stops.length - 1)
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
