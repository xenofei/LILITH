// The Inspector's actions area (CORE-154, CORE-157, CORE-170, APP-039, ARCH-060; Appendix H "Moved
// and copied folders", "Trash an asset", "Deprecation", "Trust"), under the tabs of the asset view.
// Top to bottom, only what applies to the asset read:
//   - the repair block, when `repair` isn't null: what is wrong in words, and "Accept move"
//     (`asset.accept_move`) for a moved folder or "Make independent copy" (`asset.make_independent`)
//     for a copy or a shared identity; a manifest that needs repair by hand has no button;
//   - the trust block, when files are untrusted: how many, the first three, "Mark as trusted"
//     (`app/asset.trust`, which marks them all);
//   - one row of buttons: "Copy" and "Copy reference" (APP-068: the approved version's
//     file, and the asset's ref as text, through CopyOut; they write nothing, so they aren't sent
//     through `run` and the busy and confirmation states don't turn them off: Copy is on while an
//     asset with an approved version is held, the core is ready and no copy is out, and says why
//     when there is no approved version; Copy reference is on while an asset is held), then
//     "Deprecate" or "Undo deprecate" (`asset.deprecate`), "Move to trash" (`asset.trash`, which
//     asks for a confirmation);
//   - the actions line (objectName "actionLine"): what the last action came to, plain text.
// While the asset is gone it shows nothing (height 0). Every button that writes is off while a
// write can't be made (`panel.canWrite`, `requiresCore`) or a call is out, and says why.
//
// `run(name, args, on)` is the one way an Inspector action is sent, the Versions tab's included
// (through `panel.actions`): the call names the asset shown when it is made, `{project, asset_id}`
// with `args` merged in. A tool goes through CoreCall.call, an `app/` method through
// CoreCall.appCall. One call at a time: while one is out `busy` is true and `run` sends nothing.
// A tool's pending confirmation opens the Confirmations panel on it and the call waits for the
// answer ("Waiting for your confirmation."); an `app/` method's ends it, a failure. The answer:
//   - for the asset the Inspector holds (the same asset, in asset mode, not gone), whether the
//     panel is in front, behind another tab or hidden: `on.ok(result)` gives the line's words (the
//     tool's `structured`, or the method's result itself); a failure's words are `on.words[code]`,
//     else, for `core.unreachable`, "it wasn't sent" words when its data says nothing was sent
//     (`notSentText`: "The core isn't connected, so it wasn't sent and nothing changed.", "The
//     workspace changed before it was sent, so it wasn't sent and nothing changed." or "It wasn't
//     sent, so nothing changed.") and the connection sentence (`unreachableText`) otherwise, else
//     the core's message as shown;
//     `on.failed(error, words)` may say them itself (true) instead of the line, in the warning
//     colour;
//   - for another asset (the one held changed meanwhile), or for the asset held while it is gone:
//     a success says nothing; a failure is said with the asset's id ("img_dock: <words>", the
//     words `on.late(words)` when given) on the actions line while an asset is held and not gone
//     (`held`), else in the panel's `editError` (for a gone asset, on the Info tab).
// The line is cleared when the asset held changes and when it goes; coming back to an asset whose
// call still waits for its confirmation says "Waiting for your confirmation." again. Nothing is
// queued or sent later. Only the keyboard (below) looks at what is visible.
//
// A long call (`on.long`: `asset.restore_version`, PDF-R22) that has had no outcome for
// `slowWaitMs` (CoreCall.SLOW_WAIT_MS) sets `slow`, which the restore dialog shows as "This is
// taking longer than usual." with "Stop waiting" (SlowWaitLine, PDF-R23). `stopWaiting()` (the
// restore dialog closed in any way while its call is out) lets go of the wait: `busy` goes, so
// every Inspector and Notes write comes back, and the asset is read again.
// A call waiting for its confirmation is not let go: the Confirmations panel answers it. The call
// itself isn't dropped: the core goes on with it. The asset's writes that take its version lock
// (`asset.deprecate`, `asset.trash`, the repairs and the notes) wait for it there; `app/asset.trust`
// and `app/asset.ai_edit` take no lock, but every manifest write is hash-checked and re-applied,
// so neither overwrites the other and nothing written after it is lost. When its answer comes it
// is said as a late one: on the line for the asset held (with its id when it is another asset,
// in `editError` while none is held), success in `on.stopped.ok(result)`'s words ("The action you
// stopped waiting for finished." by default) with the asset read again, a failure in
// `on.stopped.failed(words)`'s ("The action you stopped waiting for didn't go through: <words>"
// by default). A failure that is a lost connection (`core.unreachable` that may have been sent)
// says nothing went or didn't go through: `on.stopped.lost()`'s words ("The connection was lost
// before the action you stopped waiting for answered: it may have gone through." by default).
// With `on.stopped.readBack(result, restarted)`, a lost connection is read back, whether the wait
// was let go of or not (the restore dialog, still open, closes and says `on.failed`'s words on
// the line): the asset is read (`asset.get`) as soon as the core is ready again in the workspace
// the call was sent in, and the words that returns ({words, warning, open}; null keeps the line)
// replace the line. `restarted` is true when the core's instance (`Core.coreInstance`) isn't the
// one the call was sent to, so the call ended with it. An outcome with `open` (the same core may
// still be at it) keeps the read-back: it is read again, and its words said again when they
// change, on each event of the asset's topic that `on.stopped.settles(data)` accepts (true), on
// the topic's snapshot and at each ready; an event that `settles` answers with words
// ({words, warning}) says them and ends the read-back without a read (a restore the core says
// failed). The topic is followed for it (CoreCall.subscribe; Core counts subscribers, so
// AssetDetail's own following is untouched) from the lost connection until the read-back ends.
// A reconnect to the same core replays the topic's events missed meanwhile; a snapshot comes
// only for a topic first subscribed while the core was away. A read that meets a lost
// connection again waits for the next ready; any other failure, or another workspace, keeps the
// line and ends the read-back. No timer.
//
// The keyboard (APP-156), by a snapshot, with nothing on the window's focus changes: when an
// action is sent from a control of the asset view that has the keyboard, that control is kept,
// and, one `Qt.callLater` later, where Qt put the keyboard when the control turned off
// (`_movedTo`). At the answer the keyboard is given back only if the panel is visible, its window
// is active and the window's focus item is still `_movedTo`: to the control when it is shown and
// on, else the next control that is on of this area (`buttons`), or of the tab (its
// `focusAfter`), else the tab row. In every other case it is left where it is. The snapshot is
// forgotten at the answer, when the asset shown changes and when the panel hides. A re-read that
// takes away or turns off the control with the keyboard (`keepFocus`, this area's and the
// Versions and Notes tabs') gives it on by the same order and the same conditions, decided as the
// re-read is applied (the focus item is then the one Qt has just put it on; the tab is found
// before, as a control made again is out of the tree by then).
//
// It reads `detail.summary` when the detail's `updated()` comes, and nothing else: no timer and no
// subscription of its own.
pragma ComponentBehavior: Bound
import QtQuick
import Lilith.Core
import Lilith.UiKit
import "../../core/CoreCall.js" as CoreCall

Column {
    id: area

    required property var panel

    // A call is out, and it waits for a confirmation.
    readonly property bool busy: _busy
    readonly property bool waiting: _waiting
    // The long call out has waited `slowWaitMs` (CoreCall.SLOW_WAIT_MS; a test sets less).
    readonly property bool slow: _slow
    property int slowWaitMs: CoreCall.SLOW_WAIT_MS
    readonly property string lineText: _line
    readonly property bool lineWarning: _warning
    // The summary last read of the asset shown ({} before its first read).
    readonly property var summary: _summary
    // The repair the asset needs ({kind, from?, to?, other?}), or null.
    readonly property var repair: _summary.repair && typeof _summary.repair === "object" ? _summary.repair : null
    // The untrusted files, in the record's order.
    readonly property var untrusted: {
        const t = _summary.trust && typeof _summary.trust === "object" ? _summary.trust : {}
        // As the core reads them: a null record is skipped; any other that isn't trusted (a missing
        // or bad state included) counts.
        return Object.keys(t).filter(p => t[p] !== null && !(t[p] && t[p].state === "trusted"))
    }
    readonly property bool deprecated: _summary.status === "deprecated"
    // Why the buttons are off, in words, or "" when they are on.
    readonly property string blockText: !panel.canWrite ? panel.writeBlock
                                      : _waiting ? "Waiting for your confirmation."
                                      : _busy ? "Waiting for the answer to the last action." : ""
    readonly property string unreachableText: "The connection was lost before the answer came: it may have gone through."

    // A `core.unreachable` whose data says nothing was sent (`{sent: false, reason}`), in words.
    function notSentText(reason) {
        if (reason === "not_connected")
            return "The core isn't connected, so it wasn't sent and nothing changed."
        if (reason === "workspace_changed")
            return "The workspace changed before it was sent, so it wasn't sent and nothing changed."
        return "It wasn't sent, so nothing changed."
    }

    property bool _busy: false
    property bool _waiting: false
    property bool _slow: false
    // The read-backs that wait (see the header): {n, sent, decide, settles, late, topic, sub, out,
    // again, said}.
    property var _readBacks: []
    // The number of the call the area waits for (0: none), and the last number given.
    property int _out: 0
    property int _calls: 0
    property string _line
    property bool _warning: false
    property var _summary: ({})
    property string _summaryKey
    // The key of the asset the call out is for.
    property string _outKey
    // The snapshot (see the header): the control the call out was sent from, whether it showed the
    // focus ring, and where Qt put the keyboard after the send (null too when it put it nowhere).
    property Item _sender: null
    property bool _ring: false
    property Item _movedTo: null
    property int _sends: 0

    // This area's buttons: those that write, top to bottom, then the two that copy (last, so the
    // keyboard leaving a write button goes to the next write button first).
    readonly property var buttons: [repairButton, trustButton, deprecateButton, trashButton, copyButton,
                                    copyReferenceButton]
    readonly property alias copyOut: copyOut
    // The approved version of the asset read, or "".
    readonly property string approvedVersion: typeof _summary.approved_version === "string" ? _summary.approved_version : ""

    // An asset is held and not gone: what the area shows and where a line goes, seen or not.
    readonly property bool held: panel.mode === "asset" && !panel.detail.gone

    objectName: "inspectorActionsArea"
    visible: held
    height: visible ? implicitHeight : 0
    spacing: Theme.spacing / 2
    topPadding: Theme.spacing / 2
    bottomPadding: Theme.spacing / 2

    // The actions line's words; `warning` in the warning colour.
    function say(words, warning) {
        _line = words || ""
        _warning = !!warning && _line !== ""
    }

    function run(name, args, on) {
        const h = on || {}
        const n = panel.nameOf(panel.assetRef)
        if (_busy || !panel.canWrite || !n)
            return false
        const key = panel.keyOf(panel.assetRef)
        const params = Object.assign({project: n.project, asset_id: n.asset_id}, args || {})
        // The asset still held, and not gone; never what is visible.
        const here = () => panel.keyOf(panel.assetRef) === key && held
        _outKey = key
        const w = area.Window.window
        const f = w ? w.activeFocusItem : null
        _sender = _isControl(f) ? f : null
        _ring = !!_sender && f.visualFocus === true
        _movedTo = null
        const send = ++_sends
        const number = ++_calls
        // Where the call goes: the core's instance and the workspace, for a read-back.
        const sentTo = {instance: String(panel.core.coreInstance || ""), workspace: _workspaceId()}
        const topic = "asset:" + key
        // The area still waits for this call: not let go by stopWaiting.
        const mine = () => _out === number
        _out = number
        _busy = true
        _waiting = false
        _slow = false
        say("", false)
        if (_sender)
            Qt.callLater(() => {
                if (_sends === send)
                    _movedTo = w.activeFocusItem
            })
        // An answer to a call let go of: said as a late one (see the header).
        const late = (words, warning) => {
            if (here())
                say(words, warning)
            else if (held)
                say(panel.shownText(n.asset_id, 100) + ": " + words, warning)
            else
                panel.editError = panel.shownText(n.asset_id, 100) + ": " + words
        }
        const stopped = h.stopped || {}
        const ok = result => {
            if (!mine()) {
                late(stopped.ok ? stopped.ok(result) : "The action you stopped waiting for finished.", false)
                if (here())
                    panel.detail.reload()
                return
            }
            _out = 0
            _busy = false
            _waiting = false
            _slow = false
            if (here())
                say(h.ok ? h.ok(result) : "", false)
            _giveBack()
        }
        const failed = error => {
            const e = error || {}
            const notSent = e.code === "core.unreachable" && !!e.data && e.data.sent === false
            const words = (h.words && h.words[e.code])
                          || (notSent ? notSentText(e.data.reason)
                              : e.code === "core.unreachable" ? unreachableText
                              : panel.shownText(e.message || e.code || "", 300))
            // It may have gone through.
            const lost = e.code === "core.unreachable" && !notSent
            if (!mine()) {
                if (!lost) {
                    late(stopped.failed ? stopped.failed(words)
                                        : "The action you stopped waiting for didn't go through: " + words, true)
                    return
                }
                late(stopped.lost ? stopped.lost()
                                  : "The connection was lost before the action you stopped waiting for answered: "
                                    + "it may have gone through.", true)
                if (stopped.readBack)
                    _queueReadBack(n, sentTo, stopped, late, topic)
                return
            }
            _out = 0
            _busy = false
            _waiting = false
            _slow = false
            if (!here()) {
                const said = panel.shownText(n.asset_id, 100) + ": " + (h.late ? h.late(words) : words)
                if (held)
                    say(said, true)
                else
                    panel.editError = said
            } else if (!(h.failed && h.failed(e, words))) {
                say(words, true)
            }
            _giveBack()
            if (lost && stopped.readBack)
                _queueReadBack(n, sentTo, stopped, late, topic)
        }
        if (name.indexOf("app/") === 0) {
            CoreCall.appCall(panel.core, name, params, {
                owner: area,
                ok: ok,
                error: failed,
                pending: () => failed({code: "confirm.pending",
                                       message: "It asked for a confirmation, which this action doesn't wait for: nothing was done."})
            })
        } else {
            CoreCall.call(panel.core, name, params, {
                owner: area,
                slowAfterMs: h.long ? area.slowWaitMs : undefined,
                slow: h.long ? () => {
                    if (mine())
                        _slow = true
                } : undefined,
                ok: result => ok(result ? result.structured : null),
                error: failed,
                pending: p => {
                    if (!mine())
                        return
                    _waiting = true
                    if (here())
                        say("Waiting for your confirmation.", false)
                    if (panel.shell)
                        panel.shell.openPanelOn("confirmations", "showConfirmation", p.confirmation_id, true)
                }
            })
        }
        return true
    }

    // Lets go of the call out (see the header): `busy` goes and its asset, while held, is read
    // again. Not while the call waits for its confirmation. False when there was nothing to let go
    // of.
    function stopWaiting() {
        if (!_busy || _waiting)
            return false
        _out = 0
        _busy = false
        _slow = false
        _forget()
        if (held && panel.keyOf(panel.assetRef) === _outKey)
            panel.detail.reload()
        return true
    }

    function _workspaceId() {
        const ws = panel.core ? panel.core.workspace : null
        return ws && ws.id !== undefined && ws.id !== null ? String(ws.id) : ""
    }

    // A lost connection's read-back (see the header): queued, its asset's topic followed when
    // `stopped.settles` is given, and read once the core is ready.
    function _queueReadBack(n, sentTo, stopped, late, topic) {
        const r = {n: n, sent: sentTo, decide: stopped.readBack, settles: stopped.settles || null, late: late,
                   topic: topic, sub: null, out: false, again: false, said: ""}
        if (r.settles)
            r.sub = CoreCall.subscribe(panel.core, topic, area, (kind, seq, data) => {
                const settled = kind === "event" ? r.settles(data) : kind === "snapshot"
                if (settled && typeof settled === "object")
                    area._settle(r, settled)
                else if (settled)
                    area._readOne(r)
            })
        _readBacks = _readBacks.concat([r])
        _readBack()
    }

    // The read-back is settled, or can't be: it is let go of, and its topic with it.
    function _dropReadBack(r) {
        if (r.sub)
            r.sub.unsubscribe()
        r.sub = null
        _readBacks = _readBacks.filter(x => x !== r)
    }

    // An event said what came of `r` ({words, warning}): said, and the read-back ends.
    function _settle(r, said) {
        if (_readBacks.indexOf(r) < 0)
            return
        if (said.words !== r.said)
            r.late(said.words, !!said.warning)
        _dropReadBack(r)
    }

    // Reads the read-backs that wait (see the header), once the core is ready.
    function _readBack() {
        if (!panel.core || panel.core.connection !== "ready")
            return
        for (const r of _readBacks.slice())
            _readOne(r)
    }

    // Reads `r`'s asset, one read at a time: one wanted meanwhile follows it.
    function _readOne(r) {
        if (_readBacks.indexOf(r) < 0 || !panel.core || panel.core.connection !== "ready")
            return
        // Another workspace can't be read for it: its line stays.
        if (r.sent.workspace !== _workspaceId()) {
            _dropReadBack(r)
            return
        }
        if (r.out) {
            r.again = true
            return
        }
        r.out = true
        r.again = false
        CoreCall.call(panel.core, "asset.get", {project: r.n.project, asset_id: r.n.asset_id}, {
            owner: area,
            ok: result => {
                r.out = false
                if (_readBacks.indexOf(r) < 0)
                    return
                const now = String(panel.core.coreInstance || "")
                const restarted = r.sent.instance !== "" && now !== "" && now !== r.sent.instance
                const said = r.decide(result ? result.structured : null, restarted)
                // Words said once: a read that comes to the same leaves the line as it is now.
                if (said && said.words !== r.said) {
                    r.said = said.words
                    r.late(said.words, !!said.warning)
                }
                if (!said || !said.open)
                    _dropReadBack(r)
                else if (r.again)
                    _readOne(r)
            },
            error: e => {
                r.out = false
                // A lost connection again: the next ready reads it.
                if (!(e && e.code === "core.unreachable"))
                    _dropReadBack(r)
            }
        })
    }

    function refresh() {
        const d = panel.detail
        const key = panel.keyOf(panel.assetRef)
        if (d.loaded && !d.gone && d.error === undefined) {
            // A copy of what is used: the summary's values read through to the detail's current one.
            const s = d.summary && typeof d.summary === "object" ? d.summary : {}
            _summary = JSON.parse(JSON.stringify({status: s.status, repair: s.repair, trust: s.trust, type: s.type,
                                                  approved_version: s.approved_version, display: s.display}))
            _summaryKey = key
        } else if (_summaryKey !== key) {
            _summary = ({})
            _summaryKey = ""
        }
    }

    function _holds(container, item) {
        for (let p = item; p; p = p.parent) {
            if (p === container)
                return true
        }
        return false
    }

    function _usable(item) {
        if (!item || !item.visible || !item.enabled)
            return false
        for (let p = item.parent; p; p = p.parent) {
            if (!p.visible)
                return false
        }
        return true
    }

    // A control of the asset view.
    function _isControl(item) {
        return !!item && !!panel.assetView && _holds(panel.assetView, item) && item !== panel.assetView
               && (item.activeFocusOnTab === true || typeof item.focusPolicy === "number")
    }

    // The panel is visible and its window active: the keyboard may be given.
    function _mayGive() {
        const w = area.Window.window
        return !!w && panel.visible && w.active
    }

    function _forget() {
        _sender = null
        _ring = false
        _movedTo = null
        ++_sends
    }

    // At an answer: the keyboard back to the sending control or on (see the header), only if it is
    // still where Qt put it after the send.
    function _giveBack() {
        const sender = _sender
        const moved = _movedTo
        const ring = _ring
        _forget()
        if (sender && _mayGive() && area.Window.window.activeFocusItem === moved)
            _giveTo(sender, ring)
    }

    // Runs `change` (a re-read applied); when it takes away or turns off the control of the asset
    // view that had the keyboard, the keyboard goes on from it (see the header). Qt has moved it
    // by the time `change` returns, so the focus item is the one Qt put it on.
    function keepFocus(change) {
        const w = area.Window.window
        const f = w ? w.activeFocusItem : null
        const held = _isControl(f) ? f : null
        const ring = !!held && held.visualFocus === true
        // Its tab, found before the re-read: a control the re-read makes again is out of the tree.
        const owner = held ? _focusOwner(held) : null
        change()
        if (held && !_usable(held) && _mayGive())
            _giveTo(held, ring, owner)
    }

    // The nearest item above `item` with a `focusAfter`, or null.
    function _focusOwner(item) {
        for (let p = item.parent; p; p = p.parent) {
            if (typeof p.focusAfter === "function")
                return p
        }
        return null
    }

    // The keyboard to `last` when it is shown and on, else the next control that is on (`owner`:
    // the tab with `focusAfter` that held `last`, when known).
    function _giveTo(last, ring, owner) {
        const reason = ring ? Qt.TabFocusReason : Qt.OtherFocusReason
        if (_usable(last)) {
            last.forceActiveFocus(reason)
            return
        }
        const at = buttons.indexOf(last)
        if (at >= 0 && area.visible) {
            const order = buttons.slice(at + 1).concat(buttons.slice(0, at).reverse())
            const next = order.find(b => _usable(b))
            if (next) {
                next.forceActiveFocus(reason)
                return
            }
        }
        const p = owner || _focusOwner(last)
        if (p && p.focusAfter(last))
            return
        panel.focusTabs()
    }

    // The repair block's words.
    function repairWords(r) {
        if (!r)
            return ""
        const name = v => panel.shownText(v, 200)
        if (r.kind === "moved")
            return "This asset's folder was moved from " + name(r.from) + " to " + name(r.to) + "."
        if (r.kind === "copy")
            return "This asset's folder is a copy of " + name(r.other) + "."
        if (r.kind === "duplicate_uuid")
            return "This asset has the same identity as " + name(r.other) + "."
        if (r.kind === "invalid")
            return "This asset's manifest needs repair by hand. LILITH never rewrites it."
        return "This asset needs repair."
    }

    function repairNow() {
        const r = repair
        if (!r)
            return
        const notNeeded = e => {
            if (e.code === "repair.not_needed")
                panel.detail.reload()
            return false
        }
        if (r.kind === "moved")
            run("asset.accept_move", {}, {ok: () => "Move accepted.", failed: notNeeded})
        else if (r.kind === "copy" || r.kind === "duplicate_uuid")
            run("asset.make_independent", {}, {ok: () => "Made independent.", failed: notNeeded})
    }

    function markTrusted() {
        run("app/asset.trust", {}, {ok: r => {
            const n = r && Array.isArray(r.trusted) ? r.trusted.length : 0
            return n === 0 ? "Nothing needed marking." : "Marked " + n + (n === 1 ? " file" : " files") + " as trusted."
        }})
    }

    function toggleDeprecated() {
        const undo = deprecated
        run("asset.deprecate", {deprecated: !undo}, {ok: () => undo ? "No longer deprecated." : "Deprecated."})
    }

    function trash() {
        run("asset.trash", {}, {ok: () => "",
                                words: {"confirm.denied": "Not moved to the trash.",
                                        "confirm.expired": "The confirmation ran out: nothing was moved."}})
    }

    // What CopyOut copies: the asset shown, its approved version.
    function _copyItem() {
        const n = panel.nameOf(panel.assetRef)
        if (!n)
            return null
        const display = _summary.display && typeof _summary.display === "object" ? _summary.display : {}
        return {ref: panel.assetRef, project: n.project, asset_id: n.asset_id, type: String(_summary.type || ""),
                version: approvedVersion, thumb: typeof display.path === "string" ? display.path : ""}
    }

    function copy() {
        const it = _copyItem()
        if (it)
            keepFocus(() => copyOut.copy(it))
    }

    function copyReference() {
        if (panel.assetRef !== "")
            copyOut.copyReference([panel.assetRef])
    }

    CopyOut {
        id: copyOut
        core: area.panel.core
        onSaid: (words, warning) => area.say(words, warning)
        // Taken back only while the line still shows it.
        onUnsaid: words => {
            if (area._line === words)
                area.say("", false)
        }
    }

    Component.onCompleted: refresh()

    Connections {
        target: area.panel.detail
        function onUpdated() {
            area.keepFocus(area.refresh)
        }
        function onGoneChanged() {
            if (area.panel.detail.gone)
                area.say("", false)
        }
    }

    Connections {
        target: area.panel.core
        ignoreUnknownSignals: true
        function onConnectionChanged() {
            if (area._readBacks.length > 0)
                area._readBack()
        }
    }

    Connections {
        target: area.panel
        function onAssetRefChanged() {
            area._forget()
            const waits = area._waiting && area._outKey === area.panel.keyOf(area.panel.assetRef)
            area.say(waits ? "Waiting for your confirmation." : "", false)
            area.refresh()
        }
        function onVisibleChanged() {
            if (!area.panel.visible)
                area._forget()
        }
    }

    component Line: Text {
        width: area.width
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontSize
        wrapMode: Text.Wrap
        maximumLineCount: 3
        elide: Text.ElideRight
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    component Action: LButton {
        requiresCore: true
        enabled: area.blockText === ""
        Accessible.description: area.blockText
    }

    Column {
        objectName: "repairBlock"
        visible: area.repair !== null
        width: area.width
        spacing: Theme.spacing / 4

        Line {
            objectName: "repairText"
            text: area.repairWords(area.repair)
            color: Theme.warning
        }

        Action {
            id: repairButton
            objectName: "repairButton"
            visible: !!area.repair && ["moved", "copy", "duplicate_uuid"].indexOf(area.repair.kind) >= 0
            text: area.repair && area.repair.kind === "moved" ? "Accept move" : "Make independent copy"
            onClicked: area.repairNow()
        }
    }

    Column {
        objectName: "trustBlock"
        visible: area.untrusted.length > 0
        width: area.width
        spacing: Theme.spacing / 4

        Line {
            objectName: "trustHeading"
            text: area.untrusted.length === 1 ? "1 file is untrusted" : area.untrusted.length + " files are untrusted"
        }

        Repeater {
            model: area.untrusted.slice(0, 3)
            delegate: Line {
                required property var modelData
                objectName: "trustPath"
                x: Theme.spacing
                width: area.width - Theme.spacing
                text: area.panel.shownText(modelData, 300)
                color: Theme.textMuted
                wrapMode: Text.NoWrap
                elide: Text.ElideMiddle
            }
        }

        Line {
            objectName: "trustMore"
            visible: area.untrusted.length > 3
            x: Theme.spacing
            width: area.width - Theme.spacing
            text: "and " + (area.untrusted.length - 3) + " more"
            color: Theme.textMuted
        }

        Action {
            id: trustButton
            objectName: "trustButton"
            text: "Mark as trusted"
            onClicked: area.markTrusted()
        }
    }

    Flow {
        width: area.width
        spacing: Theme.spacing / 2

        LButton {
            id: copyButton
            objectName: "copyButton"
            text: "Copy"
            requiresCore: true
            enabled: area.held && area.approvedVersion !== "" && !copyOut.busy
            Accessible.description: area.approvedVersion === "" ? Exports.whyNot("unsealed") : ""
            onClicked: area.copy()
        }

        LButton {
            id: copyReferenceButton
            objectName: "copyReferenceButton"
            text: "Copy reference"
            enabled: area.held
            onClicked: area.copyReference()
        }

        Action {
            id: deprecateButton
            objectName: "deprecateButton"
            text: area.deprecated ? "Undo deprecate" : "Deprecate"
            onClicked: area.toggleDeprecated()
        }

        Action {
            id: trashButton
            objectName: "trashButton"
            text: "Move to trash"
            onClicked: area.trash()
        }
    }

    Line {
        objectName: "actionLine"
        readonly property bool warning: area._warning
        visible: text !== ""
        text: area._line
        color: warning ? Theme.warning : Theme.textMuted
    }
}
