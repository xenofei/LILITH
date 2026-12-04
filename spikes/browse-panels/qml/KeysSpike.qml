// S0.4 (P4c-R16): a key handler on a panel root inside a KDDockWidgets dock, as ScopeKeys would
// be. The browser dock's root handles P, Space and 1 and holds a text field (LTextField), a button
// (LButton) and a grid; a second dock's root records whatever keys reach it. Real key events go to
// the window (QTest::keyClick) with the focus on each of: the grid, the panel root, the text field,
// the button. Recorded per key: what the handler got, what the other dock got, the field's text,
// the button's clicks, and where the focus was.
import QtQuick
import com.kdab.dockwidgets 2.0 as KDDW
import Lilith.UiKit
import SpikeProbe

Window {
    id: root

    required property string outPath

    width: 1280
    height: 800
    visible: true
    color: Theme.bg
    title: "LILITH spike 13: keys"

    readonly property var watched: [Qt.Key_P, Qt.Key_Space, Qt.Key_1]
    function keyName(k) { return k === Qt.Key_P ? "P" : k === Qt.Key_Space ? "Space" : k === Qt.Key_1 ? "1" : String(k) }

    KDDW.DockingArea {
        id: area
        anchors.fill: parent
        uniqueName: "spike13-keys"

        KDDW.DockWidget {
            id: browserDock
            uniqueName: "browser"
            title: "Asset browser"

            Rectangle {
                id: panel
                anchors.fill: parent
                color: Theme.surface
                activeFocusOnTab: true
                Accessible.role: Accessible.Pane
                Accessible.name: "Asset browser"

                property var got: []
                Keys.onPressed: event => {
                    if (root.watched.indexOf(event.key) >= 0) {
                        panel.got.push(root.keyName(event.key))
                        event.accepted = true
                    }
                }

                Column {
                    x: 16
                    y: 16
                    spacing: 12
                    LTextField {
                        id: field
                        label: "Search"
                        placeholderText: "Search"
                    }
                    LButton {
                        id: button
                        text: "Pick"
                        property int clicks: 0
                        onClicked: ++clicks
                    }
                    GridView {
                        id: grid
                        width: 400
                        height: 300
                        cellWidth: 100
                        cellHeight: 100
                        activeFocusOnTab: true
                        model: 12
                        Accessible.role: Accessible.List
                        Accessible.name: "Assets"
                        delegate: Rectangle {
                            required property int index
                            width: 92
                            height: 92
                            color: Theme.surfaceRaised
                            Accessible.role: Accessible.Row
                            Accessible.name: "asset " + index
                        }
                    }
                }
            }
        }

        KDDW.DockWidget {
            id: otherDock
            uniqueName: "other"
            title: "Inspector"

            Rectangle {
                id: other
                anchors.fill: parent
                color: Theme.surface
                property var got: []
                Keys.onPressed: event => other.got.push(root.keyName(event.key))
            }
        }

        Component.onCompleted: {
            addDockWidget(browserDock, KDDW.KDDockWidgets.Location_OnLeft)
            addDockWidget(otherDock, KDDW.KDDockWidgets.Location_OnRight)
        }
    }

    function inside(item, ancestor) {
        for (let p = item; p; p = p.parent) {
            if (p === ancestor)
                return true
        }
        return false
    }
    // GridView gives its current tile the focus, so a tile in the grid counts as the grid.
    function focusName() {
        const f = root.activeFocusItem
        return f === grid ? "grid" : f && f !== grid && inside(f, grid) ? "grid (its current tile)"
             : f === panel ? "panel root" : f === field ? "text field"
             : f === button ? "button" : f ? String(f) : "none"
    }

    function runCases() {
        const targets = [["grid", grid], ["panel root", panel], ["text field", field], ["button", button]]
        const rows = []
        for (const [name, item] of targets) {
            for (const key of root.watched) {
                panel.got = []
                other.got = []
                field.text = ""
                button.clicks = 0
                item.forceActiveFocus(Qt.TabFocusReason)
                const before = focusName()
                Probe.keyClick(root, key)
                rows.push({focus: name, focus_before: before, key: keyName(key),
                           handler_got: panel.got.slice(), other_dock_got: other.got.slice(),
                           field_text: field.text, button_clicks: button.clicks,
                           button_visual_focus: button.visualFocus, focus_after: focusName()})
            }
        }
        const received = (focus, key) => rows.find(r => r.focus === focus && r.key === key).handler_got.length === 1
        const answer = {
            handler_gets_all_with_focus_on_grid: watched.every(k => received("grid", keyName(k))),
            handler_gets_all_with_focus_on_panel_root: watched.every(k => received("panel root", keyName(k))),
            handler_gets_none_with_focus_in_text_field: watched.every(k => !received("text field", keyName(k))),
            text_field_typed: rows.filter(r => r.focus === "text field").map(r => r.field_text),
            button_space: rows.find(r => r.focus === "button" && r.key === "Space"),
            button_p_and_1_reach_handler: received("button", "P") && received("button", "1"),
            other_dock_got_nothing: rows.every(r => r.other_dock_got.length === 0)
        }
        Probe.writeText(root.outPath, JSON.stringify({mode: "keys", platform: Probe.platformName(),
                                                      window_active: root.active, rows: rows, answer: answer}, null, 1))
        Probe.quit(0)
    }

    Timer {
        id: start
        interval: 50
        repeat: true
        property int tries: 0
        onTriggered: {
            ++tries
            if (!root.active)
                Probe.activate(root)
            if ((root.active && grid.width > 0 && panel.width > 0) || tries > 100) {
                stop()
                root.runCases()
            }
        }
    }
    Component.onCompleted: start.start()
}
