// The picture window (APP-112, APP-143, APP-156; Appendix J "Large pictures", "The picture window"), from
// Review: PictureWindow, PictureSource and ReviewPicture. It is an ordinary window, opens with W and the
// bar's button, shows the panel's current take and follows it, also while another tab covers the panel;
// the arrows, Home and End and its own buttons move the panel; the culling keys send what they send in
// the panel, once; what the panel says is said there; a key for another view or a note brings the panel
// to the front; each way out puts the keyboard back; nothing in it answers a confirmation; it
// closes with its panel and with LILITH's window alone; and when its picture goes it says so, and no key
// meets another picture. Where it opens is in tst_picture_place.qml, the
// Asset browser's in tst_browser_large.qml, several panels in tst_picture_window_shell.qml.
import QtQuick
import QtTest
import Lilith.Core
import Lilith.Shim
import Lilith.UiKit
import "CoreShapes.js" as Shapes

ReviewCase {
    id: tc
    name: "PictureWindowReview"

    function shows(t, runId, take) {
        compare(current(t), [runId, take])
        tryCompare(part(t, "pictureView"), "path", takePath(runId, take))
    }

    // ---- in and out -----------------------------------------------------------------------------

    function test_w_shows_the_current_take_in_a_window_of_its_own() { // spec: APP-112, APP-143
        const t = review()
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        verify(!win(t), "made only while it is open")
        const w = openWindow(t)
        compare(w.visibility, Window.Windowed)
        verify(!(w.flags & Qt.FramelessWindowHint), "with a title bar")
        compare(w.transientParent, null, "LILITH's window can stand in front of it")
        compare([w.minimumWidth, w.minimumHeight], [320, 240])
        compare(w.title, "t3.png — LILITH")
        shows(t, r2, 3)
        const zoom = part(t, "pictureView")
        verify(zoom.activeFocus && zoom.quality)
        ready(t)
        compare(part(t, "pictureLine").text, "Round 2, take 3 of 4 · picked · rated 4 of 5")
        verify(zoom.height >= w.height - 60, "the picture has all but one line of the window")
        verify(Math.abs(zoom.pictureRect.height - zoom.height) < 1, "and fills it, though its original is smaller")
        // The panel keeps its view, its scope and the take's checks.
        compare([t.panel.shownView, t.panel.selection.scope], ["grid", "grid"])
        keyClick(Qt.Key_Home)
        tryVerify(() => find(t.panel, "currentQaLine").text !== "", 2000, "the checks still show in the panel")
    }

    function test_the_ways_out_data() {
        return [{tag: "Esc", out: t => keyClick(Qt.Key_Escape)}, {tag: "W", out: t => keyClick(Qt.Key_W)},
                {tag: "the title bar", out: t => win(t).close()}]
    }

    function test_the_ways_out(row) { // spec: APP-112, APP-143
        for (const view of ["grid", "loupe", "compare", "survey"]) {
            const t = review()
            show(t, view)
            openWindow(t)
            row.out(t)
            closedOnto(t, () => view === "grid" ? t.panel.grid : t.panel[view], view + " has the keyboard")
            compare(t.panel.shownView, view, "Esc closes the window alone")
            t.host.visible = false
        }
    }

    function test_the_bars_button_opens_it() { // spec: APP-112
        const t = review()
        mouseClick(t.panel.viewBar.windowButton)
        isOpen(t)
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid, "the grid has the keyboard, as before the click")
        // From the keyboard: back on the button.
        t.panel.viewBar.windowButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        isOpen(t)
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.viewBar.windowButton)
    }

    // A key held down acts once: W doesn't open and close, Esc doesn't leave the Large view too.
    function test_a_held_key_acts_once() { // spec: APP-143
        const t = review()
        show(t, "loupe")
        openWindow(t)
        TestInput.keyRepeat(win(t), Qt.Key_W)
        TestInput.keyRepeat(win(t), Qt.Key_Escape)
        wait(30)
        verify(!!win(t), "the repeats close nothing")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.loupe)
        TestInput.keyRepeat(t.host, Qt.Key_Escape)
        TestInput.keyRepeat(t.host, Qt.Key_W)
        wait(30)
        compare([t.panel.shownView, win(t)], ["loupe", null])
    }

    // Opening a picture while the window is open: shown in it, in front, with the keyboard.
    function test_opening_while_it_is_open_data() {
        return [{tag: "behind", before: w => {}, as: Window.Windowed},
                {tag: "minimised", before: w => w.visibility = Window.Minimized, as: Window.Windowed},
                {tag: "minimised from maximised", before: w => {
                    w.visibility = Window.Maximized
                    w.visibility = Window.Minimized
                }, as: Window.Maximized}]
    }

    function test_opening_while_it_is_open(row) { // spec: APP-112
        const t = review()
        const w = openWindow(t)
        row.before(w)
        t.host.requestActivate()
        tryVerify(() => t.host.active && !w.active, 3000)
        keyClick(Qt.Key_Right)
        tryCompare(part(t, "pictureView"), "path", takePath(r2, 2), 2000, "it follows the panel")
        verify(t.host.active, "without taking the keyboard")
        keyClick(Qt.Key_W)
        isOpen(t)
        compare([win(t), w.visibility], [w, row.as], "the same window, shown again as it was")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
    }

    function test_a_key_for_another_view_shows_that_view_data() {
        return [{tag: "E", key: Qt.Key_E, view: "loupe"}, {tag: "C", key: Qt.Key_C, view: "compare"},
                {tag: "N", key: Qt.Key_N, view: "survey"}, {tag: "G", key: Qt.Key_G, view: "grid"}]
    }

    function test_a_key_for_another_view_shows_that_view(row) { // spec: APP-112, APP-143
        const t = review()
        openWindow(t)
        keyClick(row.key)
        compare(t.panel.shownView, row.view)
        homeOnto(t, () => row.view === "grid" ? t.panel.grid : t.panel[row.view])
        compare(t.panel.selection.scope, row.view === "grid" ? "grid" : "active")
        shows(t, r2, 1)
    }

    // The window stays while the note is placed and written.
    function test_the_note_key_starts_the_note_in_the_panel() { // spec: APP-112, APP-165
        const t = review()
        show(t, "loupe")
        openWindow(t)
        keyClick(Qt.Key_A)
        verify(!!t.panel.noteEditor, "a note is placed on the large picture")
        homeOnto(t, () => t.panel.noteEditor)
        shows(t, r2, 1)
        compare(argsOf(t.core, "note.add").length, 0)
        enter(t)
        verify(!!t.panel.noteEditor, "a click in the window leaves the note as it is")
    }

    function test_nothing_to_show_opens_nothing() { // spec: APP-112
        const t = review("", null, sealedOnly("img_dock"))
        t.panel.forceActiveFocus()
        keyClick(Qt.Key_W)
        wait(50)
        verify(!win(t))
        // The signed-off version's picture in the Large view.
        show(t, "loupe")
        openWindow(t)
        compare(part(t, "pictureView").path, "projects/p/assets/img_dock/v1.0.0/a.png")
        compare(part(t, "pictureLine").text, "Version 1.0.0")
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_P)
        compare(argsOf(t.core, "asset.mark").length, 0)
    }

    // ---- the other pictures ---------------------------------------------------------------------

    function test_the_keys_and_buttons_move_the_panel() { // spec: APP-112, APP-143
        const t = review()
        openWindow(t)
        keyClick(Qt.Key_Right)
        shows(t, r2, 2)
        keyClick(Qt.Key_End)
        shows(t, r3, 2)
        compare(part(t, "pictureLine").text, "Round 3, take 2 of 2 · not flagged · not rated")
        keyClick(Qt.Key_Left)
        shows(t, r3, 1)
        keyClick(Qt.Key_Home)
        shows(t, r2, 1)
        mouseClick(part(t, "pictureNext"))
        shows(t, r2, 2)
        mouseClick(part(t, "picturePrevious"))
        shows(t, r2, 1)
        verify(part(t, "pictureView").activeFocus, "a click on a button leaves the keyboard on the picture")
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.grid)
        compare(current(t), [r2, 1])
    }

    // As in the Large view: Home and End stay in the round, and the view is kept across takes.
    function test_from_the_large_view() { // spec: APP-112, APP-143
        const t = review()
        show(t, "loupe")
        openWindow(t)
        keyClick(Qt.Key_End)
        shows(t, r2, 4)
        ready(t)
        const zoom = part(t, "pictureView")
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
        openWindow(t)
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
        openWindow(t)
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
        openWindow(t)
        compare(part(t, "pictureLine").text, "Version 1.0.0")
        keyClick(Qt.Key_Right)
        compare(part(t, "pictureLine").text, "Version 1.1.0")
        keyClick(Qt.Key_P)
        compare(argsOf(t.core, "asset.mark").length, 0, "nothing marks a sealed version")
        // A newer one is approved: both are still there.
        t.panel.detail.reload()
        answerRead(t, Shapes.tool(Object.assign({}, all, {candidate_runs: all.candidate_runs.slice(0, 2), approved_version: "1.2.0"})))
        wait(50)
        compare(part(t, "pictureLine").text, "Version 1.1.0")
    }

    // The next picture not made yet: the one before stays a moment, never an empty window, and fades at
    // once, so that nobody takes it for the one the keys act on by now.
    function test_no_empty_window_between_two_pictures() { // spec: APP-112, P4c-R14
        const t = review()
        openWindow(t)
        const zoom = part(t, "pictureView")
        ready(t)
        const middle = () => String(grabImage(win(t).contentItem).pixel(win(t).width / 2, win(t).height / 2))
        const was = middle()
        keyClick(Qt.Key_Right)
        compare(zoom.pictureState, "pending", "its answer is out")
        const before = part(t, "zoomBefore")
        verify(before.visible, "the picture before still shows")
        tryVerify(() => before.opacity < 1, 100, "fading at once")
        tryCompare(before, "opacity", 0.25, 1000)
        verify(before.visible && middle() !== was, "clearly not the current one")
        ready(t)
        compare(middle(), was, "the next one at full strength at once (both are the same PNG)")
        // One that takes longer says so: the take named in the line isn't the one before.
        keyClick(Qt.Key_Right)
        compare(before.opacity, 1, "from full strength again")
        tryVerify(() => !before.visible, 3000, "the placeholder after a while")
    }

    // ---- the culling keys -----------------------------------------------------------------------

    // What a key sends in the panel and in the picture window, one call each.
    function test_the_culling_keys_send_the_same_call_data() {
        return [{tag: "P", key: Qt.Key_P}, {tag: "X", key: Qt.Key_X}, {tag: "U", key: Qt.Key_U}, {tag: "4", key: Qt.Key_4},
                {tag: "6", key: Qt.Key_6}, {tag: "P in Survey", key: Qt.Key_P, view: "survey"}]
    }

    function test_the_culling_keys_send_the_same_call(row) { // spec: APP-143
        const sent = inWindow => {
            const t = review()
            if (row.view)
                show(t, row.view)
            if (inWindow)
                openWindow(t)
            keyClick(row.key)
            wait(50)
            const calls = argsOf(t.core, "asset.mark")
            compare(calls.length, 1)
            if (inWindow)
                verify(!!win(t), "it stays open")
            t.host.visible = false
            return calls[0]
        }
        compare(sent(true), sent(false))
    }

    function test_shift_p_moves_on_and_the_picture_follows() { // spec: APP-143
        const t = review()
        openWindow(t)
        keyClick(Qt.Key_P, Qt.ShiftModifier)
        shows(t, r2, 2)
        compare(argsOf(t.core, "asset.mark"), [{project: "p", asset_id: "img_dock", run_id: r2, take: 1, flag: "pick",
                                                review_view: "grid"}])
        // The re-read after it is shown in the line.
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
        keyClick(Qt.Key_Left)
        t.panel.detail.reload()
        answerRead(t, twoRounds("img_dock", {1: "pick"}))
        tryCompare(part(t, "pictureLine"), "text", "Round 2, take 1 of 4 · picked · not rated")
        verify(!!win(t), "a re-read closes nothing")
    }

    function test_what_the_panel_says_is_said_here() { // spec: APP-143
        const t = review()
        openWindow(t)
        verify(!part(t, "pictureMessage").visible)
        keyClick(Qt.Key_P)
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.refusal("store.io", "The round is locked."))
        tryCompare(part(t, "pictureMessage"), "text", "1 edit wasn't applied: The round is locked.")
        compare(t.panel.message.text, part(t, "pictureMessage").text)
        verify(part(t, "pictureMessage").visible)
        // B, and Shift+A.
        keyClick(Qt.Key_B)
        t.core.respond(open(t.core, "collections.list")[0].id, Shapes.collectionsList([Shapes.quickCollection([])]))
        compare(argsOf(t.core, "collection.save").length, 1)
        keyClick(Qt.Key_A, Qt.ShiftModifier)
        compare(part(t, "pictureMessage").text, "Note pins hidden.")
        // Space is quick look's in the panel: here it does nothing.
        keyClick(Qt.Key_Space)
        verify(!t.panel.quickLook && !!win(t))
    }

    // ---- with the panel behind another tab --------------------------------------------------------

    // The panel isn't on the screen: the window shows its take still, and the keys go on.
    function test_it_stays_while_the_panel_is_covered() { // spec: APP-112, APP-143
        const t = review()
        openWindow(t)
        t.panel.visible = false
        wait(50)
        verify(win(t) && win(t).active)
        keyClick(Qt.Key_Right)
        shows(t, r2, 2)
        keyClick(Qt.Key_X)
        compare(argsOf(t.core, "asset.mark").map(a => [a.run_id, a.take, a.flag]), [[r2, 2, "reject"]])
        t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
        // What changes elsewhere still reaches it.
        t.core.emit("asset:" + ref("img_dock"), "event", {kind: "take_marked"})
        t.panel.detail.reload()
        answerRead(t, twoRounds("img_dock", {2: "reject"}))
        tryCompare(part(t, "pictureLine"), "text", "Round 2, take 2 of 4 · rejected · not rated")
        // A view's key asks for the panel first.
        keyClick(Qt.Key_E)
        compare(t.panel.shell.opened, [{id: "review", method: "", arg: "", focus: true}])
        compare(t.panel.shownView, "loupe")
        // Closed, the panel reads nothing more.
        verify(t.panel.detail.active)
        win(t).close()
        tryVerify(() => !win(t) && !t.panel.detail.active, 2000)
    }

    // ---- confirmations ---------------------------------------------------------------------------

    // The panel's window comes to the front, and until it is answered no key and no button here acts.
    function test_nothing_acts_while_a_confirmation_is_open() { // spec: APP-112, P4a-R10
        const t = review()
        const w = openWindow(t)
        OpenPrompts.count += 1
        try {
            tryVerify(() => t.host.active, 3000, "LILITH's window is in front")
            w.requestActivate()
            tryVerify(() => w.active, 3000, "the user goes back")
            for (const key of [Qt.Key_P, Qt.Key_Right, Qt.Key_Return, Qt.Key_E, Qt.Key_A, Qt.Key_W, Qt.Key_Escape])
                keyClick(key)
            mouseClick(part(t, "pictureNext"))
            wait(50)
            compare([win(t), t.panel.shownView, t.panel.noteEditor, argsOf(t.core, "asset.mark")], [w, "grid", null, []])
            shows(t, r2, 1)
        } finally {
            OpenPrompts.count -= 1
        }
        tryVerify(() => part(t, "pictureView").activeFocus, 2000, "the picture has the keyboard again")
        keyClick(Qt.Key_P)
        compare(argsOf(t.core, "asset.mark").length, 1)
    }

    function test_a_confirmation_leaves_a_user_elsewhere_alone() { // spec: APP-112
        const t = review()
        openWindow(t)
        t.host.requestActivate()
        tryVerify(() => t.host.active, 3000)
        const other = createTemporaryObject(otherWindow, tc)
        other.requestActivate()
        tryVerify(() => other.active, 3000)
        OpenPrompts.count += 1
        wait(50)
        const stays = other.active
        OpenPrompts.count -= 1
        verify(stays)
    }

    Component {
        id: otherWindow
        Window { visible: true; width: 50; height: 50 }
    }

    // ---- what closes it, and what doesn't -------------------------------------------------------

    function test_it_closes_with_its_panel_data() {
        return [
            {tag: "the panel's dock is closed", end: t => t.panel.parent = null},
            {tag: "LILITH's window is closed", end: t => t.host.close()}
        ]
    }

    function test_it_closes_with_its_panel(row) { // spec: APP-112
        const t = review()
        openWindow(t)
        row.end(t)
        tryVerify(() => !win(t), 3000, "closed")
    }

    // Nothing is current in the panel any more: no key finds anything.
    function test_with_nothing_left_it_stays_data() {
        return [
            {tag: "the asset goes", end: t => t.core.emit("asset:" + ref("img_dock"), "event", {kind: "trashed", entry_id: "t_1"})},
            {tag: "the workspace changes", end: t => t.core.workspace = {id: "fedcba9876543210", path: "D:/art/other"}}
        ]
    }

    function test_with_nothing_left_it_stays(row) { // spec: APP-112
        for (const view of ["grid", "loupe", "compare", "survey"]) {
            const t = review()
            show(t, view)
            openWindow(t)
            row.end(t)
            keysDoNothing(t)
            says(t, gone, escHint)
            keysDoNothing(t)
            for (const key of [Qt.Key_Right, Qt.Key_Left, Qt.Key_Home, Qt.Key_End])
                keyClick(key)
            mouseClick(part(t, "pictureNext"))
            says(t, gone, escHint)
            leave(t)
            says(t, "No picture is chosen in Review.")
            enter(t)
            keyClick(Qt.Key_Escape)
            tryVerify(() => !win(t), 2000)
            t.host.visible = false
        }
    }

    // A view that shows none of a signed-off version: the key does what it does, and the window stays.
    function test_a_views_key_with_a_signed_off_version_data() {
        return [{tag: "G", key: Qt.Key_G, view: "grid"}, {tag: "C", key: Qt.Key_C, view: "compare"},
                {tag: "N", key: Qt.Key_N, view: "survey"}]
    }

    function test_a_views_key_with_a_signed_off_version(row) { // spec: APP-112, APP-143
        const t = review("", null, sealedOnly("img_dock"))
        show(t, "loupe")
        openWindow(t)
        keyClick(row.key)
        compare(t.panel.shownView, row.view)
        tryVerify(() => t.host.active, 3000, "LILITH's window is in front")
        says(t, "No picture is chosen in Review.")
        t.panel.showView({ref: ref("img_dock"), view: "loupe"}, false)
        tryCompare(part(t, "pictureLine"), "text", "Version 1.0.0")
    }

    // Never over a confirmation, whichever came first.
    function test_it_doesnt_open_over_a_confirmation() { // spec: APP-112, P4a-R10
        const t = review()
        OpenPrompts.count += 1
        keyClick(Qt.Key_W)
        wait(50)
        const opened = !!win(t)
        OpenPrompts.count -= 1
        verify(!opened)
    }

    // ---- its picture goes -----------------------------------------------------------------------

    // By whatever hand: the window says so, and no key meets another take. Right shows what is current
    // by now, without going past it.
    function test_its_take_goes_data() {
        const r2Gone = detailOf("img_dock", [round(r3, "2026-12-01T09:00:00Z", 2)])
        const take1Gone = without(1)
        return [
            {tag: "Grid: its round is signed off", view: "grid", answer: r2Gone, next: [r3, 1]},
            {tag: "Grid: the take is gone", view: "grid", answer: take1Gone, next: [r2, 2]},
            {tag: "Large: its round is rejected", view: "loupe", answer: r2Gone, next: [r3, 1]},
            {tag: "Large: the take is gone", view: "loupe", answer: take1Gone, next: [r2, 2]},
            {tag: "Compare: the take is gone", view: "compare", answer: take1Gone},
            {tag: "Narrow down: rejected elsewhere", view: "survey", answer: twoRounds("img_dock", {1: "reject"}), next: [r2, 2]},
            {tag: "Narrow down: its round is signed off", view: "survey", answer: r2Gone, next: [r3, 1]}
        ]
    }

    // The two rounds without round 2's take `n`.
    function without(n) {
        const a = twoRounds("img_dock")
        const run = a.structured.candidate_runs.find(r => r.run_id === r2)
        run.files = run.files.filter(f => f.take !== n)
        return a
    }

    function test_its_take_goes(row) { // spec: APP-112, APP-143
        const t = review()
        show(t, row.view)
        openWindow(t)
        shows(t, r2, 1)
        const paths = []
        part(t, "pictureView").pathChanged.connect(() => { if (win(t)) paths.push(part(t, "pictureView").path) })
        t.panel.detail.reload()
        tryVerify(() => open(t.core, "asset.get").length === 1, 3000)
        t.core.respond(open(t.core, "asset.get")[0].id, row.answer)
        // In the same turn, then when the panel has gone on.
        keysDoNothing(t)
        wait(50)
        keysDoNothing(t)
        says(t, gone, nextHint)
        compare(paths, [""], "no other picture shows by itself")
        verify(win(t).active, "the keyboard stays")
        const next = current(t)
        if (row.next)
            compare(next, row.next)
        keyClick(Qt.Key_Right)
        shows(t, next[0], next[1])
        verify(!part(t, "pictureWords").visible)
        keyClick(Qt.Key_P)
        compare(argsOf(t.core, "asset.mark").map(a => [a.run_id, a.take, a.flag]), [next.concat("pick")])
    }

    // The other moves go on from what is current now.
    function test_a_move_after_its_take_is_gone_data() {
        return [{tag: "Left", move: t => keyClick(Qt.Key_Left), to: 2}, {tag: "Home", move: t => keyClick(Qt.Key_Home), to: 1},
                {tag: "Previous", move: t => mouseClick(part(t, "picturePrevious")), to: 2},
                {tag: "Next", move: t => mouseClick(part(t, "pictureNext")), to: 4}]
    }

    function test_a_move_after_its_take_is_gone(row) { // spec: APP-112, APP-143
        const t = review()
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        openWindow(t)
        shows(t, r2, 3)
        t.panel.detail.reload()
        answerRead(t, without(3))
        says(t, gone, nextHint)
        compare(current(t), [r2, 4])
        row.move(t)
        shows(t, r2, row.to)
    }

    // The user goes elsewhere: it follows the panel again.
    function test_leaving_it_while_it_says_so() { // spec: APP-112
        const t = review()
        openWindow(t)
        t.panel.detail.reload()
        answerRead(t, without(1))
        says(t, gone, nextHint)
        leave(t)
        shows(t, r2, 2)
        enter(t)
        shows(t, r2, 2)
        keyClick(Qt.Key_X)
        compare(argsOf(t.core, "asset.mark").map(a => a.take), [2])
    }

    // While the user is elsewhere it shows what the panel has, another asset's too. No words while that
    // one is read.
    function test_it_follows_a_user_elsewhere() { // spec: APP-112
        const t = review()
        const w = openWindow(t)
        ready(t)
        leave(t)
        const seen = watchWords(t)
        t.panel.showView({ref: ref("img_gate"), view: "grid"}, false)
        wait(50)
        compare(part(t, "pictureView").path, takePath(r2, 1), "the one before stays for a moment")
        tryVerify(() => part(t, "pictureView")._fade < 1, 300, "and fades")
        answerRead(t, twoRounds("img_gate"))
        const gate = takePath(r2, 1).replace("img_dock", "img_gate")
        tryCompare(part(t, "pictureView"), "path", gate)
        compare([win(t), w.title, seen], [w, "t1.png — LILITH", []])
        // Its take goes meanwhile: the one that follows shows.
        t.panel.detail.reload()
        const next = twoRounds("img_gate")
        next.structured.candidate_runs.splice(1, 1)
        answerRead(t, next)
        tryCompare(part(t, "pictureView"), "path", gate.replace(r2, r3))
        compare(seen, [])
        // One with no round open.
        t.panel.showView({ref: ref("img_dock"), view: "grid"}, false)
        answerRead(t, sealedOnly("img_dock"))
        says(t, "No picture is chosen in Review.")
        // A user who comes in now: no key acts, also on a picture that comes meanwhile.
        enter(t)
        t.panel.detail.reload()
        answerRead(t, twoRounds("img_dock"))
        keysDoNothing(t)
        says(t, "No picture is chosen in Review.", nextHint)
        keyClick(Qt.Key_Right)
        shows(t, r2, 1)
    }

    // Read for longer than a moment: the one before goes, and the words wait for the answer.
    function test_a_long_read_says_nothing() { // spec: APP-112
        const t = review()
        openWindow(t)
        leave(t)
        t.panel.showView({ref: ref("img_gate"), view: "grid"}, false)
        tryCompare(part(t, "pictureView"), "path", "", 3000)
        verify(!part(t, "pictureWords").visible)
        answerRead(t, sealedOnly("img_gate"))
        says(t, "No picture is chosen in Review.")
    }

    // In Large and Compare a double click stays the zoom's.
    function test_a_double_click_in_narrow_down_opens_it() { // spec: APP-112, APP-142
        const t = review()
        show(t, "survey")
        // At one place in the window: the cells move a little when another take's facts show under them.
        const cell = t.panel.survey.list.itemAtIndex(2)
        const at = cell.mapToItem(null, cell.width / 2, cell.height / 2)
        mouseClick(t.host.contentItem, at.x, at.y)
        wait(30)
        verify(!win(t), "one click chooses")
        mouseClick(t.host.contentItem, at.x, at.y)
        isOpen(t)
        shows(t, r2, 3)
        keyClick(Qt.Key_Escape)
        closedOnto(t, () => t.panel.survey.list)
        show(t, "loupe")
        mouseClick(t.panel.loupe.zoomView)
        mouseClick(t.panel.loupe.zoomView)
        wait(30)
        verify(!win(t))
    }

    // In Narrow down X takes the picture away, and the window doesn't go on by itself: a second X does
    // nothing. Shift+X moves on first.
    function test_x_in_narrow_down() { // spec: APP-112, APP-142, APP-143
        const t = review()
        show(t, "survey")
        openWindow(t)
        const rejected = () => argsOf(t.core, "asset.mark").map(a => [a.run_id, a.take, a.flag])
        const answer = flags => {
            t.core.respond(open(t.core, "asset.mark")[0].id, Shapes.markResult(0, null))
            t.panel.detail.reload()
            answerRead(t, twoRounds("img_dock", flags))
        }
        keyClick(Qt.Key_X)
        answer({1: "reject"})
        tryVerify(() => t.panel.survey.list.count === 3, 2000)
        keyClick(Qt.Key_X)
        compare(rejected(), [[r2, 1, "reject"]], "take 2 was never looked at")
        says(t, gone, nextHint)
        keyClick(Qt.Key_Right)
        shows(t, r2, 2)
        keyClick(Qt.Key_X, Qt.ShiftModifier)
        compare(rejected(), [[r2, 1, "reject"], [r2, 2, "reject"]])
        shows(t, r2, 3)
        answer({1: "reject", 2: "reject"})
        tryVerify(() => t.panel.survey.list.count === 2, 2000)
        shows(t, r2, 3)
        verify(!part(t, "pictureWords").visible)
    }

    // What the picture is marked as, and what goes beside it, closes nothing.
    function test_it_stays_while_its_take_does() { // spec: APP-112
        const t = review()
        openWindow(t)
        for (const answer of [twoRounds("img_dock", {1: "reject"}), twoRounds("img_dock", {1: "pick"}),
                              detailOf("img_dock", [round(r2, "2026-11-20T09:00:00Z", 4)])]) {
            t.panel.detail.reload()
            answerRead(t, answer)
            wait(30)
            shows(t, r2, 1)
        }
    }

    // The signed-off version shown: a newer one, or a round that opens, isn't the picture the user chose.
    function test_another_version_or_a_round_takes_its_place_data() {
        return [{tag: "a version", answer: newer(), line: "Version 1.1.0"},
                {tag: "a round", answer: twoRounds("img_dock"), line: "Round 2, take 1 of 4 · not flagged · not rated"}]
    }

    function newer() {
        const a = sealedOnly("img_dock")
        a.structured.approved_version = a.structured.version = "1.1.0"
        a.structured.display.path = "projects/p/assets/img_dock/v1.1.0/a.png"
        return a
    }

    function test_another_version_or_a_round_takes_its_place(row) { // spec: APP-112
        const t = review("", null, sealedOnly("img_dock"))
        show(t, "loupe")
        openWindow(t)
        t.panel.detail.reload()
        answerRead(t, sealedOnly("img_dock"))
        wait(30)
        compare(part(t, "pictureLine").text, "Version 1.0.0", "read again, the same")
        t.panel.detail.reload()
        answerRead(t, row.answer)
        keysDoNothing(t)
        says(t, gone, nextHint)
        keyClick(Qt.Key_Right)
        tryCompare(part(t, "pictureLine"), "text", row.line)
    }

    // The user has gone back to the panel's window (on another screen): the keyboard stays there.
    function test_it_takes_no_keyboard_it_hasnt() { // spec: APP-112
        const t = review()
        openWindow(t)
        t.host.requestActivate()
        const button = t.panel.viewBar.viewButton("survey")
        button.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => button.activeFocus && !win(t).active, 3000)
        win(t).close()
        tryVerify(() => !win(t), 2000)
        wait(50)
        verify(button.activeFocus)
    }

    function test_it_goes_with_the_panel() { // spec: APP-112
        const t = review()
        const w = openWindow(t)
        let gone = false
        w.Component.destruction.connect(() => gone = true)
        t.host.destroy()
        tryVerify(() => gone, 3000)
    }

    function test_a11y() { // spec: APP-156
        const t = review()
        openWindow(t)
        const root = win(t).contentItem
        compare(walk.report(root), [])
        compare(["picturePrevious", "pictureNext"].map(n => LilShim.accessibleOf(part(t, n)).name),
                ["Previous", "Next"])
        compare(LilShim.accessibleOf(part(t, "pictureMain")).name, "t1.png — LILITH")
        for (const n of ["picturePrevious", "pictureNext"])
            verify(part(t, n).width >= 24 && part(t, n).height >= 24)
    }
}
