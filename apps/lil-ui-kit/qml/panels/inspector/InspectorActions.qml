// The Inspector's actions area (CORE-154, CORE-157, CORE-170, APP-039, ARCH-060; Appendix H "Moved
// and copied folders", "Trash an asset", "Deprecation", "Trust"), under the tabs of the asset view.
// Top to bottom, only what applies to the asset read:
//   - the repair block, when `repair` isn't null: what is wrong in words, and "Accept move"
//     (`asset.accept_move`) for a moved folder or "Make independent copy" (`asset.make_independent`)
//     for a copy or a shared identity; a manifest that needs repair by hand has no button;
//   - the trust block, when files are untrusted: how many, the first three, "Mark as trusted"
//     (`app/asset.trust`, which marks them all);
//   - one row of buttons: "Deprecate" or "Undo deprecate" (`asset.deprecate`), "Move to trash"
//     (`asset.trash`, which asks for a confirmation);
//   - the actions line (objectName "actionLine"): what the last action came to, plain text.
// While the asset is gone it shows nothing (height 0). Every button is off while a write can't be
// made (`panel.canWrite`, `requiresCore`) or a call is out, and says why.
//
// `run(name, args, on)` is the one way an Inspector action is sent, the Versions tab's included
// (through `panel.actions`): the call names the asset shown when it is made, `{project, asset_id}`
// with `args` merged in. A tool goes through CoreCall.call, an `app/` method through
// CoreCall.appCall. One call at a time: while one is out `busy` is true and `run` sends nothing.
// A tool's pending confirmation opens the Confirmations panel on it and the call waits for the
// answer ("Waiting for your confirmation."); an `app/` method's ends it, a failure. The answer:
//   - for the asset still shown: `on.ok(result)` gives the line's words (the tool's `structured`,
//     or the method's result itself); a failure's words are `on.words[code]`, else the connection
//     sentence for `core.unreachable`, else the core's message as shown; `on.failed(error, words)`
//     may say them itself (true) instead of the line, in the warning colour;
//   - for another asset (the shown one changed meanwhile): a success says nothing; a failure goes
//     to the panel's `editError` with the asset's id.
// The line is cleared when the asset shown changes. Nothing is queued or sent later.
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
        return Object.keys(t).filter(p => t[p] && t[p].state === "untrusted")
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

    objectName: "inspectorActionsArea"
    visible: panel.mode === "asset" && !panel.detail.gone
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
        const here = () => panel.keyOf(panel.assetRef) === key
        _busy = true
        _waiting = false
        say("", false)
        const ok = result => {
            _busy = false
            _waiting = false
            if (here())
                say(h.ok ? h.ok(result) : "", false)
        }
        const failed = error => {
            _busy = false
            _waiting = false
            const e = error || {}
            const words = (h.words && h.words[e.code]) || (e.code === "core.unreachable" ? unreachableText
                          : panel.shownText(e.message || e.code || "", 300))
            if (!here()) {
                panel.editError = panel.shownText(n.asset_id, 100) + ": " + words
                return
            }
            if (h.failed && h.failed(e, words))
                return
            say(words, true)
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
            _summary = JSON.parse(JSON.stringify({status: s.status, repair: s.repair, trust: s.trust}))
            _summaryKey = key
        } else if (_summaryKey !== key) {
            _summary = ({})
            _summaryKey = ""
        }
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

    Component.onCompleted: refresh()

    Connections {
        target: area.panel.detail
        function onUpdated() {
            area.refresh()
        }
    }

    Connections {
        target: area.panel
        function onAssetRefChanged() {
            area.say("", false)
            area.refresh()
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
            objectName: "trustButton"
            text: "Mark as trusted"
            onClicked: area.markTrusted()
        }
    }

    Flow {
        width: area.width
        spacing: Theme.spacing / 2

        Action {
            objectName: "deprecateButton"
            text: area.deprecated ? "Undo deprecate" : "Deprecate"
            onClicked: area.toggleDeprecated()
        }

        Action {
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
