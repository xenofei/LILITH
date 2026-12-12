// An entry of an LMenu (APP-156): role MenuItem (the template's), its text as its accessible name;
// the menu moves to it with Up and Down, and Enter, Return or Space triggers it (`triggered()`, the
// template's). A checkable entry shows a check mark, and when any entry of its menu is checkable,
// every entry leaves room for the mark, so their texts line up. Its core is its menu's (LMenu's
// `core`). An entry that is off with a `reason` shows it under its text, in the muted colour, and
// it is its accessible description.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "../core/CoreGate.js" as CoreGate

T.MenuItem {
    id: control

    // Disabled unless the core is ready, whatever `enabled` says: the rule and how its core is
    // found are in CoreGate.js. Later panels mark their actions with this.
    property bool requiresCore: false
    property var core: null
    // Why it is off, in words ("" for none): shown only while it is off.
    property string reason
    readonly property bool _reasonShown: !control.enabled && control.reason !== ""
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
                             implicitContentHeight + (_reasonShown ? reasonLine.implicitHeight : 0)
                             + topPadding + bottomPadding,
                             implicitIndicatorHeight + topPadding + bottomPadding)
    padding: Theme.spacing / 2
    leftPadding: Theme.spacing
    rightPadding: Theme.spacing
    spacing: Theme.spacing
    font.pixelSize: Theme.fontSize
    font.family: Theme.fontFamily

    // Whether any entry of its menu is checkable.
    readonly property bool _markColumn: {
        const m = control.menu
        if (!m)
            return control.checkable
        for (let i = 0; i < m.count; ++i) {
            const entry = m.itemAt(i)
            if (entry && entry.checkable)
                return true
        }
        return false
    }

    Accessible.name: text
    Accessible.description: _reasonShown ? reason : ""

    indicator: Text {
        x: control.leftPadding
        y: control.topPadding + (control.availableHeight - height) / 2
        visible: control.checkable && control.checked
        text: "✓"
        textFormat: Text.PlainText
        color: Theme.text
        font: control.font
    }

    contentItem: Text {
        leftPadding: control._markColumn ? control.indicator.width + control.spacing : 0
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.enabled ? Theme.text : Theme.textMuted
        elide: Text.ElideRight
        verticalAlignment: control._reasonShown ? Text.AlignTop : Text.AlignVCenter

        // The reason, under the text.
        Text {
            id: reasonLine
            objectName: "menuItemReason"
            visible: control._reasonShown
            x: parent.leftPadding
            y: parent.height - height
            width: parent.width - parent.leftPadding
            text: control.reason
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize - 1
            font.family: control.font.family
        }
    }

    background: Rectangle {
        implicitWidth: 25 * Theme.spacing
        implicitHeight: 2 * Theme.fontSize + Theme.focusWidth
        radius: Theme.radius
        color: control.down ? Theme.bg : control.highlighted ? Theme.surfaceRaised : "transparent"
        border.color: Theme.focus
        border.width: control.highlighted && control.visualFocus ? Theme.focusWidth : 0
    }
}
