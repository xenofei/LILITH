// A split view (APP-156): the template's SplitView (its panes size themselves with the attached
// T.SplitView.preferredWidth or preferredHeight, T.SplitView.fillWidth and the like) with the kit's
// handle. A handle is a tab stop, role Grip, named `handleName`; on it the arrow keys move it by
// `keyStep`, as a drag does.
//
// Uncontrolled, as the template is: the panes' sizes are the split's own. A drag sets a pane's
// preferred size, and so do the keys (from script, which replaces a binding of it). Give a pane its
// first size, and keep sizes with the template's saveState() and restoreState(), not a binding.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit

T.SplitView {
    id: control

    // What a handle resizes, as a screen reader says it.
    property string handleName: "Resize"
    property real keyStep: 2 * Theme.spacing

    // Moves the handle `handle` by `by` pixels along the split: the pane that ends at it grows or
    // shrinks (within its minimum and maximum), or, when that pane is the one that fills, the pane
    // after it shrinks or grows.
    function moveHandle(handle, by) {
        const across = orientation === Qt.Horizontal
        const at = across ? handle.x : handle.y
        for (let i = 0; i < count - 1; ++i) {
            const before = itemAt(i)
            const end = across ? before.x + before.width : before.y + before.height
            if (Math.abs(end - at) > 1)
                continue
            const fills = across ? before.T.SplitView.fillWidth : before.T.SplitView.fillHeight
            const pane = fills ? itemAt(i + 1) : before
            const a = pane.T.SplitView
            // The split lays out at its next polish, so a size asked for by the key before this
            // one may not show yet: start from it.
            const preferred = across ? a.preferredWidth : a.preferredHeight
            const now = preferred >= 0 ? preferred : across ? pane.width : pane.height
            const least = Math.max(0, across ? a.minimumWidth : a.minimumHeight)
            const most = Math.min(across ? a.maximumWidth : a.maximumHeight, across ? width : height)
            const size = Math.max(least, Math.min(most, now + (fills ? -by : by)))
            if (across)
                a.preferredWidth = size
            else
                a.preferredHeight = size
            return
        }
    }

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    handle: Rectangle {
        id: grip
        objectName: "splitHandle"
        implicitWidth: control.orientation === Qt.Horizontal ? Theme.spacing / 2 + Theme.focusWidth : control.width
        implicitHeight: control.orientation === Qt.Horizontal ? control.height : Theme.spacing / 2 + Theme.focusWidth
        readonly property bool atRest: !activeFocus && !T.SplitHandle.pressed && !T.SplitHandle.hovered
        color: activeFocus ? Theme.focus : atRest ? Theme.surfaceRaised : Theme.textMuted
        activeFocusOnTab: true

        // At rest a line down its middle shows it against a pane of any ground colour (bg, surface
        // or surfaceRaised, the last of which its fill matches).
        Rectangle {
            visible: grip.atRest
            anchors.centerIn: parent
            width: control.orientation === Qt.Horizontal ? Theme.focusWidth : parent.width
            height: control.orientation === Qt.Horizontal ? parent.height : Theme.focusWidth
            color: Theme.textMuted
            opacity: 0.4
        }

        Accessible.role: Accessible.Grip
        Accessible.name: control.handleName
        Accessible.focusable: true

        Keys.onPressed: event => {
            const across = control.orientation === Qt.Horizontal
            if (event.key === (across ? Qt.Key_Right : Qt.Key_Down))
                control.moveHandle(grip, control.keyStep)
            else if (event.key === (across ? Qt.Key_Left : Qt.Key_Up))
                control.moveHandle(grip, -control.keyStep)
            else
                return
            event.accepted = true
        }
    }
}
