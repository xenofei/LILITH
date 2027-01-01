// Large pictures in Review (APP-112, APP-143, APP-038; Appendix J "Large pictures"): the bar over the
// takes (the four views, the size, full screen), the size of the grid's pictures kept in
// browser.json, and the ways into the Large view (double click, Enter, the button on the picture,
// the bar) and out of it (Esc). Full screen itself is in tst_full_screen.qml.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

ReviewCase {
    id: tc
    name: "ReviewLarge"

    function isLarge(t, runId, take) {
        tryCompare(t.panel, "shownView", "loupe")
        tryVerify(() => !!t.panel.loupe && t.panel.loupe.zoomView.activeFocus, 2000, "the large picture has the keyboard")
        compare(current(t), [runId, take])
        tryCompare(t.panel.loupe.zoomView, "path", takePath(runId, take))
        compare(argsOf(t.core, "asset.mark").length, 0, "nothing is sent")
    }

    // ---- into the Large view --------------------------------------------------------------------

    function test_a_double_click_opens_the_take_large() { // spec: APP-112
        const t = review()
        const p = picture(t, r2, 3)
        mouseClick(p)
        compare(current(t), [r2, 3])
        compare(t.panel.shownView, "grid", "one click chooses")
        mouseClick(p)
        isLarge(t, r2, 3)
    }

    function test_a_slow_second_click_is_two_clicks() { // spec: APP-112
        const t = review()
        const p = picture(t, r2, 3)
        mouseClick(p)
        wait(Qt.styleHints.mouseDoubleClickInterval + 100)
        mouseClick(p)
        wait(50)
        compare(t.panel.shownView, "grid")
        compare(current(t), [r2, 3])
        // Nor are two quick clicks on two takes.
        mouseClick(picture(t, r2, 1))
        mouseClick(picture(t, r2, 2))
        wait(50)
        compare(t.panel.shownView, "grid")
        compare(current(t), [r2, 2])
    }

    // The first click of a take half out of view scrolls nothing under the second one.
    function test_a_double_click_on_a_cut_off_take_opens_that_take() { // spec: APP-112
        const t = review("", {width: 700, height: 620})
        settle(t)
        const p = picture(t, r2, 3)
        const y = p.mapToItem(t.panel.grid, 0, 0).y
        verify(y < t.panel.grid.height - 12 && y + p.height > t.panel.grid.height, "take 3 is cut off at the bottom")
        mouseClick(p, 20, 6)
        mouseClick(p, 20, 6)
        isLarge(t, r2, 3)
    }

    // Scrolled away from in the time a second click has: it isn't scrolled back.
    function test_the_wheel_after_a_click_has_the_last_word() { // spec: APP-112
        const t = review("", {width: 700, height: 620})
        settle(t)
        const g = t.panel.grid
        mouseClick(picture(t, r2, 1))
        for (let i = 0; i < 6; ++i)
            mouseWheel(g, g.width / 2, g.height / 2, 0, -120)
        wait(Qt.styleHints.mouseDoubleClickInterval + 50)
        tryVerify(() => !g.moving, 3000, "the wheel's scrolling is over")
        const y = g.contentY
        verify(picture(t, r2, 1).mapToItem(g, 0, 0).y < 0, "the take is cut off at the top: " + y)
        wait(Qt.styleHints.mouseDoubleClickInterval + 50)
        compare(g.contentY, y, "and stays there")
        compare(current(t), [r2, 1], "it is still the one chosen")
    }

    function test_enter_opens_the_chosen_take_data() {
        return [{tag: "Return", key: Qt.Key_Return}, {tag: "Enter", key: Qt.Key_Enter}]
    }

    function test_enter_opens_the_chosen_take(row) { // spec: APP-112, APP-143
        const t = review()
        keyClick(Qt.Key_Right)
        keyClick(row.key)
        isLarge(t, r2, 2)
    }

    function test_the_button_on_the_picture() { // spec: APP-112, APP-156
        const t = review()
        mouseMove(t.host.contentItem, 1, 1)
        const button = (run, take) => find(picture(t, run, take), "showLarge")
        tryVerify(() => button(r2, 1).visible, 2000, "on the chosen take")
        verify(!button(r2, 3).visible, "on no other take")
        mouseMove(picture(t, r2, 3), 100, 100)
        tryVerify(() => button(r2, 3).visible, 2000, "on the picture under the pointer")
        const b = button(r2, 3)
        verify(b.width >= 24 && b.height >= 24, "large enough to hit")
        const at = b.mapToItem(picture(t, r2, 3), 0, 0)
        const flag = find(picture(t, r2, 3), "takeFlag")
        verify(flag.visible && at.x >= flag.x + flag.width, "beside the Pick badge")
        const a = LilShim.accessibleOf(b)
        compare([a.role, a.name], [Accessible.Button, "Show large"])
        verify(!b.activeFocusOnTab, "the grid stays one tab stop")
        mouseClick(b)
        isLarge(t, r2, 3)
        // A screen reader's press does the same.
        keyClick(Qt.Key_Escape)
        tryVerify(() => t.panel.grid.activeFocus, 2000)
        verify(TestInput.accessiblePress(button(r3, 1)))
        isLarge(t, r3, 1)
    }

    // ---- and back -------------------------------------------------------------------------------

    function test_escape_goes_back_to_the_grid() { // spec: APP-112, APP-143
        const t = review()
        show(t, "loupe")
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Escape)
        compare(t.panel.shownView, "grid")
        tryVerify(() => t.panel.grid.activeFocus, 2000, "the grid has the keyboard")
        compare(current(t), [r2, 2])
        // Also while the tooltip under the pointer shows.
        const large = t.panel.viewBar.viewButton("loupe")
        mouseMove(large)
        mouseClick(large)
        tryVerify(() => large.tipShown, 3000, "its tooltip")
        keyClick(Qt.Key_Escape)
        compare(t.panel.shownView, "grid")
        // With the keyboard on one of its buttons too.
        show(t, "loupe")
        find(t.panel.loupe, "loupeFit").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        compare(t.panel.shownView, "grid")
    }

    function test_escape_while_a_note_is_written_keeps_the_view() { // spec: APP-165
        const t = review()
        show(t, "loupe")
        keyClick(Qt.Key_A)
        tryVerify(() => !!t.panel.noteEditor, 2000)
        keyClick(Qt.Key_Escape)
        verify(!t.panel.noteEditor, "the note is cancelled")
        compare(t.panel.shownView, "loupe")
        // The keyboard on a button while the note is placed: the view stays.
        t.panel.loupe.zoomView.forceActiveFocus()
        keyClick(Qt.Key_A)
        tryVerify(() => !!t.panel.noteEditor, 2000)
        find(t.panel.loupe, "loupeFit").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        compare(t.panel.shownView, "loupe")
        // Its save out: Esc does nothing.
        t.panel.noteEditor.forceActiveFocus()
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_X)
        t.panel._saveNote("x")
        keyClick(Qt.Key_Escape)
        compare(t.panel.shownView, "loupe")
        verify(!!t.panel.noteEditor && t.panel.noteEditor.busy, "its save is out")
    }

    function test_the_note_key_names_the_large_view() { // spec: APP-165
        const t = review()
        keyClick(Qt.Key_A)
        compare(t.panel.message.text, "Open a take large or in Compare to add a note.")
    }

    // ---- the bar --------------------------------------------------------------------------------

    readonly property var views: ["grid", "loupe", "compare", "survey"]

    function test_the_bar_shows_the_views_and_their_keys() { // spec: APP-112, APP-156
        const t = review()
        const bar = t.panel.viewBar
        verify(bar.visible)
        const tips = ["All takes (G)", "One take large (E)", "Two takes side by side (C)",
                      "Several takes, to drop the weaker ones (N)"]
        const words = ["Grid", "Large", "Compare", "Survey"]
        views.forEach((view, i) => {
            const b = bar.viewButton(view)
            compare([b.text, b.tip, b.enabled], [words[i], tips[i], true])
            compare(LilShim.accessibleOf(b).name, words[i])
            mouseClick(b)
            tryCompare(t.panel, "shownView", view)
            compare(views.filter(v => bar.viewButton(v).marked), [view], "the view shown is marked, alone")
            const shown = view === "grid" ? t.panel.grid : t.panel[view]
            tryVerify(() => shown.activeFocus, 2000, view + " has the keyboard")
        })
        compare([bar.fullScreenButton.text, bar.fullScreenButton.tip], ["Full screen", "The picture over the whole screen (F)"])
        compare(walk.report(t.panel, item => item.objectName === "showLarge"), [])
        // The size is the grid's.
        verify(!bar.sizeSlider.visible)
        show(t, "grid")
        verify(bar.sizeSlider.visible)
        mouseMove(bar.viewButton("loupe"))
        tryVerify(() => bar.viewButton("loupe").tipShown, 3000, "its tooltip")
    }

    function test_a_view_with_nothing_to_show_is_off() { // spec: APP-112
        const t = review("", null, sealedOnly("img_dock"))
        const bar = t.panel.viewBar
        compare(views.map(v => bar.viewButton(v).enabled), [false, true, false, false], "a signed-off version shows large")
        verify(!bar.fullScreenButton.enabled)
        mouseClick(bar.viewButton("loupe"))
        tryVerify(() => !!t.panel.loupe, 2000)
        verify(bar.fullScreenButton.enabled)
        // No asset, no bar.
        verify(!makePanel().panel.viewBar.visible)
    }

    function test_the_bar_in_a_narrow_panel() { // spec: APP-112, APP-156
        const t = review("", {width: 300, height: 700})
        const bar = t.panel.viewBar
        const items = views.map(v => bar.viewButton(v)).concat([bar.sizeSlider, bar.fullScreenButton])
        const rects = items.map(i => i.mapToItem(bar, Qt.rect(0, 0, i.width, i.height)))
        rects.forEach((r, i) => {
            verify(r.x >= 0 && r.x + r.width <= bar.width + 0.5 && r.y + r.height <= bar.height + 0.5, "inside the bar: " + i)
            if (items[i].text !== undefined)
                verify(r.width >= items[i].implicitWidth - 0.5, items[i].text + " isn't cut")
            for (let k = 0; k < i; ++k) {
                const o = rects[k]
                verify(r.x >= o.x + o.width || o.x >= r.x + r.width || r.y >= o.y + o.height || o.y >= r.y + r.height,
                       "no overlap: " + k + ", " + i)
            }
        })
        const top = bar.mapToItem(t.panel, 0, bar.height).y
        verify(t.panel.grid.mapToItem(t.panel, 0, 0).y >= top, "the takes stand under it")
    }

    // ---- the size -------------------------------------------------------------------------------

    // The chosen take's picture stands in the grid's view.
    function chosenInView(t) {
        const g = t.panel.grid
        const p = picture(t, g.currentRunId, g.currentTake)
        const y = p.mapToItem(g, 0, 0).y
        return y >= 0 && y + Math.min(p.height, g.height) <= g.height + 0.5
    }

    function test_the_size_is_one_setting_and_kept() { // spec: APP-038, APP-112
        const dir = TestFiles.newDir("review-size")
        TestFiles.write(dir + "/browser.json", JSON.stringify({version: 1, sources: {}, last_source: "all", loupe: "speed"}))
        const t = review(dir)
        compare(t.panel.grid.picturePx, 256, "256 when none is kept")
        compare(t.panel.viewBar.sizeSlider.stops, Theme.tileSizes)
        const slider = t.panel.viewBar.sizeSlider
        slider.forceActiveFocus()
        keyClick(Qt.Key_Right)
        compare(t.panel.grid.picturePx, 384)
        const kept = JSON.parse(TestFiles.read(dir + "/browser.json"))
        compare([kept.review_tile_px, kept.last_source, kept.loupe], [384, "all", "speed"], "written alone")
        // The browser's own write keeps it, and another panel reads it.
        compare(ShellState.setBrowserState(dir, JSON.stringify({sources: {}, last_source: "inbox"})), "")
        compare(review(dir).panel.grid.picturePx, 384)
    }

    function test_the_chosen_take_stays_in_view_data() {
        return [{tag: "96", key: Qt.Key_Home, px: 96}, {tag: "512", key: Qt.Key_End, px: 512}]
    }

    function test_the_chosen_take_stays_in_view(row) { // spec: APP-038
        const t = review()
        // The last take of all.
        keyClick(Qt.Key_End)
        settle(t)
        verify(chosenInView(t))
        const asked = argsOf(t.core, "app/thumbs.request").length
        t.panel.viewBar.sizeSlider.forceActiveFocus()
        keyClick(row.key)
        settle(t)
        compare(t.panel.grid.picturePx, row.px)
        compare(current(t), [r3, 2])
        tryVerify(() => chosenInView(t), 2000, "the chosen take is in view")
        const cell = t.panel.grid.cellOf(r3, 2)
        compare([cell.width, find(cell, "takePicture").width, t.panel.grid.tier], [row.px, row.px, row.px])
        verify(argsOf(t.core, "app/thumbs.request").slice(asked).some(a => a.tier === row.px), "asked at the new size")
    }

    function test_a_picture_is_never_wider_than_the_panel() { // spec: APP-112
        const dir = TestFiles.newDir("review-narrow")
        compare(ShellState.setReviewTilePx(dir, 512), "")
        const t = review(dir, {width: 300, height: 700})
        const p = picture(t, r2, 1)
        verify(p.width <= 300 - 2 * Theme.spacing && p.width > 200, "as wide as there is room: " + p.width)
        const x = p.mapToItem(t.panel, 0, 0).x
        verify(x >= 0 && x + p.width <= 300)
        // The setting stays; a wider panel shows it.
        t.host.width = 900
        tryCompare(t.panel.grid, "picturePx", 512)
    }

    // ---- opened at a take -----------------------------------------------------------------------

    function test_showView_opens_at_a_take() { // spec: APP-112, APP-147
        const t = makePanel()
        t.panel.showView({ref: ref("img_dock"), view: "loupe", run: r3, take: 2}, true)
        answerRead(t, twoRounds("img_dock"))
        tryCompare(t.panel.grid, "currentRunId", r3)
        settle(t)
        isLarge(t, r3, 2)
        // The asset shown already: at once, in the view asked.
        t.panel.showView({ref: ref("img_dock"), view: "grid", run: r2, take: 4}, true)
        tryVerify(() => String(current(t)) === String([r2, 4]), 2000)
        compare(t.panel.shownView, "grid")
        // One the round doesn't hold is read for twice more, then said.
        t.panel.showView({ref: ref("img_dock"), view: "grid", run: r2, take: 9}, true)
        answerRead(t, twoRounds("img_dock"))
        answerRead(t, twoRounds("img_dock"))
        tryCompare(t.panel.message, "text", "That take isn't open any more.")
        compare(current(t), [r2, 4])
    }
}
