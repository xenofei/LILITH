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
//     else the connection sentence for `core.unreachable`, else the core's message as shown;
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

    property bool _busy: false
    property bool _waiting: false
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
        _busy = true
        _waiting = false
        say("", false)
        if (_sender)
            Qt.callLater(() => {
                if (_sends === send)
                    _movedTo = w.activeFocusItem
            })
        const ok = result => {
            _busy = false
            _waiting = false
            if (here())
                say(h.ok ? h.ok(result) : "", false)
            _giveBack()
        }
        const failed = error => {
            _busy = false
            _waiting = false
            const e = error || {}
            const words = (h.words && h.words[e.code]) || (e.code === "core.unreachable" ? unreachableText
                          : panel.shownText(e.message || e.code || "", 300))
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
                ok: result => ok(result ? result.structured : null),
                error: failed,
                pending: p => {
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
