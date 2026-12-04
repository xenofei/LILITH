// A chip (APP-156), such as a tag or a filter: role Button, its text (plain text) as its accessible
// name, in the tab chain. Space, Enter and Return press it (`clicked()`, the template's). A
// `removable` chip shows a × and asks to be removed (`removeRequested()`) with Delete or Backspace
// or a click on the ×; the owner removes it.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "../core/CoreGate.js" as CoreGate

T.AbstractButton {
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

    property bool removable: true

    signal removeRequested()

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    padding: Theme.spacing / 4
    leftPadding: Theme.spacing
    // The text stops where the remove target starts, so a click on its end presses the chip.
    rightPadding: removable ? removeArea.width : Theme.spacing
    focusPolicy: Qt.StrongFocus
    font.pixelSize: Theme.fontSize - 1
    font.family: Theme.fontFamily

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.description: removable ? "Delete removes it" : ""

    Keys.onReturnPressed: control.click()
    Keys.onEnterPressed: control.click()
    Keys.onDeletePressed: event => {
        if (control.removable)
            control.removeRequested()
        event.accepted = control.removable
    }
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Backspace && control.removable) {
            control.removeRequested()
            event.accepted = true
        }
    }

    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.enabled ? Theme.text : Theme.textMuted
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    background: Rectangle {
        implicitHeight: Theme.fontSize + Theme.spacing * 1.5
        radius: height / 2
        color: control.down ? Theme.bg : Theme.surfaceRaised
        opacity: control.enabled ? 1 : 0.6
        border.color: control.visualFocus ? Theme.focus : Theme.textMuted
        border.width: control.visualFocus ? Theme.focusWidth : 1
    }

    // The ×: a click on it removes, as Delete does; the chip is its accessible owner. A child of the
    // chip, not of its background, which is stacked under the chip and never sees the press.
    Text {
        id: remove
        visible: control.removable
        anchors.right: parent.right
        anchors.rightMargin: Theme.spacing / 2
        anchors.verticalCenter: parent.verticalCenter
        width: Theme.fontSize + Theme.spacing / 2
        horizontalAlignment: Text.AlignHCenter
        text: "×"
        textFormat: Text.PlainText
        color: control.enabled ? Theme.text : Theme.textMuted
        opacity: control.enabled ? 1 : 0.6
        font.pixelSize: Theme.fontSize + 1
        font.family: Theme.fontFamily
    }

    // Where a click on the × lands: the chip's height square at its right end, at least 24 x 24
    // (WCAG 2.5.8), past the glyph but inside the chip. A MouseArea, which takes the press from the
    // chip, where a TapHandler shares it and the chip clicks too.
    MouseArea {
        id: removeArea
        objectName: "removeArea"
        visible: control.removable
        enabled: control.removable && control.enabled
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        width: Math.max(height, remove.width + remove.anchors.rightMargin)
        onClicked: control.removeRequested()
    }
}
