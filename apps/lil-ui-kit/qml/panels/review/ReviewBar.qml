// The line above Review's takes (APP-112, APP-038, APP-156; Appendix J "Large pictures"): the four views
// as buttons, the one shown marked; in the Grid, the size of its pictures, a slider over
// Theme.tileSizes; and "Full screen". Each button's tooltip says what it shows and its key, which comes
// from the shortcut map. A button with nothing to show is off, and its tooltip still comes.
//
// It holds no state: the panel gives it `shownView`, `tilePx`, what is there (`canShow`, by view, and
// `canFillScreen`) and `bindings`, and does what it asks (`viewChosen(view)`, `sizeChosen(px)`,
// `fullScreenChosen()`). A click leaves the keyboard where it is (the panel gives it to the view
// chosen); Tab reaches each control. `keyboardLost()`: a control turned off or went while it had the
// keyboard. In a narrow panel the controls go on to a second line.
import QtQuick
import Lilith.UiKit

Flow {
    id: root

    property string shownView: "grid"
    property int tilePx: 256
    // {grid, loupe, compare, survey}: whether that view has something to show.
    property var canShow: ({})
    property bool canFillScreen: false
    property var bindings: []

    readonly property alias sizeSlider: slider
    readonly property alias fullScreenButton: fullScreen.button

    signal viewChosen(string view)
    signal sizeChosen(int px)
    signal fullScreenChosen()
    signal keyboardLost()

    // The button of `view`.
    function viewButton(view) {
        for (let i = 0; i < buttons.count; ++i) {
            if (buttons.itemAt(i).view === view)
                return buttons.itemAt(i).button
        }
        return null
    }

    // `words` and the key of `action`: "All takes (G)".
    function _tip(words, action) {
        const b = bindings.find(b => b.scope === "browser_review" && b.action === action)
        return b ? words + " (" + b.keys + ")" : words
    }

    objectName: "reviewBar"
    spacing: Theme.spacing

    Accessible.role: Accessible.ToolBar
    Accessible.name: "Views"

    Repeater {
        id: buttons
        model: [
            {view: "grid", text: "Grid", what: "All takes"},
            {view: "loupe", text: "Large", what: "One take large"},
            {view: "compare", text: "Compare", what: "Two takes side by side"},
            {view: "survey", text: "Survey", what: "Several takes, to drop the weaker ones"}
        ]
        delegate: BarButton {
            required property var modelData
            readonly property string view: modelData.view
            objectName: "reviewView_" + view
            text: modelData.text
            tip: root._tip(modelData.what, "view." + view)
            on: !!root.canShow[view]
            marked: root.shownView === view
            onClicked: root.viewChosen(view)
        }
    }

    Row {
        id: size
        visible: root.shownView === "grid"
        height: fullScreen.implicitHeight
        spacing: Theme.spacing / 2

        Text {
            anchors.verticalCenter: parent.verticalCenter
            text: "Size"
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.pixelSize: Theme.fontSize
        }

        LSlider {
            id: slider
            objectName: "reviewSize"
            anchors.verticalCenter: parent.verticalCenter
            width: 140
            focusPolicy: Qt.TabFocus
            label: "Picture size"
            stops: Theme.tileSizes
            stopValue: root.tilePx
            onStopMoved: px => root.sizeChosen(px)
            onActiveFocusChanged: if (!activeFocus && !visible) root.keyboardLost()
        }
    }

    BarButton {
        id: fullScreen
        objectName: "reviewFullScreen"
        text: "Full screen"
        tip: root._tip("The picture over the whole screen", "view.full_screen")
        on: root.canFillScreen
        onClicked: root.fullScreenChosen()
    }

    // A button with its tooltip: on an item that holds it, since a button that is off gets no hover.
    component BarButton: Item {
        id: holder
        property alias button: push
        property string text
        property string tip
        property bool on: true
        property bool marked: false

        signal clicked()

        implicitWidth: push.implicitWidth
        implicitHeight: push.implicitHeight

        HoverHandler { id: hover }

        LButton {
            id: push
            readonly property string tip: holder.tip
            readonly property bool marked: holder.marked
            readonly property alias tipShown: tipItem.visible
            // As wide as its word, so that a narrow panel needs two lines, not three.
            implicitWidth: implicitContentWidth + leftPadding + rightPadding
            horizontalPadding: 10
            text: holder.text
            enabled: holder.on
            focusPolicy: Qt.TabFocus
            Accessible.description: (holder.marked ? "Shown now. " : "") + holder.tip
            onClicked: holder.clicked()
            onActiveFocusChanged: if (!activeFocus && !enabled) root.keyboardLost()

            Rectangle {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                height: 3
                radius: Theme.radius
                visible: holder.marked
                color: Theme.accent
            }
        }

        PlainToolTip {
            id: tipItem
            visible: hover.hovered || push.visualFocus
            text: holder.tip
        }
    }
}
