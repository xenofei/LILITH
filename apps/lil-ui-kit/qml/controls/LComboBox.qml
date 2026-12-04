// A drop-down choice (APP-156): role ComboBox (the template's), `label` as its accessible name (the
// shown text when there is no label), in the tab chain. The template's keys: Up and Down choose
// the previous or next entry, Space opens the list, where Up, Down and Enter or Return choose and
// Escape closes it; closing gives the focus back to the box. `model`, `textRole`, `valueRole`,
// `currentIndex`, `currentValue` and `activated(index)` are the template's. Entries show as plain
// text.
import QtQuick
import QtQuick.Templates as T
import Lilith.UiKit
import "../core/CoreGate.js" as CoreGate

T.ComboBox {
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

    // What the choice is for, as a screen reader says it.
    property string label

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding,
                             implicitIndicatorHeight + topPadding + bottomPadding)
    padding: Theme.spacing / 2
    leftPadding: Theme.spacing
    rightPadding: Theme.spacing + indicator.width + spacing
    spacing: Theme.spacing
    focusPolicy: Qt.StrongFocus
    font.pixelSize: Theme.fontSize
    font.family: Theme.fontFamily

    Accessible.name: label !== "" ? label : displayText

    delegate: T.ItemDelegate {
        id: entry
        required property var model
        required property int index
        width: ListView.view.width
        implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                                implicitContentWidth + leftPadding + rightPadding)
        implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                                 implicitContentHeight + topPadding + bottomPadding)
        padding: Theme.spacing / 2
        leftPadding: Theme.spacing
        rightPadding: Theme.spacing
        text: !control.textRole ? model.modelData
              : Array.isArray(control.model) ? model.modelData[control.textRole]
              : model[control.textRole]
        highlighted: control.highlightedIndex === index
        font: control.font
        Accessible.name: text

        contentItem: Text {
            text: entry.text
            textFormat: Text.PlainText
            font: entry.font
            color: Theme.text
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
        }

        background: Rectangle {
            color: entry.highlighted ? Theme.surfaceRaised : "transparent"
            radius: Theme.radius
            border.color: Theme.accent
            border.width: control.currentIndex === entry.index ? 1 : 0
        }
    }

    indicator: Text {
        x: control.width - width - Theme.spacing
        y: control.topPadding + (control.availableHeight - height) / 2
        // A glyph the bundled Inter holds, drawn small.
        text: "▼"
        textFormat: Text.PlainText
        color: control.enabled ? Theme.text : Theme.textMuted
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontSize - Theme.spacing / 2
    }

    contentItem: Text {
        text: control.displayText
        textFormat: Text.PlainText
        font: control.font
        color: control.enabled ? Theme.text : Theme.textMuted
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    background: Rectangle {
        implicitWidth: 18 * Theme.spacing
        implicitHeight: 2 * Theme.fontSize + Theme.focusWidth
        radius: Theme.radius
        color: control.down ? Theme.bg : Theme.surfaceRaised
        opacity: control.enabled ? 1 : 0.6
        border.color: control.visualFocus ? Theme.focus : Theme.surfaceRaised
        border.width: control.visualFocus ? Theme.focusWidth : 1
    }

    popup: T.Popup {
        y: control.height + Theme.spacing / 4
        width: control.width
        height: Math.min(contentItem.implicitHeight + topPadding + bottomPadding,
                         control.Window.height - topMargin - bottomMargin)
        topMargin: Theme.spacing
        bottomMargin: Theme.spacing
        padding: Theme.spacing / 4

        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: control.delegateModel
            currentIndex: control.highlightedIndex
            highlightMoveDuration: 0
            boundsBehavior: Flickable.StopAtBounds
        }

        background: Rectangle {
            color: Theme.surface
            radius: Theme.radius
            border.color: Theme.textMuted
            border.width: 1
        }
    }
}
