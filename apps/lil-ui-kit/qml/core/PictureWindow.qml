// The picture window (APP-112, APP-143, APP-156; Appendix J "Large pictures", "The picture window"): an
// ordinary window with the picture of one panel in a ZoomView, and one line under it. It shows what its
// `source` (PictureSource) gives it and asks it for what the user wants, so it holds nothing of its
// own but its place. OpenPicture makes it, and there is one.
//
// Its place is `picture_window` in browser.json, read as it opens (ShellState.picturePlace moves it into
// view) and written a moment after it was moved, resized or maximised, and as it closes.
//
// Esc, W and the title bar close it. A key for another view, a note or another panel is its source's or
// the shell's, which bring LILITH's window to the front; this one stays. When a confirmation opens
// while the user is here, the window it shows in comes to the front, and until it is answered nothing
// here takes a key or a click, so that neither the confirmation nor a picture gets a key meant for
// the other.
//
// The picture fills the window at fit, a small one scaled up (ZoomView's `fills`). The next picture not
// there yet: the one before stays for a moment, fading (ZoomView's `lingerMs`). With no picture to show, the
// source's words stand in its place.
import QtQuick
import QtQuick.Layouts
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit

Window {
    id: win

    // The PictureSource shown, never null, and its picture, empty while it has words instead.
    required property var source
    readonly property var picture: source.shown || {path: "", name: "", kind: "other", line: ""}
    // How it was last shown when not minimised (OpenPicture.bringForward).
    property int _shownVisibility: Window.Windowed
    property bool _placed: false
    // The place as last read or written (_words).
    property string _kept

    function _words(place) {
        return JSON.stringify(place ? [place.x, place.y, place.width, place.height, place.screen, place.maximized] : null)
    }

    // Shown for the first time, where it was last.
    function open() {
        const kept = ShellState.pictureWindow(source.stateDir)
        const here = source.panel.Screen.name
        const was = JSON.parse(kept)
        DockLayout.placeWindow(win, (screens, margins) => JSON.parse(
            ShellState.picturePlace(kept, here, JSON.stringify(screens), JSON.stringify(margins))))
        _kept = _words(was)
        _placed = true
        visibility = was && was.maximized ? Window.Maximized : Window.Windowed
    }

    function keepPlace() {
        keepSoon.stop()
        if (source.stateDir === "")
            return
        const now = Object.assign(DockLayout.windowPlace(win), {maximized: _shownVisibility === Window.Maximized})
        if (_words(now) !== _kept && ShellState.setPictureWindow(source.stateDir, JSON.stringify(now)) === "")
            _kept = _words(now)
    }

    function _moved() {
        if (_placed)
            keepSoon.restart()
    }

    objectName: "pictureWindow"
    title: (source.shown ? picture.name + " — " : "") + "LILITH"
    // Not the panel's window, which QML gives a window by itself: this one would always lie over it.
    transientParent: null
    minimumWidth: 320
    minimumHeight: 240
    color: Theme.bg
    onClosing: source.close()
    onXChanged: _moved()
    onYChanged: _moved()
    onWidthChanged: _moved()
    onHeightChanged: _moved()
    onVisibilityChanged: {
        if (visibility === Window.Windowed || visibility === Window.Maximized || visibility === Window.FullScreen)
            _shownVisibility = visibility
        _moved()
    }

    Timer {
        id: keepSoon
        interval: 400
        onTriggered: win.keepPlace()
    }

    Connections {
        target: OpenPrompts
        function onCountChanged() {
            if (OpenPrompts.count === 0 || !win.active)
                return
            const panel = OpenPicture.confirmPanel
            const at = panel && panel.dialogPopup.visible ? panel : win.source.panel
            if (at.Window.window)
                OpenPicture.bringForward(at.Window.window)
        }
    }

    FocusScope {
        objectName: "pictureMain"
        anchors.fill: parent
        focus: true
        enabled: OpenPrompts.count === 0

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
                    win.source.close()
                break
            case Qt.Key_Left:
            case Qt.Key_Right:
            case Qt.Key_Home:
            case Qt.Key_End:
                event.accepted = true
                win.source.move(event.key)
                break
            }
        }

        ScopeKeys {
            anchors.fill: parent
            scope: "browser_review"
            bindings: win.source.bindings
            onAction: name => {
                if (name === "view.window")
                    win.source.close()
                else if (name !== "view.quick_look")
                    win.source.act(name)
            }

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                ZoomView {
                    id: zoom
                    objectName: "pictureView"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    focus: true
                    name: win.picture.name || win.source.words
                    mediaKind: win.picture.kind
                    quality: win.source.quality
                    fills: true
                    lingerMs: win.source.lingerMs
                    waiting: win.source.waiting

                    Column {
                        parent: zoom
                        anchors.centerIn: parent
                        width: parent.width - 4 * Theme.spacing
                        spacing: Theme.spacing

                        WordsText {
                            objectName: "pictureWords"
                            visible: text !== ""
                            text: win.source.words
                            color: Theme.text
                            font.pixelSize: Theme.fontSize + 8
                        }

                        WordsText {
                            objectName: "pictureHint"
                            visible: win.source.words !== "" && win.active
                            text: win.source.hint
                            color: Theme.textMuted
                            font.pixelSize: Theme.fontSize
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    Layout.margins: Theme.spacing / 2
                    Layout.leftMargin: Theme.spacing
                    Layout.rightMargin: Theme.spacing
                    spacing: Theme.spacing * 2

                    Text {
                        objectName: "pictureLine"
                        Layout.maximumWidth: win.width / 2
                        text: win.picture.line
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
                            objectName: "pictureMessage"
                            width: parent.width
                            visible: text !== ""
                            text: win.source.message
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
                            objectName: "picturePrevious"
                            glyph: "‹"
                            text: "Previous"
                            tip: "Previous (left arrow)"
                            onClicked: win.source.move(Qt.Key_Left)
                        }

                        LineButton {
                            objectName: "pictureNext"
                            glyph: "›"
                            text: "Next"
                            tip: "Next (right arrow)"
                            onClicked: win.source.move(Qt.Key_Right)
                        }
                    }
                }
            }
        }

        KeptView {
            view: zoom
            path: win.picture.path
            key: win.source.keepKey
        }
    }

    component WordsText: Text {
        width: parent.width
        textFormat: Text.PlainText
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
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
