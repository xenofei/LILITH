// The Generate panel's last request (plan FP; Appendix H "Picture jobs"): what happened to it and
// what to do next, in plain words (runWords.js), with ComfyUI's preview while it draws, Cancel from
// the click on, and at the end Retry, "Open in Review" or, for a request that made one picture,
// "Finish this one". The panel sends the request; this follows its job.
//
//   sending               a request is on its way; it goes back to false when none was taken
//   answered(id, count)   the request became the job `id`: it is followed, and cancelled when Cancel
//                         was pressed meanwhile
//   follow(id, count)     the job shown from now on; `count` is how many pictures were asked for, 0
//                         when that isn't known. The one before, when it isn't over, is counted in
//                         `earlier` until it ends
//   clear()               no job is shown any more, nor any earlier one counted
//
// It follows `job:<id>`, whose snapshot comes when it is subscribed and after each reconnect, so a
// core that goes and comes back, or a job that went on while the panel was closed, needs nothing
// here. A job the core doesn't know any more is said so and holds nothing up.
//
// "Picture 2 of 4" counts the different pictures that the job's progress has named (the hundreds of
// the node's id: Call.pictureOf). A panel opened in the middle doesn't know how many were asked for,
// and ComfyUI may serve pictures without any progress: then it says "Drawing". An attempt that
// starts over counts from the start.
//
// "Finish this one" sends `image.finish` for that picture, and its job is followed as any other. When
// the window went to another workspace before a Retry or a finish was answered, its job is only told
// (`cameLate`).
import QtQuick
import Lilith.UiKit
import "../../core/BatchWords.js" as BatchWords
import "../../core/ErrorWords.js" as ErrorWords
import "generateCall.js" as Call
import "runWords.js" as RunWords

Column {
    id: root

    required property var core
    // The id of the workspace the window is in: every job here is of that one.
    property string workspace
    property bool sending: false
    // The model's files are checked before its first picture (`unchecked`).
    property bool firstCheck: false
    // Whether a picture of the job's model can be finished (FinishState.js).
    property var finishState: ({shown: false, on: false, why: "", check: false})

    readonly property alias jobId: priv.jobId
    // The job as the core last gave it, or null.
    readonly property alias job: priv.job
    readonly property bool connected: !!core && core.connection === "ready"
    readonly property bool over: !!job && ["succeeded", "failed", "cancelled"].indexOf(job.status) >= 0
    // Nothing more is known of the job, or nothing more comes.
    readonly property bool settled: jobId === "" || priv.lost !== null || over
    readonly property var result: job && job.status === "succeeded" && job.result ? job.result.structured || null : null
    // How many earlier requests of this panel aren't over.
    readonly property int earlier: priv.earlier.length

    readonly property alias retryButton: retryButton
    readonly property alias openButton: openButton
    readonly property alias cancelButton: cancelButton
    readonly property alias finishButton: finishButton
    readonly property alias slowLine: slowLine
    readonly property alias preview: preview
    readonly property string title: priv.words[0]
    readonly property string hint: priv.words[1]
    readonly property bool shown: sending || jobId !== ""

    // The last answer to `sending` was long in coming, and "Stop waiting" was chosen.
    signal waitStopped()
    // The job was sent again as `job`, a JobSummary, which is followed next.
    signal retried(var job)
    // A call that was sent in `workspace` became the job `id` after the window left it.
    signal cameLate(string id, string workspace)
    signal openAsked()
    // Its picture is being finished: `answer` is `image.finish`'s {job_id, project, asset_id, profile},
    // whose job is followed next.
    signal finishing(var answer)
    // The reason why it can't be finished came up.
    signal finishAskedWhy()
    // `image.finish` was refused with `error`.
    signal finishRefused(var error)
    // A button that had the keyboard is gone.
    signal focusFreed()

    function follow(id, count) {
        const before = priv.jobId
        if (before !== "" && id !== "" && before !== id && !settled)
            priv.addEarlier(before)
        priv.dropEarlier(id)
        priv.jobId = id
        priv.count = count
        priv.job = null
        priv.lost = null
        priv.pictures = []
        priv.quiet = false
        priv.slow = false
        priv.problem = ""
        priv.cancelling = false
        priv.retrying = false
        priv.finishOut = false
        if (priv.subscription)
            priv.subscription.unsubscribe()
        priv.subscription = id !== "" ? CoreCall.subscribe(core, "job:" + id, root, (kind, seq, data) => priv.event(kind, data)) : null
    }

    function clear() {
        sending = false
        follow("", 0)
        for (const e of priv.earlier)
            priv.dropEarlier(e.id)
    }

    function answered(id, count) {
        const cancelled = priv.cancelSent
        sending = false
        follow(id, count)
        if (cancelled)
            cancel()
    }

    function cancel() {
        if (sending) {
            priv.cancelSent = true
            return
        }
        if (settled || priv.cancelling)
            return
        priv.cancelling = true
        priv.problem = ""
        const id = jobId
        CoreCall.call(core, "job.cancel", {job_id: id}, {
            owner: root,
            ok: r => {
                if (id !== root.jobId)
                    return
                priv.cancelling = false
                if (r.structured && r.structured.job)
                    priv.take(r.structured.job)
            },
            error: e => {
                if (id !== root.jobId)
                    return
                priv.cancelling = false
                if (e.code === "job.unknown")
                    priv.lost = e
                else
                    priv.problem = "It wasn't cancelled: " + priv.shown(e.message, 300)
            }
        })
    }

    function retry() {
        const id = jobId
        const from = workspace
        priv.retrying = true
        priv.problem = ""
        CoreCall.call(core, "job.retry", {job_id: id}, {
            owner: root,
            ok: r => {
                const next = r.structured ? r.structured.job : null
                if (next && from !== root.workspace)
                    root.cameLate(next.job_id, from)
                if (id !== root.jobId)
                    return
                priv.retrying = false
                if (!next)
                    return
                root.retried(next)
                root.follow(next.job_id, priv.count)
            },
            error: e => {
                if (id !== root.jobId)
                    return
                priv.retrying = false
                if (e.code === "job.unknown")
                    priv.lost = e
                else
                    priv.problem = "It wasn't sent again: " + priv.shown(e.message, 300)
            }
        })
    }

    function finish() {
        const id = jobId
        const from = workspace
        priv.finishOut = true
        priv.problem = ""
        CoreCall.call(core, "image.finish", {ref: String(result.ref)}, {
            owner: root,
            ok: r => {
                const answer = r.structured || {}
                if (from !== root.workspace) {
                    root.cameLate(String(answer.job_id), from)
                    return
                }
                // Another request took its place meanwhile.
                if (id !== root.jobId) {
                    priv.addEarlier(String(answer.job_id))
                    return
                }
                root.finishing(answer)
                root.follow(String(answer.job_id), 1)
            },
            error: e => {
                if (id === root.jobId) {
                    priv.finishOut = false
                    const sent = BatchWords.outcome(e, priv.shown)
                    priv.problem = sent.kind === "unknown"
                                   ? "The connection was lost before an answer came, so the picture may be on its way. "
                                     + "Look in the Jobs panel before you press again."
                                   : "It wasn't finished: "
                                     + (sent.kind === "unsent" ? sent.why + "." : ErrorWords.words(e.message, priv.shown))
                }
                root.finishRefused(e)
            }
        })
    }

    // The answer is slow in coming (CoreCall's `slow`).
    function answerIsSlow() {
        slowLine.shown = true
    }

    onSendingChanged: {
        slowLine.shown = false
        priv.cancelSent = false
        priv.problem = ""
    }

    QtObject {
        id: priv

        property string jobId
        property int count: 0
        property var job: null
        // Why the core has no job to show: its error, or null.
        property var lost: null
        property var subscription: null
        // The pictures that progress has named, each once.
        property var pictures: []
        // ComfyUI said nothing for a while; the job takes longer than its kind does.
        property bool quiet: false
        property bool slow: false
        property bool cancelSent: false
        property bool cancelling: false
        property bool retrying: false
        property bool finishOut: false
        // Why the last Cancel, Retry or "Finish this one" didn't go through.
        property string problem
        // The earlier jobs that aren't over: [{id, subscription}].
        property var earlier: []

        function shown(text, max) {
            return root.core ? root.core.shownText(String(text || ""), max) : ""
        }

        function event(kind, data) {
            if (!data)
                return
            if (kind === "snapshot") {
                if (data.error) {
                    lost = data.error
                } else {
                    lost = null
                    take(data)
                }
            } else if (kind === "event") {
                if (data.kind === "status" && data.job)
                    take(data.job)
                else if (data.kind === "progress")
                    named(data.node)
                else if (data.kind === "retrying")
                    pictures = []
                else if (data.kind === "watchdog")
                    slow = data.watchdog === "slow"
                else if (data.kind === "unresponsive")
                    quiet = data.on === true
            }
        }

        function take(next) {
            const before = job
            job = next
            if (!before || before.substatus !== next.substatus) {
                quiet = next.unresponsive === true
                slow = next.watchdog === "slow"
            }
            // It gave way to other work: its next attempt draws from the first picture.
            if (next.status === "queued")
                pictures = []
            else if (next.progress)
                named(next.progress.node)
        }

        function named(node) {
            quiet = false
            const n = Call.pictureOf(node)
            if (n > 0 && pictures.indexOf(n) < 0)
                pictures = pictures.concat([n])
        }

        function addEarlier(id) {
            const entry = {id: id, subscription: null}
            earlier = earlier.concat([entry])
            entry.subscription = CoreCall.subscribe(root.core, "job:" + id, root, (kind, seq, data) => {
                const j = !data ? null : kind === "snapshot" ? data : data.kind === "status" ? data.job : null
                if (j && (j.error && !j.status || ["succeeded", "failed", "cancelled"].indexOf(j.status) >= 0))
                    priv.dropEarlier(id)
            })
        }

        function dropEarlier(id) {
            const entry = earlier.find(e => e.id === id)
            if (!entry)
                return
            earlier = earlier.filter(e => e !== entry)
            if (entry.subscription)
                entry.subscription.unsubscribe()
        }

        // The pictures are being drawn, as far as anyone can tell.
        readonly property bool drawing: !!job && job.status === "running" && job.substatus === "executing"
        readonly property bool retryable: !!job && job.status === "failed" && !(job.error && job.error.retry === "never")

        // What happened, and what to do next: [title, hint].
        readonly property var words: RunWords.words({
            core: root.core, connected: root.connected, sending: root.sending, cancelSent: cancelSent, jobId: jobId,
            job: job, over: root.over, lost: lost, cancelling: cancelling, count: count, named: pictures.length,
            quiet: quiet, slow: slow, retryable: retryable,
            firstCheck: job && job.kind === "image.finish" ? root.finishState.check : root.firstCheck
        })
    }

    spacing: Theme.spacing / 2
    visible: shown
    // Said out loud when it changes, but for each picture's number.
    onTitleChanged: if (shown && title !== "" && !title.startsWith("Picture ")) Accessible.announce(title)

    LineText {
        objectName: "runTitle"
        tone: root.over && root.job.status === "failed" ? "warning" : ""
        text: root.title
    }

    LineText {
        objectName: "runHint"
        visible: text !== ""
        tone: "muted"
        text: root.hint
    }

    // What the core adds to a request that is done.
    Repeater {
        model: root.result ? root.result.warnings || [] : []

        LineText {
            required property var modelData
            objectName: "runWarning"
            tone: "warning"
            text: priv.shown(modelData, 300)
        }
    }

    // As a Jobs row's preview: shown from its first frame on, also while the next one loads.
    PreviewImage {
        id: preview
        property bool hadFrame: false
        onStatusChanged: if (status === Image.Ready) hadFrame = true
        onSourceChanged: if (String(source) === "") hadFrame = false
        visible: !root.sending && !root.settled && (status === Image.Ready || (hadFrame && status === Image.Loading))
        core: root.core
        jobId: root.jobId
        width: parent.width
        height: implicitWidth > 0 ? Math.min(320, width * implicitHeight / implicitWidth) : 0
        horizontalAlignment: Image.AlignLeft
        Accessible.role: Accessible.Graphic
        Accessible.name: "The picture that is being drawn"
    }

    LineText {
        objectName: "runProblem"
        visible: text !== ""
        tone: "warning"
        text: priv.problem
        onTextChanged: if (text !== "") Accessible.announce(text)
    }

    SlowWaitLine {
        id: slowLine
        kind: "stop"
        onChosen: root.waitStopped()
    }

    // What can be done with the request.
    Flow {
        width: parent.width
        spacing: Theme.spacing / 2

        LButton {
            id: cancelButton
            visible: root.sending || !root.settled
            requiresCore: true
            core: root.core
            enabled: !priv.cancelSent && !priv.cancelling && !(root.job && root.job.substatus === "cancelling")
            text: "Cancel"
            onClicked: root.cancel()
            onVisibleChanged: if (!visible && focus) root.focusFreed()
        }

        LButton {
            id: openButton
            visible: !root.sending && priv.lost === null && root.result !== null
            text: "Open in Review"
            onClicked: root.openAsked()
            onVisibleChanged: if (!visible && focus) root.focusFreed()
        }

        ReasonButton {
            id: finishButton
            visible: openButton.visible && !!root.job && root.job.kind === "image.generate" && !!root.result && root.result.made === 1
                     && root.finishState.shown
            core: root.core
            on: root.finishState.on && !priv.finishOut
            why: priv.finishOut ? "" : priv.shown(root.finishState.why, 600)
            text: priv.finishOut ? "Finishing…" : "Finish this one"
            onClicked: root.finish()
            onAskedWhy: root.finishAskedWhy()
            onKeyboardLost: root.focusFreed()
        }

        LButton {
            id: retryButton
            visible: !root.sending && priv.lost === null && priv.retryable
            requiresCore: true
            core: root.core
            enabled: !priv.retrying
            text: "Retry"
            onClicked: root.retry()
            onVisibleChanged: if (!visible && focus) root.focusFreed()
        }
    }

    LineText {
        objectName: "earlierRuns"
        visible: root.earlier > 0
        tone: "muted"
        text: root.earlier === 1 ? "An earlier request isn't finished yet. The Jobs panel shows it."
                                 : root.earlier + " earlier requests aren't finished yet. The Jobs panel shows them."
    }
}
