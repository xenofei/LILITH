// grab_controls2: the controls the browse and review panels need, offscreen, for the reviewer: one
// grab of each control in its states (<grab dir>/controls2-<control>.png), the one with the
// keyboard focus marked "focused", and the popups open (controls2-combo-open.png,
// controls2-menu-open.png, controls2-popover-open.png).
import QtQuick
import QtQuick.Templates as T
import QtTest
import Lilith.UiKit

TestCase {
    id: tc
    name: "GrabControls2"
    when: windowShown
    width: 200
    height: 100

    FakeCore {
        id: fake
    }

    // A state's caption.
    component Caption: Text {
        color: Theme.textMuted
        font.pixelSize: Theme.fontSize - 1
        textFormat: Text.PlainText
    }

    // A row of one control's states, captioned on the left.
    component StateRow: Row {
        id: stateRow
        property string caption
        spacing: 16
        Caption {
            width: 110
            text: stateRow.caption
            anchors.verticalCenter: parent ? parent.verticalCenter : undefined
        }
    }

    Component {
        id: sheetWindow
        Window {
            id: win
            property Component sheet
            property alias loader: loader
            width: 720
            height: 420
            visible: true
            color: Theme.surface
            Loader {
                id: loader
                x: 16
                y: 16
                sourceComponent: win.sheet
                property var core: fake
            }
        }
    }

    Component {
        id: checkBoxes
        Column {
            spacing: 10
            property Item focusItem: focused
            StateRow { caption: "Unchecked"; LCheckBox { text: "Show every take" } }
            StateRow { caption: "Checked"; LCheckBox { text: "Show every take"; checked: true } }
            StateRow { caption: "Partly"; LCheckBox { text: "Some takes"; tristate: true; checkState: Qt.PartiallyChecked } }
            StateRow { caption: "Focused"; LCheckBox { id: focused; text: "Show every take" } }
            StateRow {
                caption: "Disabled"
                enabled: false
                LCheckBox { text: "Off" }
                LCheckBox { text: "On"; checked: true }
            }
            StateRow { caption: "Long text"; LCheckBox { width: 220; text: "A check box whose text is too long to fit its width" } }
        }
    }

    Component {
        id: sliders
        Column {
            id: sliderSheet
            spacing: 14
            property Item focusItem: focused
            StateRow { caption: "First stop"; LSlider { label: "Size"; stops: Theme.tileSizes; stopValue: 96 } }
            // As an owner holds it: a bound value that its handler sets.
            property real size: 256
            StateRow {
                caption: "Focused"
                LSlider {
                    id: focused
                    label: "Size"
                    stops: Theme.tileSizes
                    stopValue: sliderSheet.size
                    onStopMoved: size => sliderSheet.size = size
                }
            }
            StateRow { caption: "Last stop"; LSlider { label: "Size"; stops: Theme.tileSizes; stopValue: 512 } }
            StateRow { caption: "No stops"; LSlider { label: "Zoom"; value: 0.3 } }
            StateRow { caption: "Disabled"; enabled: false; LSlider { label: "Size"; stops: Theme.tileSizes; stopValue: 160 } }
        }
    }

    Component {
        id: combos
        Column {
            spacing: 10
            property Item focusItem: focused
            property alias box: focused
            StateRow { caption: "Closed"; LComboBox { label: "Sort by"; model: ["Name", "Date", "Rating"] } }
            StateRow { caption: "Focused"; LComboBox { id: focused; label: "Sort by"; model: ["Name", "Date added", "Rating"]; currentIndex: 1 } }
            StateRow { caption: "Disabled"; enabled: false; LComboBox { label: "Sort by"; model: ["Name"] } }
            StateRow { caption: "Long entry"; LComboBox { label: "Project"; width: 160; model: ["A project whose name is long"] } }
        }
    }

    Component {
        id: tabBars
        Column {
            spacing: 14
            property Item focusItem: focused.count > 2 ? focused.itemAt(2) : null
            StateRow { caption: "First shown"; LTabs { label: "Inspector"; titles: ["Info", "Versions", "Notes", "Links"] } }
            StateRow {
                caption: "Focused"
                LTabs { id: focused; label: "Inspector"; titles: ["Info", "Versions", "Notes", "Links"]; currentIndex: 1 }
            }
            StateRow {
                caption: "Disabled"
                enabled: false
                LTabs { label: "View"; titles: ["Grid", "Loupe", "Compare", "Survey"] }
            }
        }
    }

    Component {
        id: chips
        Column {
            spacing: 10
            property Item focusItem: focused
            StateRow { caption: "Removable"; LChip { text: "portrait" } LChip { text: "dusk" } }
            StateRow { caption: "Focused"; LChip { id: focused; text: "landscape" } }
            StateRow { caption: "Fixed"; LChip { text: "Rating ≥ 3"; removable: false } }
            StateRow { caption: "Disabled"; enabled: false; LChip { text: "portrait" } }
            StateRow { caption: "Long text"; LChip { width: 140; text: "a tag whose text is far too long" } }
        }
    }

    Component {
        id: starRows
        Column {
            id: starSheet
            spacing: 10
            property Item focusItem: focused
            StateRow { caption: "None"; LStars { value: 0 } }
            // As an owner holds it: a bound value that its handler sets.
            property int rating: 3
            StateRow {
                caption: "Focused, 3"
                LStars { id: focused; value: starSheet.rating; onRated: rating => starSheet.rating = rating }
            }
            StateRow { caption: "Five"; LStars { value: 5 } }
            StateRow { caption: "Disabled, 2"; enabled: false; LStars { value: 2 } }
        }
    }

    Component {
        id: dotRows
        Column {
            id: dotSheet
            spacing: 10
            property Item focusItem: focused
            StateRow { caption: "None"; LLabelDots {} }
            StateRow { caption: "Red"; LLabelDots { value: "red" } }
            StateRow { caption: "Yellow"; LLabelDots { value: "yellow" } }
            StateRow { caption: "Green"; LLabelDots { value: "green" } }
            StateRow { caption: "Blue"; LLabelDots { value: "blue" } }
            // As an owner holds it: a bound value that its handler sets.
            property string colour: "purple"
            StateRow {
                caption: "Focused, purple"
                LLabelDots { id: focused; value: dotSheet.colour; onLabelled: label => dotSheet.colour = label }
            }
            StateRow { caption: "Disabled, green"; enabled: false; LLabelDots { value: "green" } }
        }
    }

    Component {
        id: sections
        Column {
            spacing: 10
            property Item focusItem: focused.header
            StateRow {
                caption: "Focused, open"
                LSection {
                    id: focused
                    title: "Generation"
                    width: 300
                    Column {
                        spacing: 4
                        LCheckBox { text: "Show the seed" }
                        Caption { text: "Model, sampler and steps" }
                    }
                }
            }
            StateRow {
                caption: "Folded"
                LSection {
                    title: "File"
                    width: 300
                    expanded: false
                    LCheckBox { text: "Hidden while folded" }
                }
            }
            StateRow {
                caption: "Disabled"
                enabled: false
                LSection {
                    title: "Metadata"
                    width: 300
                    Caption { text: "Shown, not foldable" }
                }
            }
        }
    }

    Component {
        id: splits
        Column {
            spacing: 14
            property Item focusItem: null
            property alias across: across
            StateRow {
                caption: "Focused handle"
                LSplit {
                    id: across
                    width: 420
                    height: 100
                    Rectangle { T.SplitView.preferredWidth: 140; color: Theme.bg; Caption { anchors.centerIn: parent; text: "Folders" } }
                    Rectangle { T.SplitView.fillWidth: true; color: Theme.surfaceRaised; Caption { anchors.centerIn: parent; text: "Grid" } }
                }
            }
            StateRow {
                caption: "At rest"
                LSplit {
                    width: 420
                    height: 100
                    Rectangle { T.SplitView.preferredWidth: 140; color: Theme.surface; Caption { anchors.centerIn: parent; text: "Folders" } }
                    Rectangle { T.SplitView.fillWidth: true; color: Theme.bg; Caption { anchors.centerIn: parent; text: "Grid" } }
                }
            }
            StateRow {
                caption: "Up and down"
                LSplit {
                    orientation: Qt.Vertical
                    width: 420
                    height: 160
                    Rectangle { T.SplitView.preferredHeight: 70; color: Theme.bg; Caption { anchors.centerIn: parent; text: "Grid" } }
                    Rectangle { T.SplitView.fillHeight: true; color: Theme.surfaceRaised; Caption { anchors.centerIn: parent; text: "Filmstrip" } }
                }
            }
        }
    }

    Component {
        id: kindIcons
        Column {
            spacing: 10
            property Item focusItem: null
            Row {
                spacing: 20
                Repeater {
                    model: ["image", "video", "audio", "model_3d", "document", "text", "archive", "font", "other"]
                    Column {
                        required property string modelData
                        spacing: 4
                        KindIcon { id: icon; kind: parent.modelData; anchors.horizontalCenter: parent.horizontalCenter }
                        Caption { text: parent.modelData; anchors.horizontalCenter: parent.horizontalCenter }
                    }
                }
            }
            Row {
                spacing: 20
                KindIcon { kind: "image"; size: 96 }
                KindIcon { kind: "video"; size: 48 }
                KindIcon { kind: "font"; size: 24 }
            }
        }
    }

    Component {
        id: menuSheet
        Item {
            width: 400
            height: 300
            property Item focusItem: tile
            property alias menu: menu
            Rectangle {
                id: tile
                width: 96
                height: 96
                color: Theme.surfaceRaised
                activeFocusOnTab: true
                Accessible.role: Accessible.ListItem
                Accessible.name: "Paper crane"
                Caption { anchors.centerIn: parent; text: "A tile" }
            }
            LMenu {
                id: menu
                title: "Take"
                core: fake
                contextTarget: tile
                LMenuItem { text: "Copy" }
                LMenuItem { text: "Show in folder" }
                LMenuItem { text: "Pinned"; checkable: true; checked: true }
                LMenuItem { text: "Not checked"; checkable: true }
                LMenuItem { text: "Unavailable"; enabled: false }
            }
        }
    }

    Component {
        id: popoverSheet
        Item {
            width: 400
            height: 300
            property Item focusItem: filters
            property alias popover: popover
            LButton { id: filters; text: "Filters" }
            LPopover {
                id: popover
                anchorItem: filters
                title: "Filters"
                core: fake
                Column {
                    spacing: 6
                    LCheckBox { text: "Picks only" }
                    LCheckBox { text: "Rejects hidden"; checked: true }
                    LStars { value: 3 }
                    LLabelDots { value: "blue" }
                }
            }
        }
    }

    function save(win, name) {
        wait(300)
        // The focused state still shows its ring (a late window activation takes it away), unless
        // an open popup holds the focus.
        const focused = win.loader.item.focusItem
        if (focused && focused.activeFocus && focused.visualFocus !== undefined)
            verify(focused.visualFocus, "the focus ring shows on " + focused)
        const img = grabImage(win.contentItem)
        compare(img.width, Math.round(win.width * win.devicePixelRatio))
        const dir = TestFiles.env("LIL_GRAB_DIR") || TestFiles.env("LIL_GRAB_DEFAULT_DIR")
        verify(dir !== "", "a grab folder")
        verify(TestFiles.mkpath(dir))
        img.save(dir + "/" + name)
        verify(TestFiles.list(dir).indexOf(name) >= 0, "saved in " + dir)
    }

    function show(sheet, height) {
        const win = createTemporaryObject(sheetWindow, tc, {sheet: sheet, height: height || 420})
        win.requestActivate()
        tryVerify(() => win.active && win.loader.item, 5000, "the sheet is shown")
        // Settled: a focus given before the window's activation is done loses its Tab reason.
        wait(200)
        const item = win.loader.item
        if (item.focusItem) {
            item.focusItem.forceActiveFocus(Qt.TabFocusReason)
            tryVerify(() => item.focusItem.activeFocus, 2000)
        }
        return win
    }

    function grab(sheet, name, height) {
        save(show(sheet, height), name)
    }

    function test_grab_check_boxes() { grab(checkBoxes, "controls2-check-box.png", 300) } // spec: APP-156
    function test_grab_sliders() { grab(sliders, "controls2-slider.png", 260) } // spec: APP-156, APP-038
    function test_grab_combo_boxes() { grab(combos, "controls2-combo.png", 220) } // spec: APP-156
    function test_grab_tabs() { grab(tabBars, "controls2-tabs.png", 180) } // spec: APP-156
    function test_grab_chips() { grab(chips, "controls2-chip.png", 240) } // spec: APP-156
    function test_grab_stars() { grab(starRows, "controls2-stars.png", 200) } // spec: APP-143
    function test_grab_label_dots() { grab(dotRows, "controls2-label-dots.png", 320) } // spec: APP-143
    function test_grab_sections() { grab(sections, "controls2-section.png", 240) } // spec: APP-156
    function test_grab_kind_icons() { grab(kindIcons, "controls2-kind-icon.png", 220) } // spec: APP-038

    function test_grab_splits() { // spec: APP-156
        const win = show(splits, 440)
        // Its handle takes the focus by Tab: the first tab stop of the sheet.
        const across = win.loader.item.across
        let handle = null
        for (let item = win.contentItem.nextItemInFocusChain(true), n = 0; item && n < 20 && !handle;
             item = item.nextItemInFocusChain(true), ++n) {
            if (item.objectName === "splitHandle")
                handle = item
        }
        verify(handle, "a handle in the tab chain")
        handle.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => handle.activeFocus, 2000)
        save(win, "controls2-split.png")
    }

    function test_grab_combo_open() { // spec: APP-156
        const win = show(combos, 260)
        keyClick(Qt.Key_Space)
        tryVerify(() => win.loader.item.box.popup.opened, 2000)
        keyClick(Qt.Key_Down)
        save(win, "controls2-combo-open.png")
    }

    function test_grab_menu_open() { // spec: APP-156
        const win = show(menuSheet, 320)
        keyClick(Qt.Key_Menu)
        tryVerify(() => win.loader.item.menu.opened, 2000)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        save(win, "controls2-menu-open.png")
    }

    function test_grab_popover_open() { // spec: APP-156
        const win = show(popoverSheet, 320)
        win.loader.item.popover.open()
        tryVerify(() => win.loader.item.popover.opened, 2000)
        save(win, "controls2-popover-open.png")
    }
}
