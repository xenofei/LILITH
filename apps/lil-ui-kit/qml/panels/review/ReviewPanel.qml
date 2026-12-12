// Review (APP-112, APP-161, APP-163; Appendix J "Review"): one asset's open rounds and their takes,
// culled with the keys, and signed off. This task builds its Grid view (RoundGrid); Loupe, Compare
// and Survey come with Tasks 22 and 23, the notes with Task 24.
//
// The asset: the panel's one AssetDetail (`detail`), active only while the panel is shown and
// visible, so a panel that isn't shown holds no `asset:` subscription. Its `assetRef` is the last
// of: the shell Selection's `active` when it changes to an asset's ref (an Inbox item or nothing
// leaves the asset as it is), and the `ref` of a `showView` call. With no asset it says, in one
// sentence, to select one in the Asset browser. What it reads of the detail more than one thing at
// a time (RoundGrid, AutoPickBanner) follows the detail's `updated()`.
//
// Views: `view` is what was asked (`grid`, `loupe`, `compare` or `survey`), `shownView` what is
// shown: `view` when `views` lists it, else `grid`. Only the Grid view is built, so `views` is
// ["grid"]; a later task adds its name there and an item shown while `shownView` names it.
//   showView({ref, view}, focus)   sets the asset (when `ref` names one) and stores `view`; any other
//                                  `view` changes nothing (a warning says so). With `focus` the
//                                  panel takes the keyboard (the grid, once it shows). As the
//                                  Asset browser's setFilter.
//   compareVersions(arg, focus)    Task 23's; does nothing yet.
// While the keyboard is inside the panel it writes the shell Selection's `scope`: "grid" while the
// Grid view is shown (Tasks 22 and 23 write "active" for theirs), then `selectionChanged()`. It
// writes no other field.
//
// Keys (P4c-R16): the panel's root is a ScopeKeys (scope "browser_review"), so a key reaches it only
// through the focus chain and never while text is typed. On the current take (RoundGrid): P, X, U
// flag it pick, reject or clear (`flag: null`); Shift+P and Shift+X flag it and move to the next
// take at once (across a round's end; the last take stays); 0 to 5 rate it (0 clears). Each is
// `asset.mark {project, asset_id, run_id, take, flag | rating, review_view: "grid"}`. 6 to 9 set
// the shown asset's label (a take has none), as the browser sends it for one asset:
// `asset.mark {project, asset_id, label}`. B puts the shown asset in the quick collection or takes
// it out: it reads the quick collection (`collections.list`), then sends one `collection.save`
// (`add` the asset's `<project>/<asset_id>`, or `remove` every stored name that leads to it); a
// second B while that is out sends nothing. G, E, C and N call showView's path for the shown asset.
// Space (quick look), A and Shift+A (notes) are for Tasks 22 and 24. With no asset, a gone asset,
// no open round or no current take, the take keys send nothing; while a sign-off is out they send
// nothing and the line says so.
//
// The queue: the marks go out one at a time, in the order pressed; a key pressed while one is out
// waits behind it; nothing is dropped or sent twice, and each carries its own asset. What waits is
// dropped, not sent, when the workspace changes, the connection leaves `ready` (or a call is
// answered `core.unreachable`) or the shown asset turns gone (the marks queued for that asset only),
// and the line says how many edits weren't sent; dropped because the connection went, when the
// next workspace is another one, the line's reason becomes "the workspace changed" (the count
// stays). A failed mark shows the core's words in the line. An asset ref of another workspace than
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
// While the grid has the keyboard, the current take's QA checks show in one line above the message
// line ("Round 2, take 3 · QA seams: fail; size: pass"), elided, the whole text its accessible
// description.
//
// States, in words: no asset; reading; nothing to review; gone (trashed, moved, unknown: nothing
// that writes is offered); a failed read (the core's words and "Try again"; what is shown is
// kept); not connected (everything that writes is off).
//
// What the shell passes (DockedPanel, ShellWindow.createDock) is declared with a literal default or
// none, never a binding, and only `core` and `title` are required.
import QtQuick
import QtQuick.Layouts
import Lilith.Core
import Lilith.UiKit
import "../../core/CoreCall.js" as CoreCall
import "TakeRoles.js" as TakeRoles

ScopeKeys {
    id: root

    required property var core
    required property string title
    // The app's state folder (Panels.js wantsStateDir); Review keeps nothing there yet.
    property string stateDir
    // True from the first time the panel is on the screen, then for good (P4c-R18).
    property bool shown
    // The shell's one Selection, set after Component.onCompleted (null in a test without one).
    property Selection selection: null
    // The shell (`openPanelOn`), or null.
    property var shell: null

    // The view asked, and the view shown (above).
    property string view: "grid"
    readonly property var views: ["grid"]
    readonly property string shownView: views.indexOf(view) >= 0 ? view : "grid"

    readonly property alias detail: detail
    readonly property alias grid: grid
    readonly property alias banner: banner
    readonly property alias bar: bar
    readonly property alias message: message

    readonly property bool connected: !!core && core.connection === "ready"
    readonly property bool hasAsset: detail.assetRef !== ""
    // `_assetRef` when it is of the session's workspace (or that isn't known yet), else "".
    readonly property string _refHere: _inWorkspace(_assetRef) ? _assetRef : ""
    // The asset is read and not gone: what is shown can be written to.
    readonly property bool readable: hasAsset && detail.loaded && !detail.gone
    readonly property bool hasOpenRound: readable && grid.rounds.length > 0
    readonly property bool signoffOut: _signoffOut

    readonly property string stateText: !hasAsset ? "Select an asset in the Asset browser to review its takes."
        : detail.gone ? (detail.goneReason === "trashed" ? "This asset is in the trash, so nothing here can be changed."
                         : detail.goneReason === "moved" ? "This asset was moved; select it again in the Asset browser to review it there."
                         : "This asset can't be found; it may have been renamed or removed.")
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
    // The places the shown asset's landed marks hold, key -> the mark's args (`_placeOf`); a mark
    // lost on the way (`_lostMark`) holds until a read the panel asked. `_readAsk`: 0, or 1 after
    // the panel asked a read, 2 after it asked once more (above).
    property var _heldMarks: ({})
    property bool _lostMark: false
    property int _readAsk: 0
    // Marks dropped because the connection went: how many, their workspace, and the line said.
    property var _connectionDrop: null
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

    scope: "browser_review"
    bindings: JSON.parse(ShellState.shortcuts())

    Accessible.role: Accessible.Pane
    Accessible.name: title

    onAction: name => _key(name)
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

    // `lil://<workspace>/<project>/<asset_id>`, with or without `@<version>` and `#…`.
    function _isAssetRef(ref) {
        return /^lil:\/\/[^\/@#]+\/[^\/@#]+\/[^\/@#]+(@[^\/#]*)?(#.*)?$/.test(ref)
    }

    function _inWorkspace(ref) {
        const id = _workspaceId()
        const m = /^lil:\/\/([^\/@#]+)\//.exec(String(ref || ""))
        return id === "" || !m || m[1] === id
    }

    function _assetKey(ref) {
        return String(ref || "").replace(/[@#].*$/, "")
    }

    function _followSelection() {
        if (!selection)
            return
        const active = String(selection.active || "")
        if (active === _lastActive)
            return
        _lastActive = active
        if (_isAssetRef(active))
            _assetRef = active
    }

    function showView(arg, focus) {
        const view = arg && arg.view !== undefined && arg.view !== null ? String(arg.view) : ""
        if (["grid", "loupe", "compare", "survey"].indexOf(view) < 0) {
            console.warn("Review: \"" + Core.shownText(view, 40) + "\" isn't a view it has, so it is ignored.")
            return
        }
        const ref = arg.ref !== undefined && arg.ref !== null ? String(arg.ref) : ""
        if (_isAssetRef(ref))
            _assetRef = ref
        root.view = view
        if (focus)
            _takeKeyboard()
    }

    // Task 23 fills this in (Compare of two sealed versions).
    function compareVersions(arg, focus) {
    }

    function _takeKeyboard() {
        if (grid.visible)
            grid.forceActiveFocus(Qt.OtherFocusReason)
        else
            root.forceActiveFocus(Qt.OtherFocusReason)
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
        case "flag.pick": return _flag("pick", false)
        case "flag.reject": return _flag("reject", false)
        case "flag.clear": return _flag(null, false)
        case "flag.pick_next": return _flag("pick", true)
        case "flag.reject_next": return _flag("reject", true)
        case "quick.toggle": return _quickToggle()
        }
        const rate = /^rate\.([0-5])$/.exec(name)
        if (rate)
            return _rate(Number(rate[1]))
        const label = /^label\.(red|yellow|green|blue)$/.exec(name)
        if (label)
            return _label(label[1])
    }

    // {project, asset_id} of the shown asset when something may be written to it, else null.
    function _asset() {
        if (!readable)
            return null
        const s = detail.summary || {}
        return s.project && s.asset_id ? {project: String(s.project), asset_id: String(s.asset_id)} : null
    }

    // The current take's {project, asset_id, run_id, take}, or null when the take keys send nothing.
    function _take() {
        const a = _asset()
        if (!a || grid.rounds.length === 0 || grid.currentTake <= 0 || grid.currentRunId === "")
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
        _send(Object.assign(t, {flag: flag, review_view: "grid"}))
        if (next)
            grid.move(1)
    }

    function _rate(n) {
        const t = _take()
        if (t)
            _send(Object.assign(t, {rating: n, review_view: "grid"}))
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
        const failed = e => {
            root._quickOut = false
            root._say("The quick collection wasn't changed: "
                      + Core.shownText(String(e && e.message ? e.message : "the core didn't answer."), 200))
        }
        CoreCall.call(core, "collections.list", {}, {
            owner: root,
            error: failed,
            ok: r => {
                const list = r && r.structured && Array.isArray(r.structured.collections) ? r.structured.collections : []
                const quick = list.find(c => !!c && c.builtin === "quick")
                if (!quick || typeof quick.id !== "string") {
                    failed({message: "the core listed no quick collection."})
                    return
                }
                // Every stored name that leads to the asset now: a `redirected` entry by its `to`.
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
        })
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

    // The place a mark writes: "label", or "<run_id>#<take>#flag" / "#rating".
    function _placeOf(m) {
        return "label" in m ? "label" : m.run_id + "#" + m.take + ("flag" in m ? "#flag" : "#rating")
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

    // A good `updated()` for a hold (above): "end" when it ends, "again" when the panel asked and
    // asks once more, "" when it waits on.
    // The second ask relies on the detail: an `updated()` after the first ask comes from a read's
    // answer (the bridge clears its read before telling, so the `reload()` here starts a new one)
    // or from a snapshot, and the detail delivers no snapshot of an older read once a newer read
    // was asked (a snapshot comes only after a subscribe, which a new read or a reconnect brings).
    // If the bridge ever changes that, an older read still out could take the second step and the
    // hold end one read early.
    function _holdStep(shows, ask) {
        if (shows || ask === 2)
            return "end"
        return ask === 1 ? "again" : ""
    }

    function _pump() {
        if (_out || _queue.length === 0)
            return
        if (!connected) {
            _drop("the core isn't connected")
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
        if (err)
            _say(Core.shownText(String(err.message || err.code || "The core didn't answer."), 200))
        // Landed, or lost on the way back (it may have gone through): the shown asset waits for a
        // read that shows it (or, lost, for a read the panel asks).
        if ((!err || err.code === "core.unreachable") && _isShown(args)) {
            _needRead = true
            if (err)
                _lostMark = true
            else
                _heldMarks[_placeOf(args)] = args
        }
        if (err && err.code === "core.unreachable")
            _drop("the core isn't connected")
        else
            _pump()
        _checkSettled()
    }

    // What waits (of asset `name` only, when given) is dropped, not sent; the line says how many.
    function _drop(why, name) {
        const keep = name ? _queue.filter(a => a.project + "/" + a.asset_id !== name) : []
        const n = _queue.length - keep.length
        if (n === 0)
            return
        _queue = keep
        const line = (n === 1 ? "1 edit wasn't sent: " : n + " edits weren't sent: ") + why + "."
        _say(line)
        _connectionDrop = why === "the core isn't connected" ? {n: n, workspace: _queueWorkspace, line: line} : null
        _checkSettled()
    }

    // Marks dropped because the connection went: when the workspace is now another one, the line
    // (if it still says that) says why in those words; the count stays.
    function _connectionDropSeen() {
        const d = _connectionDrop
        const now = _workspaceId()
        if (!d || now === "")
            return
        if (now !== d.workspace && message.text === d.line)
            _say((d.n === 1 ? "1 edit wasn't sent: " : d.n + " edits weren't sent: ") + "the workspace changed.")
        _connectionDrop = null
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
                const step = root._holdStep(root._showsSignoff(), root._signoffAsk)
                if (step === "end")
                    root._endSignoffHold()
                else if (step === "again") {
                    root._signoffAsk = 2
                    again = true
                }
            }
            if (root._needRead) {
                const step = root._holdStep(root._showsHeldMarks(), root._readAsk)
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
            if (root.detail.gone)
                root._drop("the asset is gone", root._shownName)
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
                root._drop("the core isn't connected")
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
            if (root._queue.length > 0 && root._workspaceId() !== root._queueWorkspace)
                root._drop("the workspace changed")
            else if (root.connected)
                root._connectionDropSeen()
        }
    }

    // ---- sign-off -----------------------------------------------------------------------------

    // A sign-off or Override may go: an asset, nothing out or settling, the marks settled.
    function _mayDecide() {
        return !!_asset() && !_signoffOut && !_signoffSettling && _marksSettled && connected
    }

    function _signOff(runId, takes, bump, keepRuns) {
        if (!_mayDecide())
            return
        _startSignoff(Object.assign(_asset(), {run_id: String(runId), takes: Array.from(takes).map(Number), bump: String(bump),
                                               keep_runs: Array.from(keepRuns).map(String), review_view: "grid"}), bar)
    }

    // Every other open round is kept open (pinned): an Override rejects none.
    function _override(runId, take, version) {
        if (!_mayDecide())
            return
        const keep = grid.rounds.map(r => r.run_id).filter(id => id !== String(runId))
        _startSignoff(Object.assign(_asset(), {run_id: String(runId), takes: [Number(take)], overrides: String(version),
                                               keep_runs: keep, review_view: "grid"}), banner)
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

    // Sign off or Override turned off while it had the keyboard: the grid takes it.
    function _keyboardBack() {
        Qt.callLater(() => {
            if (grid.visible && !grid.activeFocus)
                grid.forceActiveFocus(Qt.OtherFocusReason)
        })
    }

    // ---- what is shown ------------------------------------------------------------------------

    AssetDetail {
        id: detail
        core: root.core
        active: root.shown && root.visible
        assetRef: root._refHere
    }

    property string _shownAsset: _assetKey(detail.assetRef)
    on_ShownAssetChanged: {
        banner.refusal = ""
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
            visible: root.readable && !!root.detail.autoPick
            detail: root.detail
            busy: root._signoffOut || root._signoffSettling || !root._marksSettled
            gone: root.detail.gone
            openRounds: root.grid.rounds.length
            onOverrideRequested: (runId, take, version) => root._override(runId, take, version)
            onKeyboardLost: root._keyboardBack()
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            RoundGrid {
                id: grid
                anchors.fill: parent
                detail: root.detail
                visible: root.hasOpenRound && root.shownView === "grid"
                onVisibleChanged: {
                    if (visible && root.activeFocus && !activeFocus)
                        forceActiveFocus(Qt.OtherFocusReason)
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
                visible: root.readable && root.grid.rounds.length === 0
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

        // The current take's QA checks, while the grid has the keyboard.
        Text {
            objectName: "currentQaLine"
            Layout.fillWidth: true
            visible: text !== ""
            text: root.grid.activeFocus && root.grid.visible && root.grid.currentQaText !== ""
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

        ReviewMessage {
            id: message
            Layout.fillWidth: true
        }

        SignoffBar {
            id: bar
            Layout.fillWidth: true
            Layout.preferredHeight: implicitHeight
            visible: root.hasOpenRound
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
}
