// One picture over the whole screen (APP-112, APP-143, APP-156; Appendix J "Large pictures"): a window
// without a frame, on the screen that `panel` is on, with the picture in a ZoomView and one line under
// it. It is made only while it is open. It knows neither Review nor the Asset browser: its owner gives
// it what to show and does what it asks, so it holds nothing of its own.
//
// In:
//   panel           the panel it belongs to: its window is the transient parent, its screen the one
//                   filled
//   picture         what to show, {path, name, kind (the media kind), line (what it is, in words)}, or
//                   null for nothing. Null for longer than a turn of the event loop (a re-read may take a
//                   picture away and give it back), it closes the window
//   quality         the Large view's setting, Quality or not
//   keepKey         pictures with the same key keep the place and the zoom (KeptView)
//   message         what the panel said last
//   bindings        the shortcut map
// Out:
//   window          the window, or null while it is closed
//   moveAsked(key)  Qt.Key_Left, Key_Right, Key_Home or Key_End, or a press of Previous (Left) or Next
//                   (Right)
//   actionAsked(name)   a key of the scope "browser_review" but F, and but Space, which does nothing here.
//                   A key of a view or of a note closes the window first
//   leaving(from)   it is about to close and has the keyboard: the owner puts it where it was in the
//                   panel's window, which then becomes the active one. `from` had it when the window opened
//                   (null when that item has gone)
// Functions: show() opens it (nothing while it is open, without a picture, or while a confirmation is
// open), close() closes it as the user does.
//
// Esc, F, Close and the system's own closing (Alt+F4) close it. It also closes by itself when the
// picture has gone, when the panel isn't shown any more, and when a confirmation opens (OpenPrompts):
// then, and with the panel hidden, `leaving` doesn't come: the panel's window is made active, and the
// keyboard is the dialog's, or stays with what that window shows now. When the user is in another window
// meanwhile (the panel's, on another screen), neither happens.
//
// The picture fills the window at fit, a small one scaled up (ZoomView's `fills`). The next picture not
// there yet: the one before stays for a moment (ZoomView's `lingerMs`), so going
// through pictures shows no empty window.
import QtQuick
import QtQuick.Layouts
import Lilith.UiKit

Item {
    id: root

    property Item panel: null
    property var picture: null
    property bool quality: true
    property string keepKey
    property string message
    property var bindings: []

    readonly property var window: maker.item

    signal moveAsked(int key)
    signal actionAsked(string name)
    signal leaving(Item from)

    // The last picture there was: one taken away for a moment doesn't empty the window.
    property var _last: null
    // What had the keyboard when the window opened.
    property Item _from: null

    function show() {
        if (maker.active || !picture || !panel || OpenPrompts.count > 0)
            return
        _last = picture
        _from = panel.Window.activeFocusItem
        maker.active = true
    }

    function close() {
        _end(panel && panel.visible)
    }

    // `back`: the keyboard goes back to where it was in the panel.
    function _end(back) {
        if (!maker.active)
            return
        // Not `window.active`: a window counts as active while its transient parent is.
        const home = panel && window.activeFocusItem ? panel.Window.window : null
        if (home && back)
            leaving(_from)
        _from = null
        maker.active = false
        if (home)
            home.requestActivate()
    }

    // The screen the panel's window is on, as `Window.screen` wants it: an entry of the
    // application's screens.
    function _screen() {
        const on = panel.Screen
        return Qt.application.screens.find(s => s.name === on.name && s.virtualX === on.virtualX && s.virtualY === on.virtualY)
               || Qt.application.screens[0]
    }

    visible: false
    onPictureChanged: {
        if (picture)
            _last = picture
        else
            gone.restart()
    }

    Timer {
        id: gone
        interval: 0
        onTriggered: if (!root.picture) root.close()
    }

    Connections {
        target: OpenPrompts
        function onCountChanged() {
            if (OpenPrompts.count > 0)
                root._end(false)
        }
    }

    Loader {
        id: maker
        active: false
        sourceComponent: Window {
            id: win
            readonly property var on: root._screen()
            objectName: "fullScreenWindow"
            title: "Full screen"
            transientParent: root.panel.Window.window
            // Its place and size too: without them it opens on the first screen whatever `screen` says.
            screen: on
            x: on.virtualX
            y: on.virtualY
            width: on.width
            height: on.height
            flags: Qt.Window | Qt.FramelessWindowHint
            visibility: Window.FullScreen
            color: Theme.bg
            onClosing: root.close()
            Component.onCompleted: requestActivate()

            FocusScope {
                objectName: "fullScreenMain"
                anchors.fill: parent
                focus: true

                Accessible.role: Accessible.Pane
                Accessible.name: win.title

                // A key held down since before the window opened, or after it closed, acts once.
                Keys.onPressed: event => {
                    if ((event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) !== 0)
                        return
                    switch (event.key) {
                    case Qt.Key_Escape:
                        event.accepted = true
                        if (!event.isAutoRepeat)
                            root.close()
                        break
                    case Qt.Key_Left:
                    case Qt.Key_Right:
                    case Qt.Key_Home:
                    case Qt.Key_End:
                        event.accepted = true
                        root.moveAsked(event.key)
                        break
                    }
                }

                ScopeKeys {
                    anchors.fill: parent
                    scope: "browser_review"
                    bindings: root.bindings
                    onAction: name => {
                        if (name === "view.quick_look")
                            return
                        if (name.startsWith("view.") || name === "note.add")
                            root.close()
                        if (name !== "view.full_screen")
                            root.actionAsked(name)
                    }

                    ColumnLayout {
                        anchors.fill: parent
                        spacing: 0

                        ZoomView {
                            id: zoom
                            objectName: "fullScreenPicture"
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            focus: true
                            name: root._last.name
                            mediaKind: root._last.kind
                            quality: root.quality
                            fills: true
                            lingerMs: 500
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            Layout.margins: Theme.spacing / 2
                            Layout.leftMargin: Theme.spacing
                            Layout.rightMargin: Theme.spacing
                            spacing: Theme.spacing * 2

                            Text {
                                objectName: "fullScreenLine"
                                Layout.maximumWidth: win.width / 2
                                text: root._last.line
                                textFormat: Text.PlainText
                                elide: Text.ElideRight
                                maximumLineCount: 1
                                color: Theme.text
                                font.pixelSize: Theme.fontSize
                                Accessible.role: Accessible.StaticText
                                Accessible.name: text
                            }

                            // Its place stays without one, so the buttons stand at the right end.
                            Item {
                                Layout.fillWidth: true
                                implicitHeight: said.implicitHeight

                                Text {
                                    id: said
                                    objectName: "fullScreenMessage"
                                    width: parent.width
                                    visible: text !== ""
                                    text: root.message
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                    maximumLineCount: 1
                                    color: Theme.textMuted
                                    font.pixelSize: Theme.fontSize
                                    Accessible.role: Accessible.StaticText
                                    Accessible.name: text
                                }
                            }

                            Row {
                                spacing: Theme.spacing / 2

                                LineButton {
                                    objectName: "fullScreenPrevious"
                                    glyph: "‹"
                                    text: "Previous"
                                    tip: "Previous (left arrow)"
                                    onClicked: root.moveAsked(Qt.Key_Left)
                                }

                                LineButton {
                                    objectName: "fullScreenNext"
                                    glyph: "›"
                                    text: "Next"
                                    tip: "Next (right arrow)"
                                    onClicked: root.moveAsked(Qt.Key_Right)
                                }

                                LineButton {
                                    objectName: "fullScreenClose"
                                    glyph: "×"
                                    text: "Close"
                                    tip: "Close (Esc)"
                                    onClicked: root.close()
                                }
                            }
                        }
                    }
                }

                KeptView {
                    view: zoom
                    path: root._last.path
                    key: root.keepKey
                }
            }
        }
    }

    // A button of the line: an icon with a tooltip. A click leaves the keyboard on the picture.
    component LineButton: LIconButton {
        id: button
        property string tip
        focusPolicy: Qt.TabFocus
        font.pixelSize: Theme.fontSize + 9

        PlainToolTip {
            visible: button.hovered || button.visualFocus
            text: button.tip
        }
    }
}
