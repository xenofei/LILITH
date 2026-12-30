// The docks' tab bar, handed to KDDockWidgets by the shim's DockFactory (APP-001, APP-012). It
// derives from KDDockWidgets' TabBarBase, whose mouse area sends clicks and drags to KDDockWidgets
// (which asks getTabIndexAtPosition), and draws its own tabs without Qt Quick Controls. Each tab
// is exposed as a page tab named after its dock (APP-156; spike 10 S0.7 read it this way), is in
// the tab chain, and Space, Enter or Return brings its panel to the front.
//
// Every tab stays in the bar, where it can be clicked: in a bar too narrow for them, the tabs first
// lose room around their names, then the longest names are cut. The title bar has the whole name of
// the panel in front.
import QtQuick
import Lilith.UiKit
import "qrc:/kddockwidgets/qtquick/views/qml/" as KDDW

KDDW.TabBarBase {
    id: root

    implicitHeight: 28

    // The widths of the tabs' whole names.
    readonly property var _names: {
        const names = []
        for (let i = 0; i < tabs.count; ++i) {
            const tab = tabs.itemAt(i)
            if (tab)
                names.push(tab.nameWidth)
        }
        return names
    }
    // The room at each side of a name.
    readonly property real _padding: {
        const free = width - _names.reduce((sum, name) => sum + name, 0)
        return Math.max(6, Math.min(Theme.spacing + 4, Math.floor(free / (2 * _names.length))))
    }
    // The most room a name gets: what the shorter ones leave, shared by the longest.
    readonly property real _nameRoom: {
        const names = _names.slice().sort((a, b) => a - b)
        let left = width - 2 * _padding * names.length
        for (let i = 0; i < names.length; ++i) {
            const share = Math.floor(left / (names.length - i))
            if (names[i] > share)
                return Math.max(0, share)
            left -= names[i]
        }
        return Infinity
    }

    // Called by KDDockWidgets: the tab item at `index`.
    function getTabAtIndex(index) {
        return tabs.itemAt(index)
    }

    // Called by KDDockWidgets: the index of the tab under `globalPoint`, or -1.
    function getTabIndexAtPosition(globalPoint) {
        for (let i = 0; i < tabs.count; ++i) {
            const tab = tabs.itemAt(i)
            if (tab && tab.contains(tab.mapFromGlobal(globalPoint.x, globalPoint.y)))
                return i
        }
        return -1
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.bg
    }

    Row {
        height: parent.height

        Repeater {
            id: tabs
            model: root.groupCpp ? root.groupCpp.tabBar.dockWidgetModel : 0

            Rectangle {
                id: tab

                required property int index
                required property string title
                readonly property int tabIndex: index
                readonly property bool current: index === root.currentTabIndex
                readonly property real nameWidth: Math.ceil(label.implicitWidth)

                width: label.width + 2 * root._padding
                height: root.height
                color: current ? Theme.surface : Theme.bg

                activeFocusOnTab: true

                Accessible.role: Accessible.PageTab
                Accessible.name: title
                Accessible.selected: current
                Accessible.onPressAction: root.currentTabIndex = tab.index

                Keys.onSpacePressed: root.currentTabIndex = tab.index
                Keys.onReturnPressed: root.currentTabIndex = tab.index
                Keys.onEnterPressed: root.currentTabIndex = tab.index

                border.color: Theme.focus
                border.width: activeFocus ? Theme.focusWidth : 0

                Rectangle {
                    width: parent.width
                    height: 2
                    color: tab.current ? Theme.accent : "transparent"
                }

                Text {
                    id: label
                    anchors.centerIn: parent
                    width: Math.min(tab.nameWidth, root._nameRoom)
                    text: tab.title
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: tab.current ? Theme.text : Theme.textMuted
                    font.pixelSize: Theme.fontSize
                }
            }
        }
    }
}
