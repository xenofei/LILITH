// The picture over the whole screen (APP-112, APP-143, APP-156; Appendix J "Large pictures"), from
// Review: FullScreenPicture and ReviewFullScreen. It opens with F and the bar's button, shows the
// panel's current take and follows it; the arrows, Home and End and its own buttons move the panel;
// the culling keys send what they send in the panel, once; what the panel says is said there; each way
// out puts the keyboard back; and it closes by itself when its picture, its panel or its place goes.
// The Asset browser's full screen is in tst_browser_large.qml. Offscreen only: these windows fill a
// screen.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

ReviewCase {
    id: tc
    name: "FullScreen"

    function shows(t, runId, take) {
        compare(current(t), [runId, take])
        tryCompare(part(t, "fullScreenPicture"), "path", takePath(runId, take))
    }

    // ---- in and out -----------------------------------------------------------------------------

    function test_f_fills_the_screen_with_the_current_take() { // spec: APP-112, APP-143
        const t = review()
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        verify(!full(t), "made only while it is open")
        const w = openFull(t)
        compare(w.visibility, Window.FullScreen)
        verify(w.flags & Qt.FramelessWindowHint, "without a frame")
        compare(w.transientParent, t.host)
        compare([w.width, w.height], [Screen.width, Screen.height])
        shows(t, r2, 3)
        const zoom = part(t, "fullScreenPicture")
        verify(zoom.activeFocus && zoom.quality)
        ready(t)
        compare(part(t, "fullScreenLine").text, "Round 2, take 3 of 4 · picked · rated 4 of 5")
        verify(zoom.height >= w.height - 60, "the picture has all but one line of the window")
        verify(Math.abs(zoom.pictureRect.height - zoom.height) < 1, "and fills it, though its original is smaller")
        // The panel keeps its view, its scope and the take's checks.
        compare([t.panel.shownView, t.panel.selection.scope], ["grid", "grid"])
        keyClick(Qt.Key_Home)
        tryVerify(() => find(t.panel, "currentQaLine").text !== "", 2000, "the checks still show in the panel")
    }

    function test_the_ways_out_data() {
        return [{tag: "Esc", out: t => keyClick(Qt.Key_Escape)}, {tag: "F", out: t => keyClick(Qt.Key_F)},
                {tag: "the button", out: t => mouseClick(part(t, "fullScreenClose"))},
                {tag: "the window is closed", out: t => full(t).close()}]
    }

    function test_the_ways_out(row) { // spec: APP-112, APP-143
        for (const view of ["grid", "loupe", "compare", "survey"]) {
            const t = review()
            show(t, view)
            openFull(t)
            row.out(t)
            closedOnto(t, () => view === "grid" ? t.panel.grid : t.panel[view], view + " has the keyboard")
            compare(t.panel.shownView, view, "Esc closes the window alone")
            t.host.visible = false
        }
    }

    function test_the_bars_button_opens_it() { // spec: APP-112
        const t = review()
        mouseClick(t.panel.viewBar.fullScreenButton)
        isOpen(t)
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid, "the grid has the keyboard, as before the click")
        // From the keyboard: back on the button.
        t.panel.viewBar.fullScreenButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        isOpen(t)
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.viewBar.fullScreenButton)
    }

    // A key held down acts once: F doesn't open and close, Esc doesn't leave the Large view too.
    function test_a_held_key_acts_once() { // spec: APP-143
        const t = review()
        show(t, "loupe")
        openFull(t)
        TestInput.keyRepeat(full(t), Qt.Key_F)
        TestInput.keyRepeat(full(t), Qt.Key_Escape)
        wait(30)
        verify(!!full(t), "the repeats close nothing")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.loupe)
        TestInput.keyRepeat(t.host, Qt.Key_Escape)
        TestInput.keyRepeat(t.host, Qt.Key_F)
        wait(30)
        compare([t.panel.shownView, full(t)], ["loupe", null])
    }

    function test_a_key_for_another_view_closes_it_and_shows_that_view_data() {
        return [{tag: "E", key: Qt.Key_E, view: "loupe"}, {tag: "C", key: Qt.Key_C, view: "compare"},
                {tag: "N", key: Qt.Key_N, view: "survey"}, {tag: "G", key: Qt.Key_G, view: "grid"}]
    }

    function test_a_key_for_another_view_closes_it_and_shows_that_view(row) { // spec: APP-143
        const t = review()
        openFull(t)
        keyClick(row.key)
        compare(t.panel.shownView, row.view)
        closedOnto(t, () => row.view === "grid" ? t.panel.grid : t.panel[row.view])
        compare(t.panel.selection.scope, row.view === "grid" ? "grid" : "active")
    }

    function test_the_note_key_closes_it_and_starts_the_note() { // spec: APP-165
        const t = review()
        show(t, "loupe")
        openFull(t)
        keyClick(Qt.Key_A)
        verify(!!t.panel.noteEditor, "a note is placed on the large picture")
        closedOnto(t, () => t.panel.noteEditor)
        compare(argsOf(t.core, "note.add").length, 0)
    }

    function test_nothing_to_show_opens_nothing() { // spec: APP-112
        const t = review("", null, sealedOnly("img_dock"))
        t.panel.forceActiveFocus()
        keyClick(Qt.Key_F)
        wait(50)
        verify(!full(t))
        // The signed-off version's picture in the Large view.
        show(t, "loupe")
        openFull(t)
        compare(part(t, "fullScreenPicture").path, "projects/p/assets/img_dock/v1.0.0/a.png")
        compare(part(t, "fullScreenLine").text, "Version 1.0.0")
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_P)
        compare(argsOf(t.core, "asset.mark").length, 0)
    }

    // ---- the other pictures ---------------------------------------------------------------------

    function test_the_keys_and_buttons_move_the_panel() { // spec: APP-112, APP-143
        const t = review()
        openFull(t)
        keyClick(Qt.Key_Right)
        shows(t, r2, 2)
        keyClick(Qt.Key_End)
        shows(t, r3, 2)
        compare(part(t, "fullScreenLine").text, "Round 3, take 2 of 2 · not flagged · not rated")
        keyClick(Qt.Key_Left)
        shows(t, r3, 1)
        keyClick(Qt.Key_Home)
        shows(t, r2, 1)
        mouseClick(part(t, "fullScreenNext"))
        shows(t, r2, 2)
        mouseClick(part(t, "fullScreenPrevious"))
        shows(t, r2, 1)
        verify(part(t, "fullScreenPicture").activeFocus, "a click on a button leaves the keyboard on the picture")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        compare(current(t), [r2, 1])
    }

    // As in the Large view: Home and End stay in the round, and the view is kept across takes.
    function test_from_the_large_view() { // spec: APP-112, APP-143
        const t = review()
        show(t, "loupe")
        openFull(t)
        keyClick(Qt.Key_End)
        shows(t, r2, 4)
        ready(t)
        const zoom = part(t, "fullScreenPicture")
        keyClick(Qt.Key_Plus)
        keyClick(Qt.Key_Plus)
        keyClick(Qt.Key_Plus)
        keyClick(Qt.Key_Plus)
        const was = zoom.zoom
        verify(was > 1, "zoomed in")
        keyClick(Qt.Key_Left)
        ready(t)
        verify(Math.abs(zoom.zoom - was) < 1e-6, "the zoom is kept")
        keyClick(Qt.Key_Return)
        verify(zoom.atFull || zoom.atFit, "Return switches fit and full")
    }

    // Compare has two pictures and Survey its set: those are the ones it moves through.
    function test_from_compare_and_survey() { // spec: APP-112, APP-141, APP-142
        const t = review()
        show(t, "compare")
        openFull(t)
        shows(t, r2, 1)
        keyClick(Qt.Key_Right)
        shows(t, r2, 2)
        compare(t.panel.compare.activeSide, "b")
        keyClick(Qt.Key_Right)
        shows(t, r2, 2)
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.compare.zoomB, "the active side has the keyboard")
        compare(t.panel.compare.activeSide, "b")
        show(t, "survey")
        openFull(t)
        keyClick(Qt.Key_End)
        shows(t, r2, 4)
        keyClick(Qt.Key_Right)
        shows(t, r2, 4)
        keyClick(Qt.Key_Home)
        shows(t, r2, 1)
    }

    function test_two_sealed_versions() { // spec: APP-141
        // The core's own asset, 1.0.0 and 1.1.0 sealed, without its open round.
        const all = Shapes.assetGetResult("p", "img_dock")
        const t = review("", null, Shapes.tool(Object.assign(all, {candidate_runs: all.candidate_runs.slice(0, 2)})))
        t.panel.compareVersions({ref: ref("img_dock"), versions: ["1.0.0", "1.1.0"]}, true)
        tryVerify(() => !!t.panel.compare && t.panel.compare.activeFocus, 2000)
        openFull(t)
        compare(part(t, "fullScreenLine").text, "Version 1.0.0")
        keyClick(Qt.Key_Right)
        compare(part(t, "fullScreenLine").text, "Version 1.1.0")
        keyClick(Qt.Key_P)
        compare(argsOf(t.core, "asset.mark").length, 0, "nothing marks a sealed version")
    }

    // The next picture not made yet: the one before stays a moment, never an empty window.
    function test_no_empty_window_between_two_pictures() { // spec: APP-112, P4c-R14
        const t = review()
        openFull(t)
        const zoom = part(t, "fullScreenPicture")
        ready(t)
        const middle = () => String(grabImage(full(t).contentItem).pixel(full(t).width / 2, full(t).height / 2))
        const was = middle()
        keyClick(Qt.Key_Right)
        compare(zoom.pictureState, "pending", "its answer is out")
        for (let i = 0; i < 4; ++i) {
            compare(middle(), was, "the picture before still shows")
            wait(15)
        }
        ready(t)
        compare(middle(), was, "both pictures are the same PNG")
        // One that takes longer says so: the take named in the line isn't the one before.
        keyClick(Qt.Key_Right)
        tryVerify(() => middle() !== was, 3000, "the placeholder after a while")
    }

    // ---- the culling keys -----------------------------------------------------------------------

    // What a key sends in the panel and in full screen, one call each.
    function test_the_culling_keys_send_the_same_call_data() {
        return [{tag: "P", key: Qt.Key_P}, {tag: "X", key: Qt.Key_X}, {tag: "U", key: Qt.Key_U}, {tag: "4", key: Qt.Key_4},
                {tag: "6", key: Qt.Key_6}, {tag: "P in Survey", key: Qt.Key_P, view: "survey"}]
    }

    function test_the_culling_keys_send_the_same_call(row) { // spec: APP-143
        const sent = withFull => {
            const t = review()
            if (row.view)
                show(t, row.view)
            if (withFull)
                openFull(t)
            keyClick(row.key)
            wait(50)
            const calls = argsOf(t.core, "asset.mark")
            compare(calls.length, 1)
            if (withFull)
                verify(!!full(t), "it stays open")
            t.host.visible = false
            return calls[0]
        }
        compare(sent(true), sent(false))
    }

    function test_shift_p_moves_on_and_the_picture_follows() { // spec: APP-143
        const t = review()
        openFull(t)
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        shows(t, r2, 2)
        compare(argsOf(t.core, "asset.mark"), [{project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick",
                                                review_view: "grid"}])
        // The re-read after it is shown in the line.
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
        keyClick(Qt.Key_Left)
        t.panel.detail.reload()
        answerRead(t, twoRounds("img_dock", {1: "pick"}))
        tryCompare(part(t, "fullScreenLine"), "text", "Round 2, take 1 of 4 · picked · not rated")
        verify(!!full(t), "a re-read closes nothing")
    }

    function test_what_the_panel_says_is_said_here() { // spec: APP-143
        const t = review()
        openFull(t)
        verify(!part(t, "fullScreenMessage").visible)
        keyClick(Qt.Key_P)
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.refusal("store.io", "The round is locked."))
        tryCompare(part(t, "fullScreenMessage"), "text", "1 edit wasn't applied: The round is locked.")
        compare(t.panel.message.text, part(t, "fullScreenMessage").text)
        verify(part(t, "fullScreenMessage").visible)
        // B, and Shift+A.
        keyClick(Qt.Key_B)
        t.core.respond(open(t.core, "collections.list")[0].id, Shapes.collectionsList([Shapes.quickCollection([])]))
        compare(argsOf(t.core, "collection.save").length, 1)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        compare(part(t, "fullScreenMessage").text, "Note pins hidden.")
        // Space is quick look's in the panel: here it does nothing.
        keyClick(Qt.Key_Space)
        verify(!t.panel.quickLook && !!full(t))
    }

    // ---- it closes by itself --------------------------------------------------------------------

    function test_it_closes_by_itself_data() {
        return [
            {tag: "the asset goes", end: t => t.core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "t_1"})},
            {tag: "the workspace changes", end: t => t.core.workspace = {id: "fedcba9876543210", path: "D:/art/other"}},
            {tag: "another asset is shown", end: t => t.panel.showView({ref: ref("img_gate"), view: "grid"}, false)},
            {tag: "the panel is hidden", end: t => t.panel.visible = false},
            {tag: "a confirmation opens", end: t => OpenPrompts.count += 1, after: () => OpenPrompts.count -= 1}
        ]
    }

    function test_it_closes_by_itself(row) { // spec: APP-112
        const t = review()
        openFull(t)
        row.end(t)
        tryVerify(() => !full(t), 3000, "closed")
        if (row.after)
            row.after()
    }

    // Never over a confirmation, whichever came first.
    function test_it_doesnt_open_over_a_confirmation() { // spec: APP-112, P4a-R10
        const t = review()
        OpenPrompts.count += 1
        keyClick(Qt.Key_F)
        wait(50)
        const opened = !!full(t)
        OpenPrompts.count -= 1
        verify(!opened)
    }

    // The user has gone back to the panel's window (on another screen): the keyboard stays there.
    function test_it_takes_no_keyboard_it_hasnt() { // spec: APP-112
        const t = review()
        openFull(t)
        t.host.requestActivate()
        const button = t.panel.viewBar.viewButton("survey")
        button.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => button.activeFocus && !full(t).activeFocusItem, 3000)
        full(t).close()
        tryVerify(() => !full(t), 2000)
        wait(50)
        verify(button.activeFocus)
    }

    function test_it_goes_with_the_panel() { // spec: APP-112
        const t = review()
        const w = openFull(t)
        let gone = false
        w.Component.destruction.connect(() => gone = true)
        t.host.destroy()
        tryVerify(() => gone, 3000)
    }

    function test_a11y() { // spec: APP-156
        const t = review()
        openFull(t)
        const root = full(t).contentItem
        compare(walk.report(root), [])
        compare(["fullScreenPrevious", "fullScreenNext", "fullScreenClose"].map(n => LilShim.accessibleOf(part(t, n)).name),
                ["Previous", "Next", "Close"])
        compare(LilShim.accessibleOf(part(t, "fullScreenMain")).name, "Full screen")
        for (const n of ["fullScreenPrevious", "fullScreenNext", "fullScreenClose"])
            verify(part(t, n).width >= 24 && part(t, n).height >= 24)
    }
}
