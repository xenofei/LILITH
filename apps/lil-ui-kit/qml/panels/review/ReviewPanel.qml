// Review (APP-112, APP-161, APP-163; Appendix J "Review"): one asset's open rounds and their takes,
// culled with the keys, and signed off. Its Grid view (RoundGrid), Loupe (LoupeView), Compare
// (CompareView) and Survey (SurveyView) are built, and region notes (below).
//
// The asset: the panel's one AssetDetail (`detail`), active only while the panel is shown and
// visible, or its picture is in the picture window, so a panel that isn't shown holds no `asset:`
// subscription. Its `assetRef` is the last
// of: the shell Selection's `active` when it changes to an asset's ref (an Inbox item or nothing
// leaves the asset as it is), and the `ref` of a `showView` call. With no asset it says, in one
// sentence, to select one in the Asset browser. What it reads of the detail more than one thing at
// a time (RoundGrid, AutoPickBanner) follows the detail's `updated()`.
//
// Views: `view` is what was asked (`grid`, `loupe`, `compare` or `survey`), `shownView` what is
// shown: `view` when `views` lists it, else `grid`. Every view is built, so `views` is ["grid",
// "loupe", "compare", "survey"]; each view but the grid is a Loader in the middle Item, made only
// while `shownView` names it and there is something to show, and `_takeKeyboard()` gives it the
// keyboard (also after Sign off or Override, pressed from the keyboard, turns off).
//   showView({ref, view, run?, take?}, focus) sets the asset (when `ref` names one) and stores `view`;
//                                  any other `view` changes nothing (a warning says so). With `focus` the
//                                  panel takes the keyboard (the view's own item, once it shows).
//                                  As the Asset browser's setFilter. It ends versions mode. With
//                                  `ref` and a round's id as `run`, the grid shows that round from
//                                  its heading, its first take current, once the asset's read holds
//                                  it. A round recorded a moment ago may come with a later read, so
//                                  the panel reads twice more; then it says that the round isn't
//                                  open. With `take` (a number) too, that take of the round is the
//                                  current one, in whichever view, waited for alike. The request is
//                                  dropped as a compareVersions one is.
//   compareVersions(arg, focus)    the Inspector's Compare of two sealed versions: `arg` is {ref:
//                                  the asset's ref, versions: [first, second]}. It shows that asset
//                                  when another is shown (compared without `@version` and `#…`),
//                                  sets the view to Compare and remembers the request; with `focus`
//                                  the panel takes the keyboard as with showView. A request whose
//                                  `ref` isn't an asset of this workspace, or whose `versions` isn't
//                                  a list of two strings, is ignored with one warning naming no
//                                  value. The same asset and the same two versions again change
//                                  nothing. The request waits for the asset's read; it is dropped by a
//                                  workspace change, another asset shown (the selection or
//                                  showView), the asset gone, or any showView (G, E, C, N too).
// Versions mode (`versionsMode`) is on while the request names the asset shown: Compare shows the two
// versions whether or not a round is open, and nothing marks or signs off: the take keys (P, X, U,
// Shift+P, Shift+X, 0 to 5) send nothing and say nothing, the sign-off bar and the automatic-pick
// banner are hidden, and `review_view` is never sent. 6 to 9 and B act on the asset as everywhere.
// Compare's layout (`compareStacked`) and link (`compareLinked`, on at first) live in the panel for
// the session (across views and assets), not in browser.json.
// While the keyboard is inside the panel it writes the shell Selection's `scope`: "grid" while the
// Grid view is shown, "active" while another is, then `selectionChanged()`. It writes no other
// field.
//
// Loupe (LoupeView, made only while shown): the current take large, with the filmstrip of its round;
// it shows the grid's current take and moves it through the grid, so both views always agree. With
// no open round and an approved version, it shows the version's display file ("Version 1.1.0").
// The Speed / Quality setting (P4c-R27, ShellState.loupeQuality) is read each time Loupe or Grid's
// quick look opens.
//
// Large pictures (Appendix J "Large pictures"): the bar over the takes (ReviewBar) has the views, the
// size of the Grid's pictures (`tilePx`, one setting for every asset, kept in browser.json as
// `review_tile_px`; a picture is never wider than the panel) and "Own window". A double click on a
// take, Enter, or the button on its picture shows it large; Esc there goes back to the Grid. W shows
// the picture in a window of its own (ReviewPicture, PictureWindow), which stays open while another tab
// covers the panel. While the keyboard is there the panel has no active focus: the Selection's `scope`
// stays as it was, the line of QA checks stays, and the keyboard is given back when it closes.
//
// Keys (P4c-R16): the panel's root is a ScopeKeys (scope "browser_review"), so a key reaches it only
// through the focus chain and never while text is typed. On the current take (RoundGrid): P, X, U
// flag it pick, reject or clear (`flag: null`); Shift+P and Shift+X flag it and move to the next
// take at once (across a round's end; the last take stays; in Survey, to the next cell of its set,
// the last cell staying, so the grid follows Survey's active cell and never leaves the set); 0 to 5
// rate it (0 clears). Each is
// `asset.mark {project, asset_id, run_id, take, flag | rating, review_view}`, `review_view` the view
// shown ("grid", "loupe", "compare" or "survey"; "grid" during Grid's quick look). Compare's active
// side and Survey's active cell are the grid's current take, so the keys act on them. 6 to 9 set
// the shown asset's label (a take has none), as the browser sends it for one asset:
// `asset.mark {project, asset_id, label}`. B puts the shown asset in the quick collection or takes
// it out: it reads the quick collection (`collections.list`), then sends one `collection.save`
// (`add` the asset's `<project>/<asset_id>`, or `remove` every stored name that leads to it); a
// second B while that is out sends nothing. G, E, C and N call showView's path for the shown asset.
// Space (APP-143's quick look): in Grid, while it is held, the current take fills the panel's middle
// in a ZoomView at fit (no filmstrip, no line); it goes on release or when the keyboard leaves
// (ScopeKeys' `released`); the grid keeps the keyboard and the current take. In Loupe, or with no
// take, it does nothing. A and Shift+A are the notes' (below). With no asset, a gone asset,
// no open round or no current take, the take keys send nothing; nor, silently, while the view shown
// shows no active take (Survey with no cell left, Compare whose active side shows no take), or one
// that isn't yet the grid's current take (a key handled before the view settles); while a sign-off
// is out they send nothing and the line says so.
//
// The queue: the marks go out one at a time, in the order pressed; a key pressed while one is out
// waits behind it; nothing is dropped or sent twice, and each carries its own asset. What waits is
// dropped, not sent, when the workspace changes, the connection leaves `ready` (or a call is
// answered `core.unreachable`) or the shown asset turns gone (the marks queued for that asset only),
// and the line says how many edits weren't applied and why, in BatchWords' words; dropped because
// the connection went, when the next workspace is another one, the line's reason becomes the
// workspace's change (the count stays). A failed mark says so in BatchWords' words, the core's
// words its reason ("1 edit wasn't applied: <words>."); one
// answered `core.unreachable` says, by its `data.reason`, that it wasn't applied or may not have
// been, in the line of the drop the lost connection made (after a fast reconnect too). An asset
// ref of another workspace than
// the session's is no asset: the panel shows "select an asset" and reads nothing under it.
// Cells change through the detail's own re-read: nothing is changed ahead of the core.
//
// The marks are "settled" when none is out or waiting and, if marks of the shown asset landed, a
// read has shown them: while the hold is on, the panel keeps the last value of every place a mark
// landed on (a take's flag, a take's rating, the asset's label; a later mark at the same place
// overwrites), and the hold ends on an `updated()` without `error` that shows every one of them;
// the places are forgotten when the hold ends. A read or snapshot older than a mark doesn't end it.
// Fallback (another session changed a value, or the take is gone): when no such read has come
// `settleMs` (3 s) after the queue drained, the panel calls `detail.reload()`. The detail starts no
// read while one is out, and doesn't say whether it started one, so a read the panel asked ends a
// hold whatever it shows only if it started after the asking: the first good `updated()` after the
// asking that doesn't show the values calls `detail.reload()` once more, and the next good
// `updated()` ends the hold. A mark answered `core.unreachable` (it may have gone through) holds
// until such a read. Another asset shown ends the hold; another asset's mark doesn't hold the
// shown one.
//
// Every hold waiting for a re-read (those marks, or a sign-off below) ends only on an `updated()`
// whose read succeeded: a failed read keeps it, and "Try again" (or the next read) ends it. The
// detail doesn't read again by itself when the connection comes back, so when it turns `ready`
// while a hold waits, the panel calls `detail.reload()` (for the marks, a read it asked).
//
// Sign-off (SignoffBar) and Override (AutoPickBanner) send `asset.signoff`, one at a time; while
// one is out both are off and the take keys send nothing. Both are also off until the marks are
// settled (the bar: "Waiting for your last edits."), so a sign-off never seals a pick the user has
// just taken back, and after a success until a read shows it: an `updated()` without `error` whose
// summary has the answered version as `approved_version` (a sign-off and an Override both make
// the version they answer the approved one; the run's open state isn't used, as an Override's run
// was closed before it). Fallback as for the marks: `settleMs` after the answer with no such read,
// the panel calls `detail.reload()`, and a read after the asking ends the hold (the two steps
// above). A connection lost before the answer holds until such a read (reconnect or fallback).
// Override sends every other open round in `keep_runs`: it never rejects
// a round. Your own sign-off asks no confirmation (ARCH-052); a call that waited for one would show
// the shared dialog, as the browser's trash does. Success: the line says "Signed off as version
// <version>." and the detail's re-read changes the panel. A refusal: the core's words in the bar
// (or the banner, for Override). An answer for an asset that is no longer the one shown goes to the
// line, the asset named ("Signed off img_dock as version 1.2.0.", "img_dock wasn't signed off:
// …"). A connection lost before the answer: "The connection was lost before the answer came: the
// sign-off may have gone through." When Sign off or Override turns off while it has the keyboard,
// the grid takes it; when no open round is left (the grid hidden), the keyboard stays in the panel
// (its focus scope), so its keys keep working.
//
// While the grid, the Loupe, Compare (of takes, never in versions mode, with a take on its active
// side) or Survey (with an active cell) has the keyboard, the current take's QA checks show in one
// line above
// the message line ("Round 2, take 3 · QA seams: fail; size: pass"), elided, the whole text its accessible
// description.
//
// States, in words: no asset; reading; nothing to review; gone (trashed, moved, unknown: nothing
// that writes is offered); a failed read (the core's words and "Try again"; what is shown is
// kept); not connected (everything that writes is off).
//
// Region notes (APP-165; P4c-R8, P4c-R9; Appendix J "Notes in Review and the Inspector"): the Loupe
// and each side of Compare show the notes on their picture as note pins (NotePins; Survey and the
// Grid show none). `notePinsShown` (true at start, not kept across a restart) hides and shows them
// in both; Shift+A (`notes.toggle_pins`) toggles it in any view and the line says "Note pins
// hidden." or "Note pins shown.". `selectedNoteId` is the note selected here; a click on a pin
// selects it, and the Inspector's Notes list (`shell.openPanelOn("inspector", "showNote", {ref, id},
// false)`, the keyboard staying here) when the Inspector shows this asset (its `assetRef`, read
// through `shell.docks.inspector.content`). When it shows another asset or none, nothing is sent
// and the line says "The Inspector shows another asset.".
// A (`note.add`) acts on the picture the keyboard is on (`_noteSpot()`, not `_take()`): the Loupe's
// take `{run_id, file}` or sealed version `{version}`, or Compare's active side, a take or a
// version (versions mode too), named from what that side shows. In the Grid or Survey it sends
// nothing and says "Open a take large or in Compare to add a note."; with no picture shown (a sentence,
// one loading or not ready) "There is no picture to add a note to."; with the core not connected,
// the panel's offline line. A sign-off out doesn't stop a note. Otherwise the pins turn on and a
// NoteEditor is placed in that ZoomView's overlay, the view's `interactive` off until it goes, and
// the line says how to place it. Saving sends one `note.add {project, asset_id, target, region?,
// text}` directly (not through the marks' queue), only while the asset's ref is of the workspace
// shown and the core is connected; the editor stays busy until the answer: a success closes it (the
// pin comes with the re-read `notes_changed` causes), an error keeps it open with its reason in one
// line (`note.limit`, `params.invalid`, `caller.not_allowed` in words of their own, any other the
// words the panel shows for a failed call); an error that comes after the editor has gone (its
// picture changed while the save was out) says "The note wasn't saved: " and the core's message on
// the line. Esc does nothing while the save is out. Saved, cancelled (Esc) or ended, the view is
// interactive again; cancelled, or saved while the editor still has the keyboard, the picture
// takes it. When the picture under it changes (another asset, take, side or view, the workspace,
// the picture no longer ready, the panel hidden), placing and typing end, and when text had been
// typed (and no save is out) the line says "The note wasn't saved: the picture changed."; the
// keyboard the editor held goes to the view shown.
//   showNote({ref, id}, focus)     the Inspector's "Show on the picture": validated as
//                                  compareVersions (an asset of this workspace, `id` a string;
//                                  else one warning). It shows that asset and waits for its read
//                                  (dropped by a workspace change, another asset shown, or the
//                                  asset gone). The note on a take of an open round: the Loupe on
//                                  that take; on a version (its own, or carried forward) with no
//                                  open round, when the approved version's picture shows it: the
//                                  Loupe on the approved version. Then the pins turn on and the
//                                  note is selected; with no region the line says "This note is
//                                  on the whole picture.". Anything else changes nothing and says
//                                  "Review can't show that note's picture here."; an id the asset
//                                  doesn't hold, "That note is gone.". With `focus` the view takes
//                                  the keyboard.
//
// Finishing (FinishButton, under the view): "Finish this one" on the current take, for a draft whose
// model has a finish; not in versions mode, nor while the view shows no active take.
//
// What the shell passes (DockedPanel, ShellWindow.createDock) is declared with a literal default or
// none, never a binding, and only `core` and `title` are required.
import QtQuick
import QtQuick.Layouts
import Lilith.Core
import Lilith.UiKit
import "../../core/BatchWords.js" as BatchWords
import "../../core/CoreCall.js" as CoreCall
import "../../core/Refs.js" as Refs
import "../../core/StatusWords.js" as StatusWords
import "ReviewRules.js" as Rules
import "TakeRoles.js" as TakeRoles

ScopeKeys {
    id: root

    required property var core
    required property string title
    // The shared panels' state folder (Panels.js wantsStateDir, sharedState): the Loupe's setting
    // is read there.
    property string stateDir
    // True from the first time the panel is on the screen, then for good (P4c-R18).
    property bool shown
    // The shell's one Selection, set after Component.onCompleted (null in a test without one).
    property Selection selection: null
    // The shell (`openPanelOn`), or null.
    property var shell: null

    // The view asked, and the view shown (above).
    property string view: "grid"
    readonly property var views: ["grid", "loupe", "compare", "survey"]
    readonly property string shownView: views.indexOf(view) >= 0 ? view : "grid"
    // Compare's layout (stacked: A above B) and its link, for the session (above).
    property bool compareStacked: false
    property bool compareLinked: true
    // The size asked for the Grid's pictures (above).
    property int tilePx: ShellState.reviewTilePx(stateDir)
    // The note pins (above): shown in Loupe and Compare, and the note selected here.
    property bool notePinsShown: true
    property string selectedNoteId
    // Compare of two sealed versions (above): the request remembered, {ref, key, versions: [a, b]},
    // or null; versions mode is on while it names the asset shown.
    property var _versionsAsk: null
    readonly property bool versionsMode: !!_versionsAsk && _versionsAsk.key === _shownAsset

    readonly property alias detail: detail
    readonly property alias grid: grid
    readonly property alias banner: banner
    readonly property alias bar: bar
    readonly property alias message: message
    readonly property alias finishButton: finishButton
    readonly property alias viewBar: viewBar
    readonly property alias pictureWindow: pictureWindow
    // The Loupe (LoupeView) while it is shown, else null; Grid's quick look (a ZoomView) while Space
    // is held, else null.
    readonly property var loupe: loupeLoader.item
    readonly property var quickLook: quickLookLoader.item
    // Compare (CompareView) and Survey (SurveyView) while shown, else null.
    readonly property var compare: compareLoader.item
    readonly property var survey: surveyLoader.item

    readonly property bool connected: !!core && core.connection === "ready"
    readonly property bool hasAsset: detail.assetRef !== ""
    // `_assetRef` when it is of the workspace shown, else "" (none shown: "").
    readonly property string _refHere: _inWorkspace(_assetRef) ? _assetRef : ""
    // The asset is read and not gone: what is shown can be written to.
    readonly property bool readable: hasAsset && detail.loaded && !detail.gone
    readonly property bool hasOpenRound: readable && grid.rounds.length > 0
    readonly property bool signoffOut: _signoffOut

    readonly property string stateText: !hasAsset ? "Select an asset in the Asset browser to review its takes."
        : detail.gone ? StatusWords.gone(detail.goneReason)
        : !detail.loaded && !detail.error ? "Reading the asset…"
        : ""

    property string _assetRef
    // The Selection's `active` last seen: only a change of it names an asset.
    property string _lastActive
    property bool _signoffOut: false
    // After a sign-off's success, or a connection lost before its answer: off until a read shows
    // it (above). `_signedVersion`: the version answered ("" when lost); `_signoffAsk`: 0, or 1
    // after the panel asked a read for this hold, 2 after it asked once more (above).
    property bool _signoffSettling: false
    property string _signedVersion
    property int _signoffAsk: 0
    // The marks are settled (above); one landed and the detail hasn't been read since.
    property bool _marksSettled: true
    property bool _needRead: false
    // The places the shown asset's landed marks hold, key -> the mark's args (`Rules.placeOf`); a
    // mark lost on the way (`_lostMark`) holds until a read the panel asked. `_readAsk`: 0, or 1 after
    // the panel asked a read, 2 after it asked once more (above).
    property var _heldMarks: ({})
    property bool _lostMark: false
    property int _readAsk: 0
    // Marks dropped because the connection went: how many, their workspace, and the line said.
    // ({n, maybe, maybeWhy, why, workspace, line}: the counts and reason of that line; `down`:
    // made while the connection was down; `seen`: a `ready` has been seen since.)
    property var _connectionDrop: null
    readonly property var _edits: ["edit", "edits"]
    // How long after the queue drained the panel waits for a read that shows the last mark.
    property int settleMs: 3000
    // `<project>/<asset_id>` of the asset shown (from its ref: so of the asset turning gone, never
    // of one shown before it), or "".
    readonly property string _shownName: {
        const m = /^lil:\/\/[^\/]+\/([^\/]+)\/([^\/]+)$/.exec(_shownAsset)
        return m ? m[1] + "/" + m[2] : ""
    }
    // The marks waiting ([args]), the one out (its args, or null), and the workspace they were
    // pressed in.
    property var _queue: []
    property var _out: null
    property string _queueWorkspace
    // B's read and save are out.
    property bool _quickOut: false
    // Space is held in Grid (quick look).
    property bool _quickLook: false
    // The current take as Loupe and quick look show it: {run_id, round, take, count, path, file,
    // media_kind, flag, rating, source, pass, profile}, read from the takes model; null for none.
    property var _current: null
    // The approved version's display file, for Loupe with no open round: {path, media_kind,
    // version}, a JSON copy at `updated()` (values read out of `detail.summary` are live); or null.
    property var _sealed: null
    // The note being placed or typed (above): its editor and view (null once gone), its target
    // and the place it was started on, and whether text was typed and a save is out.
    property Item noteEditor: null
    property Item _noteZoom: null
    property var _noteTarget: null
    property string _noteKey
    property string _noteAsset
    property string _noteWorkspace
    property bool _noteSaving: false
    // A showNote waiting for its asset's read: {key, id, focus, workspace}, or null.
    property var _noteAsk: null
    // A showView's round (and take, else 0) waiting for its asset's read: {key, run, take, workspace,
    // asked}, `asked` how many reads the panel asked for it, or null.
    property var _runAsk: null

    scope: "browser_review"
    bindings: JSON.parse(ShellState.shortcuts())

    Accessible.role: Accessible.Pane
    Accessible.name: title

    onAction: name => _key(name)
    onReleased: name => {
        if (name === "view.quick_look")
            _quickLook = false
    }
    onActiveFocusChanged: _writeScope()
    onShownViewChanged: _writeScope()
    onSelectionChanged: {
        _lastActive = ""
        _followSelection()
    }

    Connections {
        target: root.selection
        function onSelectionChanged() { root._followSelection() }
    }

    // ---- the asset and the view ---------------------------------------------------------------

    // Whether `ref` is of the workspace shown (Refs.ofWorkspace): with none shown, no ref is.
    function _inWorkspace(ref) {
        return Refs.ofWorkspace(ref, _workspaceId())
    }

    function _followSelection() {
        if (!selection)
            return
        const active = String(selection.active || "")
        if (active === _lastActive)
            return
        _lastActive = active
        if (Rules.isAssetRef(active))
            _assetRef = active
    }

    function showView(arg, focus) {
        const view = arg && arg.view !== undefined && arg.view !== null ? String(arg.view) : ""
        if (["grid", "loupe", "compare", "survey"].indexOf(view) < 0) {
            console.warn("Review: \"" + Core.shownText(view, 40) + "\" isn't a view it has, so it is ignored.")
            return
        }
        const ref = arg.ref !== undefined && arg.ref !== null ? String(arg.ref) : ""
        _versionsAsk = null
        _runAsk = null
        if (Rules.isAssetRef(ref))
            _assetRef = ref
        root.view = view
        // After the asset changed, so its change doesn't drop the ask.
        if (Rules.isAssetRef(ref) && typeof arg.run === "string" && arg.run !== "") {
            _runAsk = {key: Rules.assetKey(ref), run: arg.run, take: Number.isInteger(arg.take) ? arg.take : 0,
                       workspace: _workspaceId(), asked: 0}
            runAskLater.restart()
        }
        if (focus)
            _takeKeyboard()
    }

    // A showView's round whose asset is read (above).
    function _actOnRunAsk() {
        const ask = _runAsk
        if (!ask || ask.key !== _shownAsset || !detail.loaded || detail.gone || detail.error)
            return
        if (ask.take > 0 ? grid.flatOf(ask.run, ask.take) >= 0 : grid.rounds.some(r => r.run_id === ask.run)) {
            _runAsk = null
            grid.showRun(ask.run)
            if (ask.take > 0)
                grid.choose(ask.run, ask.take, false)
        } else if (ask.asked < 2) {
            ask.asked++
            detail.reload()
        } else {
            _runAsk = null
            _say(ask.take > 0 ? "That take isn't open any more." : "That round isn't open any more.")
        }
    }

    // After every handler of the read has run (the grid's rounds).
    Timer {
        id: runAskLater
        interval: 0
        onTriggered: root._actOnRunAsk()
    }

    // Compare of two sealed versions (above).
    function compareVersions(arg, focus) {
        const ref = arg && arg.ref !== undefined && arg.ref !== null ? String(arg.ref) : ""
        const v = arg ? arg.versions : null
        const list = v !== null && typeof v === "object" && typeof v.length === "number" ? Array.from(v) : null
        if (!Rules.isAssetRef(ref) || !_inWorkspace(ref) || !list || list.length !== 2 || list.some(x => typeof x !== "string")) {
            console.warn("Review: compareVersions needs an asset of this workspace and two versions, so it is ignored.")
            return
        }
        // The same asset and the same two versions again: the request stands, so Compare keeps its
        // active side and the keyboard.
        const same = !!_versionsAsk && _versionsAsk.key === Rules.assetKey(ref)
                     && _versionsAsk.versions[0] === list[0] && _versionsAsk.versions[1] === list[1]
        if (Rules.assetKey(ref) !== Rules.assetKey(_assetRef))
            _assetRef = ref
        root.view = "compare"
        // After the asset changed, so its change doesn't drop the request.
        if (!same)
            _versionsAsk = {ref: ref, key: Rules.assetKey(ref), versions: list}
        if (focus)
            _takeKeyboard()
    }

    // The view shown takes the keyboard: the item of the view `shownView` names (Compare, Survey or
    // the Loupe) when it is made, else the grid when it shows, else the panel. By `shownView`, not by
    // which Loader still has an item: while one view replaces another both can. `back` (Sign off or
    // Override turned off while it had the keyboard): only a view shown that hasn't the keyboard
    // takes it.
    function _takeKeyboard(back) {
        const made = shownView === "compare" ? compareLoader.item : shownView === "survey" ? surveyLoader.item
                   : shownView === "loupe" ? loupeLoader.item : null
        const view = made || (grid.visible ? grid : null)
        if (back && (!view || view.activeFocus))
            return
        if (!view)
            root.forceActiveFocus(Qt.OtherFocusReason)
        else if (typeof view.takeKeyboard === "function")
            view.takeKeyboard()
        else
            view.forceActiveFocus(Qt.OtherFocusReason)
    }

    // The Speed / Quality setting, read now (Loupe and quick look read it each time they open).
    function _readQuality() {
        return ShellState.loupeQuality(stateDir) !== "speed"
    }

    // Run `runId`'s take `take` of the open rounds, read from the takes model: {run_id, round, take,
    // count, path, file, media_kind, flag, rating, source, pass, profile}, or null. Compare and Survey
    // read their takes here.
    function readTake(runId, take) {
        const f = grid.flatOf(runId, take)
        const at = f >= 0 ? grid.placeOf(f) : null
        if (!at || !detail.takes)
            return null
        const r = grid.rounds[at.index]
        const t = detail.takes
        const ix = t.index(r.first + at.pos, 0)
        const get = name => t.data(ix, TakeRoles.role(name))
        return {run_id: r.run_id, round: r.round, take: take, count: r.count,
                path: String(get("display_path") || ""), file: String(get("file") || ""),
                media_kind: String(get("media_kind") || "other"), flag: String(get("flag") || ""),
                rating: Number(get("rating") || 0), source: String(get("source") || ""),
                pass: String(get("pass") || ""), profile: String(get("profile") || "")}
    }

    // The current take read from the takes model (above), given anew only when it differs.
    function _readCurrent() {
        const next = readTake(grid.currentRunId, grid.currentTake)
        if (JSON.stringify(next) !== JSON.stringify(_current))
            _current = next
    }

    function _readSealed() {
        const s = detail.summary || {}
        const d = s.display || null
        const next = d && d.path && s.approved_version
            ? {path: String(d.path), media_kind: String(d.media_kind || "other"), version: String(s.approved_version)}
            : null
        if (JSON.stringify(next) !== JSON.stringify(_sealed))
            _sealed = next
    }

    // Read once the grid has its rounds and current take. A timer of its own, not Qt.callLater,
    // whose shared batch would run the grid's range update before the panel's layout settles.
    Timer {
        id: readCurrentLater
        interval: 0
        onTriggered: root._readCurrent()
    }

    Connections {
        target: root.grid
        function onCurrentRunIdChanged() { readCurrentLater.restart() }
        function onCurrentTakeChanged() { readCurrentLater.restart() }
        function onRoundsChanged() { readCurrentLater.restart() }
    }

    function _writeScope() {
        if (!selection || !activeFocus)
            return
        const scope = shownView === "grid" ? "grid" : "active"
        if (selection.scope === scope)
            return
        selection.scope = scope
        selection.selectionChanged()
    }

    // ---- the keys -----------------------------------------------------------------------------

    function _key(name) {
        const v = /^view\.(grid|loupe|compare|survey)$/.exec(name)
        if (v) {
            showView({ref: _assetRef, view: v[1]}, false)
            return
        }
        switch (name) {
        case "view.window": return pictureWindow.open()
        case "flag.pick": return _flag("pick", false)
        case "flag.reject": return _flag("reject", false)
        case "flag.clear": return _flag(null, false)
        case "flag.pick_next": return _flag("pick", true)
        case "flag.reject_next": return _flag("reject", true)
        case "quick.toggle": return _quickToggle()
        case "view.quick_look":
            if (shownView === "grid" && hasOpenRound && grid.currentTake > 0)
                _quickLook = true
            return
        case "note.add": return _addNote()
        case "notes.toggle_pins": return _togglePins()
        }
        const rate = /^rate\.([0-5])$/.exec(name)
        if (rate)
            return _rate(Number(rate[1]))
        const label = /^label\.(red|yellow|green|blue)$/.exec(name)
        if (label)
            return _label(label[1])
    }

    // `view`, as its key shows it, with the keyboard. Compare of two versions with no open round stays:
    // there is no other.
    function _openView(view) {
        if (view !== "compare" || !versionsMode || hasOpenRound)
            _key("view." + view)
        _takeKeyboard()
    }

    // The size of the Grid's pictures, kept at once.
    function _setTilePx(px) {
        tilePx = px
        const why = stateDir === "" ? "" : ShellState.setReviewTilePx(stateDir, px)
        if (why !== "")
            _say("The size wasn't kept: " + Core.shownText(why, 200))
    }

    // {project, asset_id} of the shown asset when something may be written to it, else null.
    function _asset() {
        if (!readable)
            return null
        const s = detail.summary || {}
        return s.project && s.asset_id ? {project: String(s.project), asset_id: String(s.asset_id)} : null
    }

    // A take key acts only on a take the view shows as active, and only while that take is the
    // Grid's current take: Survey with no cell left, or Compare whose active side shows no take, has
    // none (the grid's current take is then shown nowhere, or on the side that isn't active); and
    // between a change of the Grid or the detail and the view's deferred settle the two can differ.
    // A key then does nothing, silently.
    function _viewShowsActiveTake() {
        if (shownView === "survey")
            return !!survey && _isCurrent(survey.activeTake)
        if (shownView === "compare")
            return !!compare && _isCurrent(compare.activeTake)
        return true
    }

    // `t` ({run_id, take} or null) is the Grid's current take.
    function _isCurrent(t) {
        return !!t && t.run_id === grid.currentRunId && t.take === grid.currentTake
    }

    // The current take's {project, asset_id, run_id, take}, or null when the take keys send nothing.
    function _take() {
        const a = _asset()
        if (!a || versionsMode || !_viewShowsActiveTake() || grid.rounds.length === 0 || grid.currentTake <= 0
                || grid.currentRunId === "")
            return null
        if (_signoffOut) {
            _say("A sign-off is out: the takes can't change until it is answered.")
            return null
        }
        return Object.assign(a, {run_id: grid.currentRunId, take: grid.currentTake})
    }

    function _flag(flag, next) {
        const t = _take()
        if (!t)
            return
        _send(Object.assign(t, {flag: flag, review_view: shownView}))
        if (!next)
            return
        // In Survey, the next cell of its set (APP-143); elsewhere, the grid's next take.
        if (shownView === "survey" && survey)
            survey.step(1)
        else
            grid.move(1)
    }

    function _rate(n) {
        const t = _take()
        if (t)
            _send(Object.assign(t, {rating: n, review_view: shownView}))
    }

    function _label(label) {
        const a = _asset()
        if (a)
            _send(Object.assign(a, {label: label}))
    }

    function _quickToggle() {
        const a = _asset()
        if (!a)
            return
        if (_quickOut) {
            _say("Still saving the quick collection.")
            return
        }
        if (!connected) {
            _say("The quick collection wasn't changed: the core isn't connected.")
            return
        }
        _quickOut = true
        const name = a.project + "/" + a.asset_id
        // The workspace at the press: a read answered after a switch saves nothing.
        const asked = _workspaceId()
        const failed = e => {
            root._quickOut = false
            root._say("The quick collection wasn't changed: "
                      + Core.shownText(String(e && e.message ? e.message : "the core didn't answer."), 200))
        }
        // Adds the asset to the whole quick collection `quick`, or takes out every stored name that
        // leads to it now (a `redirected` entry by its `to`).
        const save = quick => {
            const stored = []
            for (const e of Array.isArray(quick.refs) ? quick.refs : []) {
                if (!e || typeof e.ref !== "string")
                    continue
                const live = e.state === "redirected" && typeof e.to === "string" ? e.to : e.ref
                if (live === name)
                    stored.push(e.ref)
            }
            const change = stored.length > 0 ? {remove: stored} : {add: [name]}
            CoreCall.call(root.core, "collection.save", Object.assign({id: quick.id}, change), {
                owner: root,
                error: failed,
                ok: () => {
                    root._quickOut = false
                    root._say(change.add ? "Added to the quick collection." : "Removed from the quick collection.")
                }
            })
        }
        // B decides on the whole quick collection: listed with more than 100 refs it comes cut
        // (`refs_truncated`, ARCH-025), or as a stub when too large to list (`row_cut`), and is
        // then read whole with `collection.get`.
        const decide = quick => {
            if (root._workspaceId() !== asked) {
                failed({message: "the workspace changed."})
                return
            }
            if (!quick.refs_truncated && !quick.row_cut) {
                save(quick)
                return
            }
            CoreCall.call(root.core, "collection.get", {id: quick.id}, {
                owner: root,
                error: failed,
                ok: r => {
                    const whole = r && r.structured ? r.structured.collection : null
                    if (!whole || whole.id !== quick.id || whole.refs_truncated || whole.row_cut)
                        failed({message: "the core's answer held no whole collection."})
                    else
                        decide(whole)
                }
            })
        }
        // Only the first page (ARCH-025): the core lists the quick collection first, so it is there.
        CoreCall.call(core, "collections.list", {}, {
            owner: root,
            error: failed,
            ok: r => {
                const list = r && r.structured && Array.isArray(r.structured.collections) ? r.structured.collections : []
                const quick = list.find(c => !!c && c.builtin === "quick")
                if (root._workspaceId() === asked && (!quick || typeof quick.id !== "string"))
                    failed({message: "the core listed no quick collection."})
                else
                    decide(quick)
            }
        })
    }

    // ---- notes --------------------------------------------------------------------------------

    readonly property string _offlineText: "The core isn't connected: nothing here can be changed until it is."

    // What A would put a note on: {target, zoom} (`target` a take's {run_id, file} or a version's
    // {version}), or {why} when there is nothing. From what the view shows, never `_take()`.
    function _noteSpot() {
        const none = {why: "There is no picture to add a note to."}
        if (!visible)
            return none
        if (shownView === "loupe") {
            const l = loupe
            if (!l || l.zoomView.pictureState !== "ready")
                return none
            const t = l.current ? {run_id: String(l.current.run_id), file: String(l.current.file)}
                    : l.sealed ? {version: String(l.sealed.version)} : null
            return t ? {target: t, zoom: l.zoomView} : none
        }
        if (shownView === "compare") {
            const c = compare
            if (!c)
                return none
            const side = c.activeSide === "b" ? c.shownB : c.shownA
            const z = c.activeZoom
            if (!side || z.pictureState !== "ready")
                return none
            if (c.versionsMode)
                return {target: {version: String(side.version)}, zoom: z}
            const t = readTake(side.run_id, side.take)
            return t && t.file !== "" ? {target: {run_id: String(t.run_id), file: String(t.file)}, zoom: z} : none
        }
        return {why: "Open a take large or in Compare to add a note."}
    }

    // What the picture under a note is now, followed while one is placed or typed.
    readonly property var _noteSpotNow: {
        const s = _noteSpot()
        return {target: s.target ? JSON.stringify(s.target) : "", zoom: s.zoom || null, asset: _shownAsset,
                workspace: _workspaceId(), shown: visible}
    }
    on_NoteSpotNowChanged: _checkNoteSpot()

    function _checkNoteSpot() {
        if (!noteEditor && !_noteZoom)
            return
        const s = _noteSpotNow
        if (s.target !== _noteKey || s.zoom !== _noteZoom || s.asset !== _noteAsset || s.workspace !== _noteWorkspace
                || !s.shown || !noteEditor)
            _endNote("changed")
    }

    function _togglePins() {
        notePinsShown = !notePinsShown
        _say(notePinsShown ? "Note pins shown." : "Note pins hidden.")
    }

    // The overlay of ZoomView `zoom` (its default `overlay`'s item).
    function _overlayOf(zoom) {
        for (let i = 0; i < zoom.children.length; ++i) {
            if (zoom.children[i].objectName === "zoomOverlay")
                return zoom.children[i]
        }
        return null
    }

    function _addNote() {
        if (noteEditor)
            return
        const spot = _noteSpot()
        if (!spot.target) {
            _say(spot.why)
            return
        }
        if (!connected || !_asset()) {
            _say(!connected ? _offlineText : stateText !== "" ? stateText : "There is no picture to add a note to.")
            return
        }
        const overlay = _overlayOf(spot.zoom)
        if (!overlay)
            return
        notePinsShown = true
        _noteTarget = spot.target
        _noteKey = JSON.stringify(spot.target)
        _noteAsset = _shownAsset
        _noteWorkspace = _workspaceId()
        _noteSaving = false
        _noteZoom = spot.zoom
        spot.zoom.interactive = false
        noteEditor = noteEditorComponent.createObject(overlay, {zoom: spot.zoom})
        noteEditor.forceActiveFocus(Qt.OtherFocusReason)
        _say(_placingText)
    }

    readonly property string _placingText: "Click for a point, or drag for a rectangle. Return: the whole picture. Esc cancels."

    // The note typed is sent (above).
    function _saveNote(text) {
        const editor = noteEditor
        if (!editor || _noteSaving)
            return
        const a = _asset()
        if (!connected || !a || !Refs.ofWorkspace(detail.assetRef, _workspaceId()) || _shownAsset !== _noteAsset) {
            editor.error = _offlineText
            return
        }
        const args = Object.assign(a, {target: _noteTarget})
        if (editor.region)
            args.region = editor.region
        args.text = text
        _noteSaving = true
        editor.busy = true
        editor.error = ""
        const failed = e => {
            const message = Core.shownText(String(e && (e.message || e.code) ? (e.message || e.code) : "The core didn't answer."), 200)
            // The editor went while the save was out (its picture changed): the line says so.
            if (root.noteEditor !== editor) {
                root._say("The note wasn't saved: " + message)
                return
            }
            root._noteSaving = false
            editor.busy = false
            const code = e ? e.code : ""
            editor.error = code === "note.limit" ? "This asset already has 500 notes. Delete one to add another."
                         : code === "params.invalid" ? "This picture can't take a note any more."
                         : code === "caller.not_allowed" ? "LILITH didn't allow this."
                         : message
        }
        CoreCall.call(core, "note.add", args, {
            owner: root,
            ok: () => {
                if (root.noteEditor === editor)
                    root._endNote("saved")
            },
            error: failed,
            pending: p => root._confirm(p)
        })
    }

    // The note's editor goes (`why` "saved", "cancelled" or "changed"; above).
    function _endNote(why) {
        const editor = noteEditor
        const zoom = _noteZoom
        const typed = !!editor && editor.text.trim() !== ""
        const hadKeyboard = !!editor && editor.activeFocus
        const saving = _noteSaving
        noteEditor = null
        _noteZoom = null
        _noteTarget = null
        _noteKey = ""
        _noteSaving = false
        if (zoom)
            zoom.interactive = true
        if (editor)
            editor.destroy()
        // The placing line goes with the editor; any other line stays.
        if (message.text === _placingText)
            _say("")
        if (why === "changed") {
            if (typed && !saving)
                _say("The note wasn't saved: the picture changed.")
            // The keyboard it held goes to the view shown now.
            if (hadKeyboard && visible)
                Qt.callLater(root._takeKeyboard)
            return
        }
        // Saved: only if the editor still had the keyboard (it may have moved on while the save
        // was out).
        if (zoom && zoom.visible && (why !== "saved" || hadKeyboard))
            zoom.forceActiveFocus(Qt.OtherFocusReason)
    }

    // A click on a note pin: selected here, and in the Inspector's Notes list when the Inspector
    // shows this asset; otherwise nothing is sent, so no ask waits there to fire later (above).
    function notePicked(id) {
        selectedNoteId = String(id)
        if (!shell || typeof shell.openPanelOn !== "function" || _shownAsset === "")
            return
        const insp = shell.docks && shell.docks.inspector ? shell.docks.inspector.content : null
        if (!insp || Rules.assetKey(insp.assetRef) !== _shownAsset) {
            _say("The Inspector shows another asset.")
            return
        }
        shell.openPanelOn("inspector", "showNote", {ref: _shownAsset, id: String(id)}, false)
    }

    // The Inspector's "Show on the picture" (above).
    function showNote(arg, focus) {
        const ref = arg && arg.ref !== undefined && arg.ref !== null ? String(arg.ref) : ""
        const id = arg ? arg.id : undefined
        if (!Rules.isAssetRef(ref) || !Refs.ofWorkspace(ref, _workspaceId()) || typeof id !== "string" || id === "") {
            console.warn("Review: showNote needs an asset of this workspace and a note's id, so it is ignored.")
            return
        }
        if (Rules.assetKey(ref) !== Rules.assetKey(_assetRef))
            _assetRef = ref
        // After the asset changed, so its change doesn't drop the ask.
        _noteAsk = {key: Rules.assetKey(ref), id: id, focus: !!focus, workspace: _workspaceId()}
        noteAskLater.restart()
    }

    // The take of run `runId` whose file is `file` (without regard to case) in an open round, or 0.
    function _openTakeOf(runId, file) {
        const r = grid.rounds.find(x => x.run_id === runId)
        if (!r || !detail.takes)
            return 0
        const t = detail.takes
        const want = String(file).toLowerCase()
        for (let p = 0; p < r.count; ++p) {
            const ix = t.index(r.first + p, 0)
            if (String(t.data(ix, TakeRoles.role("file")) || "").toLowerCase() === want)
                return Number(t.data(ix, TakeRoles.role("take")))
        }
        return 0
    }

    // A showNote whose asset is read (above).
    function _actOnNoteAsk() {
        const ask = _noteAsk
        if (!ask || ask.key !== _shownAsset || !detail.loaded || detail.gone || detail.error)
            return
        _noteAsk = null
        _readSealed()
        const m = detail.notes
        let n = null
        for (let i = 0; i < m.rowCount() && !n; ++i) {
            const row = m.get(i)
            if (row && row.id === ask.id)
                n = row
        }
        if (!n) {
            _say("That note is gone.")
            return
        }
        let shown = false
        if (n.run_id) {
            const take = _openTakeOf(n.run_id, n.file)
            if (take > 0) {
                grid.choose(n.run_id, take, false)
                shown = true
            }
        } else if (n.version && !hasOpenRound && _sealed) {
            const on = Array.from(detail.notesFor(JSON.stringify({version: _sealed.version, file: ""})))
            shown = on.some(x => x.id === n.id)
        }
        if (!shown) {
            _say("Review can't show that note's picture here.")
            return
        }
        showView({ref: _assetRef, view: "loupe"}, ask.focus)
        notePinsShown = true
        selectedNoteId = n.id
        if (!n.region)
            _say("This note is on the whole picture.")
    }

    // After every handler of the read has run (the grid's rounds, the sealed version).
    Timer {
        id: noteAskLater
        interval: 0
        onTriggered: root._actOnNoteAsk()
    }

    Component {
        id: noteEditorComponent
        NoteEditor {
            onCancelled: root._endNote("cancelled")
            onSaveRequested: text => root._saveNote(text)
            onPlaced: {
                if (root.message.text === root._placingText)
                    root._say("")
            }
        }
    }

    // ---- the queue ----------------------------------------------------------------------------

    function _workspaceId() {
        return core && core.workspace ? String(core.workspace.id || "") : ""
    }

    function _send(args) {
        _queue.push(args)
        _queueWorkspace = _workspaceId()
        _marksSettled = false
        settleTimer.stop()
        _readAsk = 0
        _pump()
    }

    // Settled when nothing is out or waiting and no landed mark waits for a read; the fallback's
    // time runs from the queue drained.
    function _checkSettled() {
        if (_out || _queue.length > 0)
            return
        if (!_needRead)
            _marksSettled = true
        else if (!settleTimer.running && _readAsk === 0)
            settleTimer.start()
    }

    // The mark's asset is the one shown.
    function _isShown(args) {
        const a = _asset()
        return !!a && a.project === args.project && a.asset_id === args.asset_id
    }

    // The detail as read shows every held place's value.
    function _showsHeldMarks() {
        const keys = Object.keys(_heldMarks)
        if (_lostMark || keys.length === 0)
            return false
        const t = detail.takes
        return keys.every(k => {
            const m = _heldMarks[k]
            if (k === "label")
                return ((detail.summary || {}).label || null) === (m.label || null)
            for (let i = 0; i < t.rowCount(); ++i) {
                const ix = t.index(i, 0)
                if (String(t.data(ix, TakeRoles.role("run_id"))) !== m.run_id || t.data(ix, TakeRoles.role("take")) !== m.take)
                    continue
                if ("flag" in m)
                    return (t.data(ix, TakeRoles.role("flag")) || "") === (m.flag || "")
                return Number(t.data(ix, TakeRoles.role("rating"))) === Number(m.rating)
            }
            return false
        })
    }

    // The hold ends (above).
    function _endMarkHold() {
        _needRead = false
        _heldMarks = {}
        _lostMark = false
        _readAsk = 0
        settleTimer.stop()
        _checkSettled()
    }

    function _pump() {
        if (_out || _queue.length === 0)
            return
        if (!connected) {
            _drop(BatchWords.reason("not_connected"))
            return
        }
        const args = _queue.shift()
        _out = args
        CoreCall.call(core, "asset.mark", args, {
            owner: root,
            ok: () => root._answered(null, args),
            error: e => root._answered(e || {}, args),
            pending: p => root._confirm(p)
        })
    }

    function _answered(err, args) {
        _out = null
        const o = BatchWords.outcome(err, Core.shownText)
        // A connection failure's words go in the drop's one line, below.
        if (err && o.kind === "failed")
            _say(BatchWords.notDone(1, _edits, "applied",
                                    Core.shownText(String(err.message || err.code || "The core didn't answer."), 200).replace(/\.$/, "")))
        // Landed, or lost on the way back (it may have gone through): the shown asset waits for a
        // read that shows it (or, lost, for a read the panel asks).
        if ((!err || err.code === "core.unreachable") && _isShown(args)) {
            _needRead = true
            if (err)
                _lostMark = true
            else
                _heldMarks[Rules.placeOf(args)] = args
        }
        if (err && err.code === "core.unreachable")
            _drop(o.kind === "unsent" ? o.why : BatchWords.reason("not_connected"), "", o)
        else
            _pump()
        _checkSettled()
    }

    // What waits (of asset `name` only, when given) is dropped, not sent; the line says how many.
    // `answered`, the BatchWords outcome of a mark answered `core.unreachable`, is in the same line:
    // one not sent counts with the dropped ones; one that may have run is its own sentence. While
    // the drop the connection made is kept (the connection down, or its lost mark unanswered after
    // a fast reconnect), its line (still shown) is added to, not replaced; one made while `ready`
    // only once the connection is down.
    function _drop(why, name, answered) {
        const keep = name ? _queue.filter(a => a.project + "/" + a.asset_id !== name) : []
        const n = _queue.length - keep.length
        if (n === 0 && !answered)
            return
        _queue = keep
        const d = _connectionDrop
        const prev = answered && d && (d.down || !connected) && message.text === d.line ? d : null
        const unsent = n + (prev ? prev.n : 0) + (answered && answered.kind === "unsent" ? 1 : 0)
        const maybe = (prev ? prev.maybe : 0) + (answered && answered.kind === "unknown" ? 1 : 0)
        const maybeWhy = answered && answered.kind === "unknown" ? answered.why : prev ? prev.maybeWhy : ""
        const reason = prev && n === 0 && answered.kind !== "unsent" ? prev.why : why
        const line = BatchWords.join([BatchWords.notDone(unsent, _edits, "applied", reason),
                                      BatchWords.mayNot(maybe, _edits, "applied", maybeWhy)])
        _say(line)
        // Kept for the next `ready` (the mark's answer can come while the connection still reads
        // `ready`). Made while `ready` (`down` false), it is added to only once the
        // connection is down, so two answers while `ready` don't add up.
        _connectionDrop = reason === BatchWords.reason("not_connected") && (!connected || !prev)
            ? {n: unsent, maybe: maybe, maybeWhy: maybeWhy, why: reason, workspace: _queueWorkspace, line: line,
               down: !connected, seen: !!(prev && prev.seen)} : null
        _checkSettled()
    }

    // Marks dropped because the connection went: when the workspace is now another one, the line
    // (if it still says that) says why in those words; the count stays. While the mark lost with
    // the connection is unanswered, the drop is kept, so its answer still adds to that line.
    function _connectionDropSeen() {
        const d = _connectionDrop
        const now = _workspaceId()
        if (!d || now === "")
            return
        let kept = d
        if (!d.seen && now !== d.workspace && message.text === d.line) {
            const why = BatchWords.reason("workspace_changed")
            const line = BatchWords.join([BatchWords.notDone(d.n, _edits, "applied", why),
                                          BatchWords.mayNot(d.maybe, _edits, "applied", d.maybeWhy)])
            _say(line)
            kept = {n: d.n, maybe: d.maybe, maybeWhy: d.maybeWhy, why: why, workspace: now, line: line, down: d.down}
        }
        // Kept, it is `seen`: a later switch, the answer still out, leaves the line.
        _connectionDrop = _out ? Object.assign({}, kept, {seen: true}) : null
    }

    // A landed mark's read came before its answer: the panel reads the asset again itself.
    Timer {
        id: settleTimer
        interval: root.settleMs
        onTriggered: {
            if (root._needRead) {
                root._readAsk = 1
                root.detail.reload()
            }
        }
    }

    Connections {
        target: root.detail
        function onUpdated() {
            // A failed read keeps the holds: "Try again" or the next read ends them.
            if (root.detail.error)
                return
            let again = false
            if (root._signoffSettling) {
                const step = Rules.holdStep(root._showsSignoff(), root._signoffAsk)
                if (step === "end")
                    root._endSignoffHold()
                else if (step === "again") {
                    root._signoffAsk = 2
                    again = true
                }
            }
            if (root._needRead) {
                const step = Rules.holdStep(root._showsHeldMarks(), root._readAsk)
                if (step === "end")
                    root._endMarkHold()
                else if (step === "again") {
                    root._readAsk = 2
                    again = true
                }
            }
            if (again)
                root.detail.reload()
        }
        function onGoneChanged() {
            if (root.detail.gone) {
                root._versionsAsk = null
                root._noteAsk = null
                root._runAsk = null
                root._drop("the asset is gone", root._shownName)
            }
        }
    }

    // What Loupe and quick look show follows each good read.
    Connections {
        target: root.detail
        function onUpdated() {
            if (root.detail.error)
                return
            root._readSealed()
            readCurrentLater.restart()
            if (root._noteAsk)
                noteAskLater.restart()
            if (root._runAsk)
                runAskLater.restart()
        }
    }

    // A call waits for a confirmation: the shared dialog shows it (the Confirmations panel).
    function _confirm(p) {
        if (p && typeof p.confirmation_id === "string" && shell && typeof shell.openPanelOn === "function")
            shell.openPanelOn("confirmations", "showConfirmation", p.confirmation_id, true)
    }

    function _say(text) {
        message.say(text)
    }

    Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onConnectionChanged() {
            if (!root.connected) {
                root._drop(BatchWords.reason("not_connected"))
                return
            }
            root._connectionDropSeen()
            if (root._needRead || root._signoffSettling) {
                if (root._needRead)
                    root._readAsk = 1
                if (root._signoffSettling)
                    root._signoffAsk = 1
                root.detail.reload()
            }
        }
        function onWorkspaceChanged() {
            if (root._versionsAsk && !root._inWorkspace(root._versionsAsk.ref))
                root._versionsAsk = null
            if (root._noteAsk && root._noteAsk.workspace !== root._workspaceId())
                root._noteAsk = null
            if (root._runAsk && root._runAsk.workspace !== root._workspaceId())
                root._runAsk = null
            if (root._queue.length > 0 && root._workspaceId() !== root._queueWorkspace)
                root._drop(BatchWords.reason("workspace_changed"))
            else if (root.connected)
                root._connectionDropSeen()
        }
    }

    // ---- sign-off -----------------------------------------------------------------------------

    // A sign-off or Override may go: an asset, nothing out or settling, the marks settled.
    function _mayDecide() {
        return !!_asset() && !versionsMode && !_signoffOut && !_signoffSettling && _marksSettled && connected
    }

    function _signOff(runId, takes, bump, keepRuns) {
        if (!_mayDecide())
            return
        _startSignoff(Object.assign(_asset(), {run_id: String(runId), takes: Array.from(takes).map(Number), bump: String(bump),
                                               keep_runs: Array.from(keepRuns).map(String), review_view: shownView}), bar)
    }

    // Every other open round is kept open (pinned): an Override rejects none.
    function _override(runId, take, version) {
        if (!_mayDecide())
            return
        const keep = grid.rounds.map(r => r.run_id).filter(id => id !== String(runId))
        _startSignoff(Object.assign(_asset(), {run_id: String(runId), takes: [Number(take)], overrides: String(version),
                                               keep_runs: keep, review_view: shownView}), banner)
    }

    // `place` (the bar or the banner) shows a refusal, while the call's asset is still the one shown.
    function _startSignoff(args, place) {
        bar.refusal = ""
        banner.refusal = ""
        _signoffOut = true
        const key = _shownAsset
        const name = Core.shownText(String(args.asset_id), 80)
        CoreCall.call(core, "asset.signoff", args, {
            owner: root,
            ok: r => {
                root._signoffOut = false
                const s = r && r.structured ? r.structured : {}
                const version = Core.shownText(String(s.version || ""), 40)
                if (key === root._shownAsset) {
                    root._holdSignoff(String(s.version || ""))
                    root._say("Signed off as version " + version + ".")
                } else {
                    root._say("Signed off " + name + " as version " + version + ".")
                }
            },
            error: e => {
                root._signoffOut = false
                const text = Core.shownText(String(e && (e.message || e.code) ? (e.message || e.code) : "The core didn't answer."), 2000)
                if (e && e.code === "core.unreachable") {
                    if (key === root._shownAsset)
                        root._holdSignoff("")
                    root._say("The connection was lost before the answer came: the sign-off may have gone through.")
                } else if (key === root._shownAsset) {
                    place.refusal = text
                } else {
                    root._say(name + " wasn't signed off: " + text)
                }
            },
            pending: p => root._confirm(p)
        })
    }

    // The sign-off's hold (above): `version` the one answered, "" when the answer was lost.
    function _holdSignoff(version) {
        _signoffSettling = true
        _signedVersion = version
        _signoffAsk = 0
        signoffTimer.restart()
    }

    function _showsSignoff() {
        return _signedVersion !== "" && String((detail.summary || {}).approved_version || "") === _signedVersion
    }

    function _endSignoffHold() {
        _signoffSettling = false
        _signedVersion = ""
        _signoffAsk = 0
        signoffTimer.stop()
    }

    // No read has shown the sign-off: the panel reads the asset itself.
    Timer {
        id: signoffTimer
        interval: root.settleMs
        onTriggered: {
            if (root._signoffSettling) {
                root._signoffAsk = 1
                root.detail.reload()
            }
        }
    }

    // Sign off or Override turned off while it had the keyboard: the view shown takes it.
    function _keyboardBack() {
        Qt.callLater(() => root._takeKeyboard(true))
    }

    // ---- what is shown ------------------------------------------------------------------------

    AssetDetail {
        id: detail
        core: root.core
        active: root.shown && (root.visible || !!pictureWindow.window)
        assetRef: root._refHere
    }

    property string _shownAsset: Rules.assetKey(detail.assetRef)
    on_ShownAssetChanged: {
        banner.refusal = ""
        _current = null
        _sealed = null
        if (_versionsAsk && _versionsAsk.key !== _shownAsset)
            _versionsAsk = null
        if (_noteAsk && _noteAsk.key !== _shownAsset)
            _noteAsk = null
        if (_runAsk && _runAsk.key !== _shownAsset)
            _runAsk = null
        selectedNoteId = ""
        // Another asset: the holds were for the one before.
        _endMarkHold()
        _endSignoffHold()
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spacing
        spacing: Theme.spacing / 2

        Text {
            objectName: "reviewOffline"
            Layout.fillWidth: true
            visible: root.hasAsset && !root.connected
            text: "The core isn't connected: nothing here can be changed until it is."
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: Theme.warning
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
        }

        RowLayout {
            Layout.fillWidth: true
            visible: root.hasAsset && !!root.detail.error && !root.detail.gone
            spacing: Theme.spacing

            Text {
                objectName: "reviewError"
                Layout.fillWidth: true
                visible: parent.visible
                text: root.detail.error
                      ? "The asset couldn't be read: " + Core.shownText(String(root.detail.error.message || root.detail.error.code || ""), 200)
                      : ""
                textFormat: Text.PlainText
                elide: Text.ElideRight
                color: Theme.danger
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            LButton {
                objectName: "reviewTryAgain"
                text: "Try again"
                requiresCore: true
                onClicked: root.detail.reload()
            }
        }

        AutoPickBanner {
            id: banner
            Layout.fillWidth: true
            Layout.preferredHeight: implicitHeight
            visible: root.readable && !!root.detail.autoPick && !root.versionsMode
            detail: root.detail
            busy: root._signoffOut || root._signoffSettling || !root._marksSettled
            gone: root.detail.gone
            openRounds: root.grid.rounds.length
            onOverrideRequested: (runId, take, version) => root._override(runId, take, version)
            onKeyboardLost: root._keyboardBack()
        }

        ReviewBar {
            id: viewBar
            Layout.fillWidth: true
            visible: root.readable
            shownView: root.shownView
            tilePx: root.tilePx
            canShow: ({grid: root.hasOpenRound, loupe: root.hasOpenRound || !!root._sealed,
                       compare: root.hasOpenRound || root.versionsMode, survey: root.hasOpenRound})
            hasPicture: !!pictureWindow.picture
            bindings: root.bindings
            onViewChosen: view => root._openView(view)
            onSizeChosen: px => root._setTilePx(px)
            onWindowChosen: pictureWindow.open()
            onKeyboardLost: root._keyboardBack()
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            RoundGrid {
                id: grid
                anchors.fill: parent
                detail: root.detail
                // Never wider than the panel (with no width yet, as asked).
                picturePx: width > 2 * Theme.spacing ? Math.min(root.tilePx, width - 2 * Theme.spacing) : root.tilePx
                onOpenAsked: root._openView("loupe")
                visible: root.hasOpenRound && root.shownView === "grid"
                onVisibleChanged: {
                    if (visible && root.activeFocus && !activeFocus)
                        forceActiveFocus(Qt.OtherFocusReason)
                }
            }

            // Loupe, made only while it is shown; it takes the keyboard when it comes while the
            // panel has it (as the grid does).
            Loader {
                id: loupeLoader
                objectName: "loupeLoader"
                anchors.fill: parent
                active: root.readable && root.shownView === "loupe" && (root.hasOpenRound || !!root._sealed)
                sourceComponent: LoupeView {
                    detail: root.detail
                    grid: root.grid
                    current: root.hasOpenRound ? root._current : null
                    sealed: root.hasOpenRound ? null : root._sealed
                    assetKey: root._shownAsset
                    quality: root._readQuality()
                    notePinsShown: root.notePinsShown
                    selectedNoteId: root.selectedNoteId
                    onNotePicked: id => root.notePicked(id)
                    onGridAsked: root._openView("grid")
                }
                onLoaded: {
                    if (root.activeFocus)
                        root._takeKeyboard()
                }
            }

            // Compare, made only while it is shown, with an open round or in versions mode.
            Loader {
                id: compareLoader
                objectName: "compareLoader"
                anchors.fill: parent
                active: root.readable && root.shownView === "compare" && (root.hasOpenRound || root.versionsMode)
                sourceComponent: CompareView {
                    panel: root
                    versions: root.versionsMode ? root._versionsAsk.versions : null
                }
                onLoaded: {
                    if (root.activeFocus)
                        root._takeKeyboard()
                }
            }

            // Survey, made only while it is shown, with an open round.
            Loader {
                id: surveyLoader
                objectName: "surveyLoader"
                anchors.fill: parent
                active: root.readable && root.shownView === "survey" && root.hasOpenRound
                sourceComponent: SurveyView {
                    panel: root
                }
                onLoaded: {
                    if (root.activeFocus)
                        root._takeKeyboard()
                }
            }

            // Grid's quick look: the current take at fit while Space is held.
            Loader {
                id: quickLookLoader
                objectName: "reviewQuickLookLoader"
                anchors.fill: parent
                z: 1
                active: root._quickLook && root.shownView === "grid" && root.hasOpenRound && !!root._current
                sourceComponent: Rectangle {
                    color: Theme.bg
                    Accessible.role: Accessible.Pane
                    Accessible.name: "Quick look of round " + (root._current ? root._current.round + ", take " + root._current.take : "")

                    ZoomView {
                        objectName: "reviewQuickLookPicture"
                        anchors.fill: parent
                        activeFocusOnTab: false
                        path: root._current ? root._current.path : ""
                        name: root._current ? Core.shownText(root._current.file, 200) : ""
                        mediaKind: root._current ? root._current.media_kind : "other"
                        quality: root._readQuality()
                    }
                }
            }

            Text {
                objectName: "reviewState"
                anchors.centerIn: parent
                width: Math.min(parent.width - 2 * Theme.spacing, 480)
                visible: text !== ""
                text: root.stateText
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }

            Text {
                objectName: "nothingToReview"
                anchors.centerIn: parent
                width: Math.min(parent.width - 2 * Theme.spacing, 480)
                visible: root.readable && root.grid.rounds.length === 0 && !loupeLoader.active && !compareLoader.active
                         && !surveyLoader.active
                text: "Nothing to review. This asset has no open takes."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                color: Theme.textMuted
                font.pixelSize: Theme.fontSize
                Accessible.role: Accessible.StaticText
                Accessible.name: text
            }
        }

        // The current take's QA checks, while the grid, the Loupe, Compare (of takes) or Survey has
        // the keyboard; while the picture window has it too, so that the pictures over it don't move.
        Text {
            objectName: "currentQaLine"
            Layout.fillWidth: true
            visible: text !== ""
            text: ((!!pictureWindow.window && !root.versionsMode) || (root.grid.activeFocus && root.grid.visible) || (!!root.loupe && root.loupe.activeFocus && root.hasOpenRound)
                   || (!!root.compare && root.compare.activeFocus && root._isCurrent(root.compare.activeTake))
                   || (!!root.survey && root.survey.activeFocus && root._isCurrent(root.survey.activeTake)))
                  && root.grid.currentQaText !== ""
                  ? "Round " + root.grid.currentRound + ", take " + root.grid.currentTake + " · QA " + root.grid.currentQaText
                  : ""
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.text
            font.pixelSize: Theme.fontSize
            Accessible.role: Accessible.StaticText
            Accessible.name: text
            Accessible.description: text
        }

        FinishButton {
            id: finishButton
            core: root.core
            active: root.shown && root.visible
            assetKey: root._shownAsset
            // `_current` is read a moment after the Grid's current take changed.
            take: root.hasOpenRound && !root.versionsMode && root._viewShowsActiveTake() && root._isCurrent(root._current)
                  ? root._current : null
            onSaid: line => message.sayWhole(line)
            onConfirmed: pending => root._confirm(pending)
            onKeyboardLost: root._keyboardBack()
        }

        ReviewMessage {
            id: message
            Layout.fillWidth: true
        }

        SignoffBar {
            id: bar
            Layout.fillWidth: true
            Layout.preferredHeight: implicitHeight
            visible: root.hasOpenRound && !root.versionsMode
            rounds: root.grid.rounds
            picks: root.grid.picks
            nextVersions: root.detail.nextVersions
            proposedBump: root.detail.proposedBump
            assetKey: root._shownAsset
            busy: root._signoffOut || root._signoffSettling
            waiting: !root._marksSettled
            gone: root.detail.gone
            onSignOff: (runId, takes, bump, keepRuns) => root._signOff(runId, takes, bump, keepRuns)
            onKeyboardLost: root._keyboardBack()
        }
    }

    ReviewPicture {
        id: pictureWindow
        review: root
    }
}
