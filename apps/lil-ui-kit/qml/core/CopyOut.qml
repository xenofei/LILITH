// CopyOut: Copy, drag-out and Copy reference of an asset's approved version (APP-068 to APP-070;
// P4c-R19, P4c-R35; Appendix J "Clipboard and drag-out"). The browser and the Inspector each hold
// one; it owns the whole sequence, so neither panel repeats it, and it shows nothing itself: what
// it has to say comes out of `said(words, warning)`, and `unsaid(words)` takes back words it said
// earlier (the panel's line drops them only while it still shows them).
//
//   copy(item)              Copy: the sealed version's primary file on the clipboard.
//   drag(item, dragImage)   drag-out of the same, with the file `dragImage` (the tile's own
//                           thumbnail) as its image.
//   copyReference(refs)     Copy reference: the refs as text, one per line.
// `item` is {ref, project, asset_id, type, version, thumb}: `version` the asset's approved
// version ("" when none), `thumb` its `display.path` ("" when none).
//
// A Copy: no approved version says Unsealed's words, no exports folder (`Exports.dir`) NoFolder's;
// then `asset.get_version` (a refusal says the core's words); the primary file is the first entry
// with `primary: true` (none: NoPrimary's words); when the file offers a bitmap, the thumbnail
// service's 4096 render is asked for and waited for (`Thumbs.changed`: `ready` gives it, `icon` no
// bitmap; the client's own time limit ends a `pending`), and while it waits the line says
// "Copying…" (not a warning; a Copy that doesn't wait shows nothing until its answer); then
// `Exports.prepare` (its `failed` says the reason's words, "The copy didn't work." for a failure
// with none) and `Clipboard.copy`, which says "Copied." only when the clipboard took it, else "The
// copy didn't work.". A drag is the same, except that the bitmap is offered only when the render
// is `ready` at once (a drag doesn't wait for a render) and the last step is `Clipboard.drag`. A
// drag whose data was refused says "The copy didn't work."; one that couldn't start because the
// button was let go says "The file is ready. Drag it again." when its file (over 64 MiB) was copied
// meanwhile, else nothing; a drag that ends says nothing.
//
// One at a time, across panels: a new Copy, drag or Copy reference, from this CopyOut or the other,
// replaces the one out from its start. Each start takes `Clipboard.serial` (a Copy or a drag by
// `Clipboard.cancel()`, which also drops a request still decoding); a request whose serial is no
// longer the latest is replaced, and its later answers set nothing and say nothing (a "Copying…"
// it said is taken back with `unsaid`, so a message another action said meanwhile stays). Every
// answer is also dropped when the workspace isn't the one the request started in, or the
// connection was lost meanwhile. `busy` is true from the start to the last answer. Values read
// out of a core answer or a row are copied before the next asynchronous step.
//
// Copy reference needs no core call and works for an asset with nothing sealed: "Copied the
// reference." or "Copied N references.".
import QtQuick
import Lilith.Core
import Lilith.Shim
import "CoreCall.js" as CoreCall

QtObject {
    id: root

    required property var core
    readonly property bool busy: _busy

    signal said(string words, bool warning)
    signal unsaid(string words)

    property bool _busy: false
    property int _serial: 0
    // The request out: its workspace, whether it is a drag, its drag image, the render waited for
    // (its workspace-relative path, "" when none), whether "Copying…" was said, the job, the
    // bitmap file, the Exports ticket, the payload's `eager`, and the Clipboard serial it holds
    // (`_inCall` while this CopyOut itself moves that serial).
    property string _workspace
    property bool _isDrag: false
    property string _dragImage
    property string _renderPath
    property bool _copying: false
    property var _job: null
    property string _bitmapFile
    property int _ticket: 0
    property bool _eager: false
    property int _placed: 0
    property bool _inCall: false
    property var _call: null

    function copy(item) {
        _start(item, false, "")
    }

    function drag(item, dragImageFile) {
        _start(item, true, dragImageFile || "")
    }

    function copyReference(refs) {
        const list = (refs || []).map(r => String(r)).filter(r => r !== "")
        if (list.length === 0)
            return
        _drop()
        Clipboard.copyText(list.join("\n"))
        said(list.length === 1 ? "Copied the reference." : "Copied " + list.length + " references.", false)
    }

    function _workspaceId() {
        return core && core.workspace ? String(core.workspace.id || "") : ""
    }

    // The request out is still the one with `serial`, in the workspace it started in, connected.
    function _here(serial) {
        return serial === _serial && _busy && _workspaceId() === _workspace && !!core && core.connection === "ready"
    }

    function _end(words, warning) {
        if (_call)
            _call.cancel()
        _call = null
        _busy = false
        _ticket = 0
        _renderPath = ""
        _job = null
        const shown = _copying
        _copying = false
        if (words !== "")
            said(words, warning)
        else if (shown)
            unsaid("Copying…")
    }

    // `Clipboard`'s serial moved by this CopyOut: what it holds now is the latest.
    function _take(move) {
        _inCall = true
        move()
        _inCall = false
        _placed = Clipboard.serial
    }

    // The request out is replaced: nothing more of it is said or set (its answers find another
    // serial).
    function _replaced() {
        ++_serial
        _end("", false)
    }

    // The request out is dropped, and whatever of it is still decoding.
    function _drop() {
        if (!_busy)
            return
        _take(() => Clipboard.cancel())
        _replaced()
    }

    function _start(item, isDrag, dragImage) {
        _drop()
        const it = JSON.parse(JSON.stringify(item || {}))
        const serial = ++_serial
        _take(() => Clipboard.cancel())
        _busy = true
        _isDrag = isDrag
        _dragImage = dragImage
        _eager = false
        _bitmapFile = ""
        _workspace = _workspaceId()
        if (!it.version) {
            _end(Exports.whyNot("unsealed"), true)
            return
        }
        if (Exports.dir === "") {
            _end(Exports.whyNot("no_folder"), true)
            return
        }
        _call = CoreCall.call(core, "asset.get_version",
                      {project: String(it.project), asset_id: String(it.asset_id), version: String(it.version)}, {
            owner: root,
            ok: r => {
                root._call = null
                if (!root._here(serial))
                    return
                root._read(serial, it, JSON.parse(JSON.stringify((r && r.structured) || {})))
            },
            error: e => {
                root._call = null
                if (!root._here(serial))
                    return
                root._end(Core.shownText(String(e && (e.message || e.code) || "The copy didn't work."), 300), true)
            }
        })
    }

    // `asset.get_version`'s answer: the primary file, then the render, then the prepare.
    function _read(serial, it, version) {
        const files = Array.isArray(version.files) ? version.files : []
        const primary = files.find(f => !!f && f.primary === true)
        if (!primary) {
            _end(Exports.whyNot("no_primary"), true)
            return
        }
        const path = String(primary.path || "")
        const name = path.split("/").pop()
        const mediaKind = String(primary.media_kind || "")
        _job = {root: String(core.workspace && core.workspace.path || ""), project: String(it.project),
                asset_id: String(it.asset_id), type: String(it.type || ""), version: String(it.version),
                ref: String(version.ref || ""), path: path, sha256: typeof primary.sha256 === "string" ? primary.sha256 : "",
                media_kind: mediaKind, thumb: String(it.thumb || "")}
        if (!Exports.offers(mediaKind, name).bitmap) {
            _prepare(serial)
            return
        }
        // The file as the thumbnail service names it: workspace-relative.
        _renderPath = Exports.workspacePath(String(it.project), String(it.asset_id), path)
        _render(serial)
    }

    // The 4096 render: `ready` gives the bitmap, `icon` none; `pending` waits (a Copy) or gives
    // none (a drag).
    function _render(serial) {
        const t = Thumbs.requestLarge(_renderPath, 4096)
        const state = t ? String(t.state) : "icon"
        if (state === "pending" && !_isDrag) {
            if (!_copying) {
                _copying = true
                said("Copying…", false)
            }
            return
        }
        _bitmapFile = state === "ready" ? String(t.url || "") : ""
        _renderPath = ""
        _prepare(serial)
    }

    function _prepare(serial) {
        if (!_here(serial))
            return
        _ticket = Exports.prepare(_job)
    }

    function _prepared(payload) {
        const p = Object.assign({}, payload, {bitmapFile: _bitmapFile})
        _eager = p.eager === true
        if (_isDrag) {
            p.dragImageFile = _dragImage
            _take(() => Clipboard.drag(p))
        } else {
            _take(() => Clipboard.copy(p))
        }
    }

    property Connections _thumbs: Connections {
        target: Thumbs
        function onChanged(path) {
            if (root._busy && root._renderPath !== "" && path === root._renderPath)
                root._render(root._serial)
        }
    }

    property Connections _exports: Connections {
        target: Exports
        function onPrepared(ticket, payload) {
            if (ticket !== root._ticket || !root._here(root._serial))
                return
            root._ticket = 0
            root._prepared(payload)
        }
        function onFailed(ticket, words) {
            if (ticket !== root._ticket || !root._here(root._serial))
                return
            root._end(words !== "" ? words : "The copy didn't work.", true)
        }
    }

    property Connections _clipboard: Connections {
        target: Clipboard
        function onCopied(ok) {
            if (root._isDrag || Clipboard.serial !== root._placed || !root._here(root._serial))
                return
            root._end(ok ? "Copied." : "The copy didn't work.", !ok)
        }
        function onDragEnded(action) {
            if (!root._isDrag || Clipboard.serial !== root._placed || !root._here(root._serial))
                return
            if (action < 0) {
                root._end("The copy didn't work.", true)
                return
            }
            const notStarted = action === 0 && Clipboard.lastDragActions() === 0
            root._end(notStarted && root._eager ? "The file is ready. Drag it again." : "", false)
        }
        function onSerialChanged() {
            // A Copy, a drag or a Copy reference began after this one, here or in the other panel.
            if (root._busy && !root._inCall && Clipboard.serial !== root._placed)
                root._replaced()
        }
    }

    property Connections _core: Connections {
        target: root.core
        ignoreUnknownSignals: true
        function onWorkspaceChanged() {
            if (!root._here(root._serial))
                root._drop()
        }
        function onConnectionChanged() {
            if (!root._here(root._serial))
                root._drop()
        }
    }
}
