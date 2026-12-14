// The controls the browse and review panels need (APP-156): each works from the keyboard, has a
// role and a name and a place in the tab chain (A11yWalk), a writer is disabled while the core
// isn't ready (APP-034), a popup gives the focus back when it closes, a menu opens as a context
// menu, KindIcon has a glyph for every media kind (Appendix H) from the bundled font, and every
// text they show is plain text.
import QtQuick
import QtQuick.Templates as T
import QtTest
import Lilith.Shim
import Lilith.UiKit

TestCase {
    id: tc
    name: "Controls2"
    when: windowShown
    width: 640
    height: 480

    A11yWalk { id: walk }

    // The bundled face, as KindIcon draws with it, and the same with context font merging, which
    // draws a text that Inter can't draw whole in one fallback face that can (the qml preset has
    // the system's fonts folder). A text of letters and a glyph measures the same with both only
    // when Inter holds the glyph.
    FontMetrics {
        id: inter
        font.family: Theme.fontFamily
        font.pixelSize: 40
    }
    FontMetrics {
        id: interOrFallback
        font.family: Theme.fontFamily
        font.pixelSize: 40
        font.contextFontMerging: true
    }

    Component {
        id: otherWindow
        Window {
            width: 200
            height: 100
            visible: true
        }
    }

    Component {
        id: fakeComponent
        FakeCore {}
    }

    // Every control, in a visible window of its own, which takes the keyboard.
    Component {
        id: page
        Window {
            id: win
            width: 900
            height: 760
            visible: true
            color: Theme.surface
            property var core: null
            property alias column: column
            property alias checkBox: checkBox
            property alias slider: slider
            property alias combo: combo
            property alias tabs: tabs
            property alias chip: chip
            property alias stars: stars
            property alias dots: dots
            property alias section: section
            property alias inSection: inSection
            property alias split: split
            property alias firstPane: firstPane
            property alias kindIcon: kindIcon
            property alias opener: opener
            property alias tile: tile
            property alias popover: popover
            property alias inPopover: inPopover
            property alias menu: menu
            property alias copyItem: copyItem
            property alias revealItem: revealItem
            property int clicked: 0
            property int removed: 0
            property int rated: 0
            property int labelled: 0
            property int stopMoves: 0
            // What the page, as an owner, holds and binds its controls to; their handlers set it
            // while `take` is on.
            property bool take: true
            property real tileSize: 160
            property int page: 0
            property int rating: 2
            property string colour: ""
            property bool showSeed: true
            property int copied: 0
            property int revealed: 0

            Column {
                id: column
                // The controls' core (CoreGate.js), as a panel holds one.
                property var core: win.core
                x: 8
                y: 8
                spacing: 6

                LCheckBox { id: checkBox; requiresCore: true; text: "Show every take" }
                LSlider {
                    id: slider
                    requiresCore: true
                    label: "Thumbnail size"
                    stops: Theme.tileSizes
                    stopValue: win.tileSize
                    width: 260
                    onStopMoved: size => {
                        win.stopMoves++
                        if (win.take)
                            win.tileSize = size
                    }
                }
                LComboBox { id: combo; requiresCore: true; label: "Sort by"; model: ["Name", "Date", "Rating"] }
                LTabs { id: tabs; label: "Inspector"; titles: ["Info", "Versions", "Notes", "Links"]; currentIndex: win.page }
                LChip {
                    id: chip
                    requiresCore: true
                    text: "portrait"
                    onClicked: win.clicked++
                    onRemoveRequested: win.removed++
                }
                LStars {
                    id: stars
                    requiresCore: true
                    value: win.rating
                    onRated: rating => {
                        win.rated++
                        if (win.take)
                            win.rating = rating
                    }
                }
                LLabelDots {
                    id: dots
                    requiresCore: true
                    value: win.colour
                    onLabelled: label => {
                        win.labelled++
                        if (win.take)
                            win.colour = label
                    }
                }
                LSection {
                    id: section
                    title: "Generation"
                    expanded: win.showSeed
                    width: 300
                    LCheckBox { id: inSection; text: "Show the seed" }
                }
                LSplit {
                    id: split
                    width: 400
                    height: 60
                    handleName: "Resize the folders"
                    Rectangle { id: firstPane; T.SplitView.preferredWidth: 150; color: Theme.bg }
                    Rectangle { T.SplitView.fillWidth: true; color: Theme.surfaceRaised }
                }
                KindIcon { id: kindIcon; kind: "image" }
                LButton { id: opener; text: "Filters"; onClicked: popover.opened ? popover.close() : popover.open() }
                // A tile that holds a context menu.
                Rectangle {
                    id: tile
                    width: 96
                    height: 40
                    color: activeFocus ? Theme.focus : Theme.surfaceRaised
                    activeFocusOnTab: true
                    Accessible.role: Accessible.ListItem
                    Accessible.name: "Paper crane"
                }
            }

            LPopover {
                id: popover
                anchorItem: opener
                title: "Filters"
                core: win.core
                Column {
                    LCheckBox { id: inPopover; requiresCore: true; text: "Picks only" }
                    LCheckBox { text: "Rejects hidden" }
                }
            }

            LMenu {
                id: menu
                title: "Take"
                core: win.core
                contextTarget: tile
                LMenuItem { id: copyItem; requiresCore: true; text: "Copy"; onTriggered: win.copied++ }
                LMenuItem { id: revealItem; text: "Show in folder"; onTriggered: win.revealed++ }
            }
        }
    }

    function makePage(core) {
        const p = createTemporaryObject(page, tc, {core: core || createTemporaryObject(fakeComponent, tc)})
        p.requestActivate()
        tryVerify(() => p.active, 5000, "the page window is active")
        return p
    }

    function focusOn(item) {
        item.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => item.activeFocus, 2000, "the focus is on " + item)
    }

    function test_check_box_keyboard() { // spec: APP-156
        const p = makePage()
        focusOn(p.checkBox)
        for (const key of [Qt.Key_Space, Qt.Key_Return, Qt.Key_Enter]) {
            const was = p.checkBox.checked
            keyClick(key)
            compare(p.checkBox.checked, !was, "the check box flips with key " + key)
        }
    }

    // The x of the stop at `index` (of 4) on the page's slider.
    function stopX(s, index) {
        return s.leftPadding + s.handle.width / 2 + index / 4 * (s.availableWidth - s.handle.width)
    }

    function test_slider_keyboard() { // spec: APP-156, APP-038
        const p = makePage()
        const s = p.slider
        compare(s.from, 0, "the template runs over the stops' indices")
        compare(s.to, 4)
        compare(s.shownStop, 160)
        focusOn(s)
        const steps = [[Qt.Key_Right, 256], [Qt.Key_Right, 384], [Qt.Key_Left, 256], [Qt.Key_Up, 384],
                       [Qt.Key_Down, 256], [Qt.Key_End, 512], [Qt.Key_Right, 512], [Qt.Key_Home, 96],
                       [Qt.Key_Left, 96]]
        for (const [key, want] of steps) {
            keyClick(key)
            compare(s.shownStop, want, "key " + key + " steps to the stop " + want)
            compare(p.tileSize, want, "and the owner took it")
        }
        compare(p.stopMoves, 7, "a change of stop from the keyboard is one stopMoved; none at an end")
        compare(LilShim.accessibleOf(s).name, "Thumbnail size, 96")
        // A click between two stops lands on the nearer one.
        mouseClick(s, stopX(s, 2.4), s.height / 2)
        compare(s.shownStop, 256, "a click lands on the nearest stop")
        compare(p.tileSize, 256)
        compare(p.stopMoves, 8)
    }

    function test_slider_follows_its_owner_and_moves_once_per_stop() { // spec: APP-156
        const p = makePage()
        const s = p.slider
        focusOn(s)
        keyClick(Qt.Key_Right)
        compare(p.tileSize, 256)
        p.tileSize = 96
        compare(s.shownStop, 96, "a bound value follows its owner after a key")
        mouseClick(s, stopX(s, 3), s.height / 2)
        compare(p.tileSize, 384)
        p.tileSize = 160
        compare(s.shownStop, 160, "and after a click")

        // One signal per change of stop: none for a click on the shown stop, one for a drag across
        // one stop.
        const moves = p.stopMoves
        mouseClick(s, stopX(s, 1), s.height / 2)
        compare(p.stopMoves, moves, "a click on the shown stop changes nothing")
        mouseDrag(s, stopX(s, 1), s.height / 2, stopX(s, 2) - stopX(s, 1), 0)
        compare(p.stopMoves, moves + 1, "a drag across one stop is one stopMoved")
        compare(p.tileSize, 256)
    }

    Component {
        id: oneStop
        Window {
            visible: true
            width: 300
            height: 100
            property alias slider: lone
            LSlider { id: lone; label: "Size"; stops: [96]; width: 200 }
        }
    }

    function test_slider_with_one_stop_is_continuous() { // spec: APP-156
        const w = createTemporaryObject(oneStop, tc)
        const s = w.slider
        compare(s.to, 1, "fewer than two stops count as none")
        compare(s.stepSize, 0)
        verify(!isNaN(s.handle.x), "the handle has a place")
        for (let i = 0; i < s.background.children.length; ++i)
            verify(!isNaN(s.background.children[i].x), "no tick without stops")
    }

    function test_combo_box_keyboard() { // spec: APP-156
        const p = makePage()
        focusOn(p.combo)
        let activated = []
        p.combo.activated.connect(i => activated.push(i))
        keyClick(Qt.Key_Down)
        compare(p.combo.currentIndex, 1, "Down chooses the next entry")
        keyClick(Qt.Key_Up)
        compare(p.combo.currentIndex, 0, "Up the previous one")
        keyClick(Qt.Key_Space)
        tryVerify(() => p.combo.popup.opened, 2000, "Space opens the list")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !p.combo.popup.visible, 2000, "Return chooses and closes the list")
        compare(p.combo.currentIndex, 2)
        compare(p.combo.displayText, "Rating")
        tryVerify(() => p.combo.activeFocus, 2000, "the focus is back on the box")
        keyClick(Qt.Key_Space)
        tryVerify(() => p.combo.popup.opened, 2000)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !p.combo.popup.visible, 2000, "Escape closes the list")
        compare(p.combo.currentIndex, 2, "without a choice")
        tryVerify(() => p.combo.activeFocus, 2000, "and gives the focus back")
        compare(activated, [1, 0, 2])
    }

    function test_tabs_keyboard() { // spec: APP-156
        const p = makePage()
        compare(p.tabs.count, 4)
        focusOn(p.tabs.itemAt(0))
        const steps = [[Qt.Key_Right, 1], [Qt.Key_Right, 2], [Qt.Key_Left, 1], [Qt.Key_End, 3],
                       [Qt.Key_Right, 3], [Qt.Key_Home, 0], [Qt.Key_Left, 0]]
        for (const [key, want] of steps) {
            keyClick(key)
            compare(p.tabs.currentIndex, want, "key " + key + " shows the tab " + want)
            tryVerify(() => p.tabs.itemAt(want).activeFocus, 2000, "and focuses it")
        }
        // Tab moves on to the next tab, which Space shows.
        keyClick(Qt.Key_Tab)
        tryVerify(() => p.tabs.itemAt(1).activeFocus, 2000)
        compare(p.tabs.currentIndex, 0)
        keyClick(Qt.Key_Space)
        compare(p.tabs.currentIndex, 1, "Space shows the focused tab")
    }

    function test_tabs_follow_their_owner() { // spec: APP-156
        const p = makePage()
        focusOn(p.tabs.itemAt(0))
        keyClick(Qt.Key_Right)
        compare(p.tabs.currentIndex, 1)
        p.page = 3
        compare(p.tabs.currentIndex, 3, "a bound currentIndex follows its owner after an arrow key")
    }

    function test_chip_keyboard() { // spec: APP-156
        const p = makePage()
        focusOn(p.chip)
        keyClick(Qt.Key_Delete)
        compare(p.removed, 1, "Delete asks to remove it")
        keyClick(Qt.Key_Backspace)
        compare(p.removed, 2, "so does Backspace")
        for (const key of [Qt.Key_Space, Qt.Key_Return, Qt.Key_Enter])
            keyClick(key)
        compare(p.clicked, 3, "Space, Return and Enter press it")
        compare(p.removed, 2)
        p.chip.removable = false
        keyClick(Qt.Key_Delete)
        compare(p.removed, 2, "a chip that isn't removable stays")
    }

    function test_chip_click_on_the_cross_only_removes() { // spec: APP-156
        const p = makePage()
        let cross = null
        for (let i = 0; i < p.chip.children.length; ++i) {
            if (p.chip.children[i].text === "×")
                cross = p.chip.children[i]
        }
        verify(cross, "the chip shows a ×")
        mouseClick(cross)
        compare(p.removed, 1, "a click on the × asks to remove it")
        compare(p.clicked, 0, "and doesn't press the chip")
        mouseClick(p.chip, p.chip.leftPadding + 2, p.chip.height / 2)
        compare(p.clicked, 1, "a click on its text presses it")
        compare(p.removed, 1)

        // The target is at least 24 x 24 px, past the glyph: a click near its far corner removes too.
        let area = null
        for (let i = 0; i < p.chip.children.length; ++i) {
            if (p.chip.children[i].objectName === "removeArea")
                area = p.chip.children[i]
        }
        verify(area, "the chip has a remove target")
        verify(area.width >= 24 && area.height >= 24, "24 x 24 at least: " + area.width + " x " + area.height)
        verify(area.x < cross.x && area.y <= 0, "it reaches past the glyph")
        mouseClick(area, 1, 1)
        compare(p.removed, 2, "a click at the target's edge asks to remove it")
        compare(p.clicked, 1, "and doesn't press the chip")
    }

    function test_stars_keyboard() { // spec: APP-143, APP-156
        const p = makePage()
        focusOn(p.stars)
        const steps = [[Qt.Key_Right, 3], [Qt.Key_Up, 4], [Qt.Key_Right, 5], [Qt.Key_Right, 5],
                       [Qt.Key_Left, 4], [Qt.Key_Down, 3], [Qt.Key_0, 0], [Qt.Key_Left, 0],
                       [Qt.Key_5, 5], [Qt.Key_1, 1], [Qt.Key_2, 2], [Qt.Key_3, 3], [Qt.Key_4, 4],
                       [Qt.Key_6, 4], [Qt.Key_9, 4]]
        for (const [key, want] of steps) {
            keyClick(key)
            compare(p.stars.value, want, "key " + key + " rates " + want)
        }
        compare(p.rated, 11, "each change is a rating; none at an end, none for 6 to 9")
        compare(LilShim.accessibleOf(p.stars).name, "Rating, 4 of 5")
    }

    function test_label_dots_keyboard() { // spec: APP-143, APP-156
        const p = makePage()
        focusOn(p.dots)
        compare(p.dots.value, "")
        for (const want of ["red", "yellow", "green", "blue", "purple", ""]) {
            keyClick(Qt.Key_Right)
            compare(p.dots.value, want, "Right moves on to " + (want || "none"))
        }
        keyClick(Qt.Key_Left)
        compare(p.dots.value, "purple", "Left goes back round")
        keyClick(Qt.Key_Down)
        compare(p.dots.value, "", "Down moves on")
        keyClick(Qt.Key_Up)
        compare(p.dots.value, "purple", "Up goes back")
        compare(p.labelled, 9)
        // A list for assistive tools: the dots are its items, and exactly the chosen one is selected.
        const list = LilShim.accessibleOf(p.dots)
        compare(list.role, Accessible.List)
        compare(list.name, "Label")
        const dots = labelDots(p.dots)
        compare(dots.length, 6)
        const red = LilShim.accessibleOf(dots[1])
        compare(red.role, Accessible.ListItem)
        compare(red.name, "Red")
        compare(LilShim.accessibleOf(dots[0]).name, "None")
        compare(selectedDots(dots), ["purple"], "the chosen dot is the selected one")
        keyClick(Qt.Key_Right)
        compare(selectedDots(dots), [""], "and moves with the keys")
    }

    // The dots of an LLabelDots, none first; and the values of those that are selected. The shim's
    // accessibleOf has no selected state, so it is read from the attached Accessible.
    function labelDots(dotsControl) {
        const out = []
        const row = dotsControl.contentItem
        for (let i = 0; i < row.children.length; ++i) {
            if (row.children[i].modelData !== undefined)
                out.push(row.children[i])
        }
        return out
    }

    function selectedDots(dots) {
        return dots.filter(d => d.Accessible.selected).map(d => d.modelData)
    }

    function test_stars_follow_their_owner() { // spec: APP-143, APP-156
        const p = makePage()
        focusOn(p.stars)
        keyClick(Qt.Key_Right)
        compare(p.rating, 3)
        compare(p.stars.value, 3)
        p.rating = 0
        compare(p.stars.value, 0, "a bound value follows its owner after a user change")

        // A change the owner doesn't take isn't shown.
        p.take = false
        keyClick(Qt.Key_Right)
        compare(p.rated, 2, "the change is asked for")
        compare(p.stars.value, 0, "and the stars still show the owner's rating")
        mouseClick(p.stars, p.stars.leftPadding + 3.5 * (Theme.fontSize + Theme.spacing), p.stars.height / 2)
        compare(p.rated, 3)
        compare(p.stars.value, 0)
        compare(LilShim.accessibleOf(p.stars).name, "Rating, 0 of 5")
    }

    function test_label_dots_follow_their_owner() { // spec: APP-143, APP-156
        const p = makePage()
        focusOn(p.dots)
        keyClick(Qt.Key_Right)
        compare(p.colour, "red")
        compare(p.dots.value, "red")
        p.colour = "blue"
        compare(p.dots.value, "blue", "a bound value follows its owner after a user change")

        // A change the owner doesn't take isn't shown.
        p.take = false
        keyClick(Qt.Key_Right)
        compare(p.labelled, 2, "the change is asked for")
        compare(p.dots.value, "blue", "and the dots still show the owner's label")
        compare(selectedDots(labelDots(p.dots)), ["blue"])
    }

    function test_stars_click_shows_no_ring_and_tab_does() { // spec: APP-143, APP-156
        const p = makePage()
        focusOn(p.checkBox)
        const star = Theme.fontSize + Theme.spacing
        mouseClick(p.stars, p.stars.leftPadding + 3.5 * star, p.stars.height / 2)
        compare(p.stars.value, 4, "a click on the fourth star rates 4")
        compare(p.rated, 1)
        tryVerify(() => p.stars.activeFocus, 2000, "the click focuses it")
        verify(!p.stars.visualFocus, "without the ring")
        compare(p.stars.background.border.width, 0)

        focusOn(p.chip)
        keyClick(Qt.Key_Tab)
        tryVerify(() => p.stars.activeFocus, 2000, "Tab reaches it")
        verify(p.stars.visualFocus, "with the ring")
        compare(p.stars.background.border.width, Theme.focusWidth)
    }

    function test_label_dots_click_shows_no_ring_and_tab_does() { // spec: APP-143, APP-156
        const p = makePage()
        focusOn(p.checkBox)
        const dot = Theme.fontSize + Theme.spacing / 2
        // None, red, yellow, green: the fourth dot.
        mouseClick(p.dots, p.dots.leftPadding + 3 * (dot + Theme.spacing / 2) + dot / 2, p.dots.height / 2)
        compare(p.dots.value, "green", "a click on a dot chooses it")
        compare(p.labelled, 1)
        tryVerify(() => p.dots.activeFocus, 2000, "the click focuses it")
        verify(!p.dots.visualFocus, "without the ring")
        compare(p.dots.background.border.width, 0)

        focusOn(p.stars)
        keyClick(Qt.Key_Tab)
        tryVerify(() => p.dots.activeFocus, 2000, "Tab reaches it")
        verify(p.dots.visualFocus, "with the ring")
        compare(p.dots.background.border.width, Theme.focusWidth)
    }

    function test_section_keyboard() { // spec: APP-156
        const p = makePage()
        focusOn(p.section.header)
        verify(p.section.expanded)
        verify(p.inSection.visible, "an expanded section shows its content")
        keyClick(Qt.Key_Enter)
        verify(!p.section.expanded, "Enter folds it")
        verify(!p.inSection.visible, "and hides its content")
        keyClick(Qt.Key_Return)
        verify(p.section.expanded, "Return unfolds it")
        keyClick(Qt.Key_Space)
        verify(!p.section.expanded, "so does Space")
        keyClick(Qt.Key_Space)
        verify(p.section.expanded)
    }

    function test_section_follows_its_owner() { // spec: APP-156
        const p = makePage()
        focusOn(p.section.header)
        keyClick(Qt.Key_Enter)
        verify(!p.section.expanded, "Enter folds it")
        verify(p.showSeed, "the owner's value is its own")
        p.showSeed = false
        p.showSeed = true
        verify(p.section.expanded, "a bound expanded follows its owner after a fold")
        verify(p.inSection.visible)
    }

    function splitHandle(split) {
        for (let i = 0; i < split.children.length; ++i) {
            const found = (function find(item) {
                if (item.objectName === "splitHandle")
                    return item
                for (let j = 0; j < item.children.length; ++j) {
                    const f = find(item.children[j])
                    if (f)
                        return f
                }
                return null
            })(split.children[i])
            if (found)
                return found
        }
        return null
    }

    function test_split_keyboard() { // spec: APP-156
        const p = makePage()
        const handle = splitHandle(p.split)
        verify(handle, "the split has a handle")
        compare(p.firstPane.width, 150)
        focusOn(handle)
        keyClick(Qt.Key_Right)
        tryCompare(p.firstPane, "width", 150 + p.split.keyStep)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        tryCompare(p.firstPane, "width", 150 - p.split.keyStep)
    }

    function test_popover_returns_focus_on_escape() { // spec: APP-156
        const p = makePage()
        focusOn(p.opener)
        keyClick(Qt.Key_Space)
        tryVerify(() => p.popover.opened, 2000, "the anchor's button opens it")
        tryVerify(() => p.inPopover.activeFocus, 2000, "its first control takes the focus")
        verify(p.popover.y >= p.opener.height, "below its anchor")
        compare(LilShim.accessibleOf(p.popover.contentItem.parent).role, Accessible.Dialog)
        compare(LilShim.accessibleOf(p.popover.contentItem.parent).name, "Filters", "the popover is named")
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !p.popover.visible, 2000, "Escape closes it")
        tryVerify(() => p.opener.activeFocus, 2000, "and the focus is back on its anchor")
        verify(p.opener.visualFocus, "with the ring, as the keyboard left it")

        // Open again and closed by its anchor's own click.
        keyClick(Qt.Key_Space)
        tryVerify(() => p.popover.opened, 2000)
        mouseClick(p.opener)
        tryVerify(() => !p.popover.visible, 2000, "its anchor closes it")
        tryVerify(() => p.opener.activeFocus, 2000)
    }

    // A popover opened from a text field.
    Component {
        id: fieldPage
        Window {
            id: fieldWindow
            width: 400
            height: 300
            visible: true
            property alias field: field
            property alias popover: fieldPopover
            property int finished: 0
            Column {
                x: 8
                y: 8
                LButton { text: "Before" }
                LTextField { id: field; label: "Search"; width: 200; onEditingFinished: fieldWindow.finished++ }
            }
            LPopover {
                id: fieldPopover
                anchorItem: field
                title: "Suggestions"
                LCheckBox { text: "Picks only" }
            }
        }
    }

    function test_popover_gives_a_text_field_the_focus_back_without_finishing_it() { // spec: APP-156
        const w = createTemporaryObject(fieldPage, tc)
        w.requestActivate()
        tryVerify(() => w.active, 5000)
        focusOn(w.field)
        w.popover.open()
        tryVerify(() => w.popover.opened, 2000)
        tryVerify(() => !w.field.activeFocus, 2000, "the popover holds the focus")
        const finished = w.finished
        keyClick(Qt.Key_Escape)
        tryVerify(() => !w.popover.visible, 2000, "Escape closes it")
        tryVerify(() => w.field.activeFocus, 2000, "the field has the focus back")
        wait(50)
        compare(w.finished, finished, "and no editingFinished came of the round trip")
    }

    function test_a_press_in_another_window_closes_a_popover_or_a_menu() { // spec: APP-156
        const p = makePage()
        const other = createTemporaryObject(otherWindow, tc)
        tryVerify(() => other.visible)
        wait(50)
        p.popover.open()
        tryVerify(() => p.popover.opened, 2000)
        mouseClick(other.contentItem, 20, 20)
        tryVerify(() => !p.popover.visible, 2000, "a press in a floating dock closes the popover")

        p.menu.popup(p.tile, 0, p.tile.height)
        tryVerify(() => p.menu.opened, 2000)
        mouseClick(other.contentItem, 20, 20)
        tryVerify(() => !p.menu.visible, 2000, "and the menu")
    }

    function test_menu_as_context_menu() { // spec: APP-156
        const p = makePage()
        focusOn(p.tile)
        // A right click on the tile opens its menu there.
        mouseClick(p.tile, 20, 20, Qt.RightButton)
        tryVerify(() => p.menu.opened, 2000, "a right click opens the context menu")
        compare(LilShim.accessibleOf(p.menu.contentItem.parent).role, Accessible.PopupMenu)
        compare(LilShim.accessibleOf(p.menu.contentItem.parent).name, "Take", "the menu is named")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !p.menu.visible, 2000, "Escape closes it")
        tryVerify(() => p.tile.activeFocus, 2000, "and the focus is back on the tile")

        // The Menu key opens it from the keyboard; Down and Return trigger an entry.
        keyClick(Qt.Key_Menu)
        tryVerify(() => p.menu.opened, 2000, "the Menu key opens it")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !p.menu.visible, 2000, "triggering an entry closes it")
        compare(p.revealed, 1, "the second entry was triggered")
        compare(p.copied, 0)
        tryVerify(() => p.tile.activeFocus, 2000, "and the focus is back on the tile")
        verify(p.tile.T.ContextMenu.menu === p.menu, "the tile holds the menu")

        // So does Shift+F10; Return triggers the first entry.
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        tryVerify(() => p.menu.opened, 2000, "Shift+F10 opens it")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !p.menu.visible, 2000)
        compare(p.copied, 1, "the first entry was triggered")
        tryVerify(() => p.tile.activeFocus, 2000, "and the focus is back on the tile")

        // Another target takes the menu over; the tile lets it go.
        p.menu.contextTarget = p.opener
        verify(p.tile.T.ContextMenu.menu === null, "the tile no longer opens it")
        verify(p.opener.T.ContextMenu.menu === p.menu)
        keyClick(Qt.Key_Menu)
        wait(100)
        verify(!p.menu.visible, "the Menu key on the tile no longer opens it")
    }

    // Windows' Shift+F10 is a keyboard context menu event at the window's top-left, not a key press
    // (TestInput.keyboardContextMenu): it opens the menu where the Menu key does, below the tile.
    function test_menu_from_windows_shift_f10() { // spec: APP-156
        const p = makePage()
        focusOn(p.tile)
        keyClick(Qt.Key_Menu)
        tryVerify(() => p.menu.opened, 2000, "the Menu key opens it")
        const below = p.menu.contentItem.parent.mapToItem(p.tile, 0, 0)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !p.menu.visible, 2000)
        tryVerify(() => p.tile.activeFocus, 2000)
        TestInput.keyboardContextMenu(p)
        tryVerify(() => p.menu.opened, 2000, "the keyboard context menu event opens it")
        const at = p.menu.contentItem.parent.mapToItem(p.tile, 0, 0)
        compare(Qt.point(Math.round(at.x), Math.round(at.y)), Qt.point(Math.round(below.x), Math.round(below.y)),
                "where the Menu key opens it")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !p.menu.visible, 2000)
    }

    function test_requires_core_disables_writers() { // spec: APP-034, APP-156
        const core = createTemporaryObject(fakeComponent, tc)
        const p = makePage(core)
        const writers = [p.checkBox, p.slider, p.combo, p.chip, p.stars, p.dots, p.inPopover, p.copyItem]
        for (const c of writers)
            verify(c.enabled, "ready: " + c)
        verify(p.revealItem.enabled && p.tabs.enabled, "unmarked controls")

        core.connection = "reconnecting"
        for (const c of writers)
            verify(!c.enabled, "not ready: " + c)
        verify(p.revealItem.enabled, "an unmarked entry doesn't care")

        // A disabled writer ignores the keyboard.
        const rating = p.stars.value
        const asked = p.rated
        p.stars.forceActiveFocus(Qt.TabFocusReason)
        verify(!p.stars.activeFocus, "a disabled writer can't take the focus")
        keyClick(Qt.Key_5)
        compare(p.stars.value, rating, "no rating while the core is away")
        compare(p.rated, asked)

        core.connection = "ready"
        for (const c of writers)
            verify(c.enabled, "back: " + c)
    }

    Component {
        id: orphanPage
        Window {
            visible: true
            property alias stars: orphanStars
            property alias dots: orphanDots
            property alias chip: orphanChip
            Column {
                LStars { id: orphanStars; requiresCore: true }
                LLabelDots { id: orphanDots; requiresCore: true }
                LChip { id: orphanChip; requiresCore: true; text: "x" }
            }
        }
    }

    function test_requires_core_with_no_core_to_ask_stays_disabled() { // spec: APP-034
        const w = createTemporaryObject(orphanPage, tc)
        for (const c of [w.stars, w.dots, w.chip])
            verify(!c.enabled, "fails closed: " + c)
    }

    function test_kind_icon_has_a_glyph_for_every_media_kind() { // spec: APP-038
        const p = makePage()
        const icon = p.kindIcon
        const kinds = ["image", "video", "audio", "model_3d", "document", "text", "archive", "font", "other"]
        const glyphs = []
        const names = []
        for (const kind of kinds) {
            icon.kind = kind
            verify(icon.glyph !== "", kind + " has a glyph")
            verify(glyphs.indexOf(icon.glyph) < 0, kind + "'s glyph is its own: " + icon.glyph)
            glyphs.push(icon.glyph)
            const a = LilShim.accessibleOf(icon)
            compare(a.role, Accessible.Graphic, kind)
            verify(a.name !== "" && names.indexOf(a.name) < 0, kind + " has a name of its own: " + a.name)
            names.push(a.name)
        }
        for (const unknown of ["hologram", "toString", ""]) {
            icon.kind = unknown
            compare(icon.glyph, glyphs[kinds.indexOf("other")], "a kind it doesn't know shows other's glyph: " + unknown)
        }
    }

    function test_glyphs_are_in_the_bundled_font() { // spec: APP-038, APP-012
        compare(LilShim.resolvedFont(400).family, "Inter", "the controls' face resolves to the bundled Inter")
        const inInter = glyph => {
            const text = "Hamburgefonstiv " + glyph
            return inter.advanceWidth(text) === interOrFallback.advanceWidth(text)
        }
        verify(!inInter("⛶"), "a glyph Inter lacks measures apart, so the check can fail")
        const p = makePage()
        for (const kind of ["image", "video", "audio", "model_3d", "document", "text", "archive", "font", "other"]) {
            p.kindIcon.kind = kind
            for (const ch of p.kindIcon.glyph)
                verify(inInter(ch), kind + ": U+" + ch.codePointAt(0).toString(16).toUpperCase() + " is in Inter")
        }
        // Every other glyph the new controls draw (their texts are plain text, and the rest is ASCII).
        const drawn = {LCheckBox: "✓–", LMenuItem: "✓", LChip: "×", LStars: "★☆",
                       LComboBox: "▼", LSection: "▼▶"}
        compare(p.combo.indicator.text, "▼")
        for (const control in drawn) {
            for (const ch of drawn[control])
                verify(inInter(ch), control + ": U+" + ch.codePointAt(0).toString(16).toUpperCase() + " is in Inter")
        }
    }

    function test_a11y_walk_is_clean() { // spec: APP-156
        const p = makePage()
        compare(walk.report(p.column), [])
        verify(walk.interactiveCount(p.column) >= 14, "the walk saw the controls: " + walk.interactiveCount(p.column))

        // The open popover's controls too.
        p.popover.open()
        tryVerify(() => p.popover.opened, 2000)
        compare(walk.report(p.popover.contentItem), [])
        verify(walk.interactiveCount(p.popover.contentItem) >= 2)
        p.popover.close()
        tryVerify(() => !p.popover.visible, 2000)

        // And the open menu's entries.
        p.menu.popup(p.tile, 0, p.tile.height)
        tryVerify(() => p.menu.opened, 2000)
        compare(walk.report(p.menu.contentItem), [])
        compare(walk.interactiveCount(p.menu.contentItem), 2, "the walk saw both entries")
        p.menu.close()
    }

    // Markup that names, tags and other workspace text may hold: a bold tag and an image whose load
    // the test runner's network access manager would count.
    readonly property string markup: '<b>x</b><img src="http://127.0.0.1:9/probe.png" width="40" height="40">'

    Component {
        id: markupPage
        Window {
            visible: true
            width: 600
            height: 400
            property alias checkBox: checkBox
            property alias combo: combo
            property alias tabs: tabs
            property alias chip: chip
            property alias section: section
            property alias menu: menu
            Column {
                LCheckBox { id: checkBox; text: tc.markup }
                LComboBox { id: combo; label: "Probe"; model: [tc.markup] }
                LTabs { id: tabs; titles: [tc.markup] }
                LChip { id: chip; text: tc.markup }
                LSection { id: section; title: tc.markup; width: 400 }
            }
            LMenu {
                id: menu
                LMenuItem { text: tc.markup }
            }
        }
    }

    function textShowing(item, want) {
        for (let i = 0; i < item.children.length; ++i) {
            const c = item.children[i]
            if (c.text === want && c.textFormat !== undefined && c.contentWidth !== undefined)
                return c
            const found = textShowing(c, want)
            if (found)
                return found
        }
        if (item.contentItem && item.contentItem.text === want)
            return item.contentItem
        return null
    }

    function test_markup_shows_as_written_and_loads_nothing() { // spec: APP-156, AI-222
        const before = TestFiles.networkRequests()
        const p = createTemporaryObject(markupPage, tc)
        p.menu.open()
        tryVerify(() => p.menu.opened, 2000)
        const shown = {checkBox: p.checkBox, combo: p.combo, tab: p.tabs.itemAt(0), chip: p.chip,
                       section: p.section, menuItem: p.menu.itemAt(0)}
        for (const name in shown) {
            const text = textShowing(shown[name], markup)
            verify(text, name + " shows the markup's text")
            compare(text.textFormat, Text.PlainText, name + " shows plain text")
        }
        wait(500)
        compare(TestFiles.networkRequests(), before, "no control loaded the <img>")
    }
}
