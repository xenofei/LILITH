// Review's "Finish this one" (plan FP; Appendix H "Picture tools"): `image.finish` on the current
// take, whatever is picked. It is there for a draft of `image.generate` whose model has a finish, and
// for nothing else; off, its tip says why (FinishState.js).
//
//   take       the current take ({run_id, round, take, file, source, pass, profile}), or null
//   assetKey   the ref of its asset, without a version; "" for none
//   active     the panel is on the screen
//   said(line) what came of a press, for the panel's message line: the core's words, whole
//
// `image.profiles` is read when an asset with such a draft comes up, after a `model.missing` and when
// somebody asks why the button is off, since nothing tells of a file put into its folder; not for each
// take and not while the panel is hidden.
//
// A take is "Finishing…" from the press until its job is over, also while another take or another
// asset is shown: `_out` holds each by its ref, for as long as the panel is open. Several can be out
// at once; the core lets them wait. The finished picture comes as a new round with the asset's next
// read, so nothing is said of it.
import QtQuick
import Lilith.UiKit
import "../../core/BatchWords.js" as BatchWords
import "../../core/ErrorWords.js" as ErrorWords
import "../../core/FinishState.js" as FinishState

ReasonButton {
    id: root

    property var take: null
    property string assetKey
    property bool active: false

    readonly property alias profilesRead: profilesRead
    readonly property bool draft: !!take && take.source === "image.generate" && take.pass === "draft"
    readonly property string ref: draft && assetKey !== "" ? assetKey + "@candidate/" + take.run_id + "/" + take.file : ""
    readonly property bool finishing: ref in _out
    readonly property var _state: FinishState.of(profilesRead.result ? profilesRead.result.profiles || [] : null,
                                                 draft ? take.profile : "")

    signal said(string line)
    signal confirmed(var pending)

    // The takes being finished: ref -> true.
    property var _out: ({})
    // The asset has a draft: said once one of its drafts is current, until another asset is shown.
    property bool _wanted: false

    visible: ref !== "" && _state.shown
    on: _state.on && !finishing
    why: finishing ? "" : _shown(_state.why, 600)
    text: finishing ? "Finishing…" : "Finish this one"
    name: text + (take ? ": round " + take.round + ", take " + take.take : "")
    onClicked: finish()
    onAskedWhy: profilesRead.request()

    onAssetKeyChanged: _wanted = false
    onRefChanged: if (ref !== "") _wanted = true

    ToolRead {
        id: profilesRead
        core: root.core
        tool: "image.profiles"
        args: ({project: root.assetKey.split("/")[3] || ""})
        active: root.active && root._wanted
        retryWhenWindowEnds: true
    }

    function _shown(text, max) {
        return core ? core.shownText(String(text || ""), max) : ""
    }

    function _hold(ref, on) {
        const out = Object.assign({}, _out)
        if (on)
            out[ref] = true
        else
            delete out[ref]
        _out = out
    }

    function finish() {
        if (ref === "" || !on)
            return
        const at = {ref: ref, asset: assetKey, round: take.round, take: take.take}
        _hold(at.ref, true)
        said("")
        CoreCall.call(core, "image.finish", {ref: at.ref}, {
            owner: root,
            ok: r => root._follow(at, String((r.structured || {}).job_id || "")),
            error: e => root._refused(at, e),
            pending: p => root.confirmed(p)
        })
    }

    function _follow(at, jobId) {
        let subscription = null
        let over = false
        const end = () => {
            over = true
            _hold(at.ref, false)
            if (subscription)
                subscription.unsubscribe()
        }
        subscription = CoreCall.subscribe(core, "job:" + jobId, root, (kind, seq, data) => {
            const job = over || !data ? null : kind === "snapshot" ? data : data.kind === "status" ? data.job : null
            if (!job)
                return
            if (job.error && !job.status) {
                end()
                _say(_name(at, false) + ": nobody can tell what became of it. If it was finished, it is a round of its own.")
            } else if (job.status === "cancelled") {
                end()
            } else if (job.status === "failed") {
                end()
                _refused(at, job.error || {})
            } else if (job.status === "succeeded") {
                end()
                const result = job.result ? job.result.structured || {} : {}
                const warnings = (result.warnings || []).map(w => _shown(w, 300))
                if (warnings.length > 0)
                    _say(warnings.join(" "))
            }
        })
        if (over)
            subscription.unsubscribe()
    }

    // The call was refused, or its job failed.
    function _refused(at, error) {
        _hold(at.ref, false)
        const sent = BatchWords.outcome(error, _shown)
        if (sent.kind === "unknown")
            _say("The connection was lost before an answer came: " + _name(at, true)
                 + " may be on its way. Look in the Jobs panel before you press again.")
        else
            _say(_name(at, false) + " wasn't finished: "
                 + (sent.kind === "unsent" ? sent.why + "." : ErrorWords.words(error.message || error.code, _shown)))
        if (error.code === "model.missing")
            profilesRead.request()
    }

    // "Round 2, take 3", with its asset when another one is shown by now.
    function _name(at, within) {
        const take = "ound " + at.round + ", take " + at.take
        return at.asset !== assetKey ? _shown(at.asset.split("/").pop(), 80) + ", r" + take : (within ? "r" : "R") + take
    }

    function _say(line) {
        said(line)
        Accessible.announce(line)
    }
}
