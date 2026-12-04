// A check box (APP-156): role CheckBox (the template's), its text as its accessible name, in the
// tab chain; Space (the template's own), Enter and Return flip it. `tristate` and `checkState`
// are the template's: a partly checked box shows a dash.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "../core/CoreGate.js" as CoreGate

T.CheckBox {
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

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding,
                             implicitIndicatorHeight + topPadding + bottomPadding)
    padding: Theme.spacing / 2
    spacing: Theme.spacing
    focusPolicy: Qt.StrongFocus
    font.pixelSize: Theme.fontSize
    font.family: Theme.fontFamily

    Accessible.name: text

    Keys.onReturnPressed: control.click()
    Keys.onEnterPressed: control.click()

    indicator: Rectangle {
        implicitWidth: Theme.fontSize + Theme.spacing / 2
        implicitHeight: implicitWidth
        x: control.leftPadding
        y: control.topPadding + (control.availableHeight - height) / 2
        radius: Theme.radius
        color: control.checkState === Qt.Unchecked ? Theme.surfaceRaised : Theme.accent
        opacity: control.enabled ? 1 : 0.6
        border.color: control.visualFocus ? Theme.focus : Theme.textMuted
        border.width: control.visualFocus ? Theme.focusWidth : 1

        Text {
            anchors.centerIn: parent
            visible: control.checkState !== Qt.Unchecked
            text: control.checkState === Qt.PartiallyChecked ? "–" : "✓"
            textFormat: Text.PlainText
            color: Theme.bg
            font.pixelSize: Theme.fontSize
            font.bold: true
        }
    }

    contentItem: Text {
        leftPadding: control.indicator.width + control.spacing
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.enabled ? Theme.text : Theme.textMuted
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
}
