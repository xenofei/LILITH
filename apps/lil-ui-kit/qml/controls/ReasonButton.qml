// A button that can say why it is off. A disabled button gets neither the pointer nor the keyboard,
// so this holds the button and, while it is off with a reason (`why`), takes both for it: the reason
// is its tooltip, and a tab stop in the button's place says it to a screen reader.
//
//   on, why, text, name    whether it can be pressed, why not, its words, and its accessible name
//   clicked()              it was pressed
//   askedWhy()             its reason came up, once each time: it may be out of date by now
//   keyboardLost()         it turned off or went while it had the keyboard
// When it turns on while its reason has the keyboard, the button takes it.
import QtQuick
import Lilith.UiKit

Item {
    id: root

    property var core: null
    property bool on: true
    property string why
    property string text
    property string name: text

    readonly property alias button: button
    readonly property alias tip: tip
    readonly property bool _says: !on && why !== ""
    readonly property bool _shows: _says && (hover.hovered || activeFocus)

    signal clicked()
    signal askedWhy()
    signal keyboardLost()

    implicitWidth: button.implicitWidth
    implicitHeight: button.implicitHeight
    // Until the button has the keyboard: Qt doesn't let the item that has it stop being a stop.
    activeFocusOnTab: _says || activeFocus
    Accessible.ignored: !_says
    Accessible.role: Accessible.StaticText
    Accessible.name: name + ", off: " + why

    on_ShowsChanged: if (_shows) askedWhy()
    onVisibleChanged: if (!visible && (activeFocus || button.activeFocus)) keyboardLost()

    HoverHandler {
        id: hover
    }

    LButton {
        id: button
        anchors.fill: parent
        requiresCore: true
        core: root.core
        enabled: root.on
        text: root.text
        Accessible.name: root.name
        Accessible.description: root._says ? root.why : ""
        onClicked: root.clicked()
        onEnabledChanged: if (enabled && root.activeFocus) forceActiveFocus(Qt.OtherFocusReason)
        onActiveFocusChanged: if (!activeFocus && !(enabled && visible)) root.keyboardLost()
    }

    Rectangle {
        anchors.fill: parent
        visible: root.activeFocus
        color: "transparent"
        radius: Theme.radius
        border.color: Theme.focus
        border.width: Theme.focusWidth
    }

    PlainToolTip {
        id: tip
        visible: root._shows
        text: root.why
    }
}
