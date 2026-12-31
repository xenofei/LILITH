// The Generate panel's last request (plan FP; Appendix H "Picture jobs"): what happened to it and
// what to do next, in plain words, with ComfyUI's preview while it draws, Cancel from the click on,
// and at the end Retry or "Open in Review". The panel sends the request; this follows its job.
//
//   sending               a request is on its way; it goes back to false when none was taken
//   answered(id, count)   the request became the job `id`: it is followed, and cancelled when Cancel
//                         was pressed meanwhile
//   follow(id, count)     the job shown from now on; `count` is how many pictures were asked for, 0
//                         when that isn't known. The one before, when it isn't over, is counted in
//                         `earlier` until it ends
//
// It follows `job:<id>`, whose snapshot comes when it is subscribed and after each reconnect, so a
// core that goes and comes back, or a job that went on while the panel was closed, needs nothing
// here. A job the core doesn't know any more is said so and holds nothing up.
//
// "Picture 2 of 4" counts the different pictures that the job's progress has named (the hundreds of
// the node's id: Call.pictureOf). A panel opened in the middle doesn't know how many were asked for,
// and ComfyUI may serve pictures without any progress: then it says "Drawing". An attempt that
// starts over counts from the start.
import QtQuick
import Lilith.UiKit
import "../jobs/PausedText.js" as PausedText
import "generateCall.js" as Call

Column {
    id: root

    required property var core
    property bool sending: false
    // The model's files are checked before its first picture (`unchecked`).
    property bool firstCheck: false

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
    readonly property alias slowLine: slowLine
    readonly property alias preview: preview
    readonly property string title: priv.words[0]
    readonly property string hint: priv.words[1]
    readonly property bool shown: sending || jobId !== ""

    // The last answer to `sending` was long in coming, and "Stop waiting" was chosen.
    signal waitStopped()
    // The job was sent again as `job`, a JobSummary.
    signal retried(var job)
    signal openAsked()
    // A button that had the keyboard is gone.
    signal focusFreed()

    function follow(id, count) {
        const before = priv.jobId
        if (before !== "" && before !== id && !settled)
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
        if (priv.subscription)
            priv.subscription.unsubscribe()
        priv.subscription = id !== "" ? CoreCall.subscribe(core, "job:" + id, root, (kind, seq, data) => priv.event(kind, data)) : null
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
        priv.retrying = true
        priv.problem = ""
        CoreCall.call(core, "job.retry", {job_id: id}, {
            owner: root,
            ok: r => {
                priv.retrying = false
                if (id !== root.jobId || !r.structured || !r.structured.job)
                    return
                root.follow(r.structured.job.job_id, priv.count)
                root.retried(r.structured.job)
            },
            error: e => {
                priv.retrying = false
                if (id !== root.jobId)
                    return
                if (e.code === "job.unknown")
                    priv.lost = e
                else
                    priv.problem = "It wasn't sent again: " + priv.shown(e.message, 300)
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
        // Why the last Cancel or Retry didn't go through.
        property string problem
        // The earlier jobs that aren't over: [{id, subscription}].
        property var earlier: []

        function shown(text, max) {
            return root.core ? root.core.shownText(String(text || ""), max) : ""
        }

        // An error's words before what to do next, cut at about 400 characters. The last of several
        // lines stays whole, on a line of its own: it names the folder that pictures are kept in when
        // they were made and couldn't be added.
        function errorWords(text) {
            const lines = String(text || "").trim().split(/\r?\n/)
            const last = shown(lines.pop(), 400)
            if (lines.length === 0)
                return last !== "" ? last + " " : ""
            return shown(lines.join(" "), Math.max(100, 400 - last.length)) + "\n" + last + "\n"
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
        readonly property var words: {
            if (root.sending)
                return cancelSent ? ["Cancelling your request.", ""] : ["Sending your request.", ""]
            if (jobId === "")
                return ["", ""]
            if (lost)
                return lost.code === "job.unknown"
                       ? ["This request isn't known any more.",
                          "If it made pictures, they are in the Asset browser. You can send a new request at any time."]
                       : ["Your last request can't be read: " + shown(lost.message, 300), "You can send a new request at any time."]
            // `over` still tells of the last request for a moment when a new one takes its place.
            if (job && root.over)
                return ended(job)
            if (!root.connected)
                return ["LILITH's core is away.",
                        "Your request goes on if it can, and it shows here again as soon as the core is back."]
            if (cancelling || (job && job.substatus === "cancelling"))
                return ["Stopping.", "Pictures that are already finished are kept."]
            if (!job)
                return ["Looking for your last request.", ""]
            return job.status === "queued" ? waiting(job) : running(job)
        }

        function waiting(j) {
            const reasons = j.pause_reasons || []
            if (j.substatus === "queue_paused" || reasons.length > 0) {
                const alone = reasons.length === 1 && reasons[0] === "fullscreen"
                return [reasons.indexOf("restart") >= 0 ? "Held after a restart." : PausedText.label(reasons, root.core) + ".",
                        alone ? "It goes on by itself when no program fills the screen any more."
                              : "Resume the queue in the Jobs panel, and your pictures are drawn."]
            }
            if (j.substatus === "waiting_for_vram")
                return ["Waiting for free memory on the graphics card.",
                        "It starts by itself. Closing other programs that use the graphics card helps."]
            if (j.waiting_for_earlier_prompt || j.substatus === "queued_in_engine")
                return ["Waiting for its turn in ComfyUI.", "It starts by itself."]
            if (j.substatus === "submitting")
                return starting()
            return ["Waiting behind other work.", "It starts by itself. The Jobs panel shows what comes before it."]
        }

        function starting() {
            return root.firstCheck
                   ? ["Checking the model's files.",
                      "This is done once, before the first picture with this model. It can take a few minutes."]
                   : ["Getting ready to draw.",
                      "ComfyUI, the program that draws the pictures, may have to start first. That can take a minute."]
        }

        function running(j) {
            const retry = /^retrying_(\d+)_of_(\d+)$/.exec(j.substatus || "")
            if (retry)
                return ["Something went wrong, so it is tried again (" + retry[1] + " of " + retry[2] + ").",
                        "You don't have to do anything."]
            if (j.substatus === "ingesting")
                return ["Saving the pictures.", ""]
            if (j.substatus === "interrupted_unknown")
                return ["Nobody can tell whether this request was finished.",
                        "Press Cancel to clear it, and look for its pictures in the Asset browser."]
            if (j.status !== "running" || j.substatus !== "executing")
                return ["This request is “" + shown(j.substatus || j.status, 60) + "”, which this version doesn't know.",
                        "The Jobs panel shows more about it."]
            const hint = quiet ? "ComfyUI hasn't said anything for a while. It may still be working: you can wait, or press Cancel."
                       : slow ? "This is taking longer than usual." : ""
            if (pictures.length > 0 && count > 0)
                return ["Picture " + Math.min(pictures.length, count) + " of " + count, hint]
            if (pictures.length === 0 && root.firstCheck && !j.phase && !j.progress)
                return starting()
            if (pictures.length === 0 && j.phase === "loading_models")
                return ["Loading the model.", hint || "The first request after a start takes the longest."]
            return ["Drawing", hint]
        }

        function pictureCount(n) {
            return n === 1 ? "1 picture" : n + " pictures"
        }

        function ended(j) {
            if (j.status === "cancelled")
                return ["Cancelled. No picture was made.", "Press Generate to start again."]
            if (j.status === "succeeded") {
                const r = root.result
                if (!r)
                    return ["Done.", "The pictures are in the Asset browser."]
                if (!r.stopped)
                    return ["Done: " + pictureCount(r.made) + ".", "Open them in Review to choose the ones you like."]
                const e = r.stopped.error
                return ["Stopped early: " + r.made + " of " + pictureCount(r.requested) + (r.made === 1 ? " is" : " are") + " finished.",
                        (r.stopped.why === "cancelled" ? "You cancelled the rest."
                         : "Then it failed" + (e && e.message ? ": " + shown(e.message, 300) : "."))
                        + " What is finished is kept: open it in Review."]
            }
            const e = j.error || {}
            const said = errorWords(e.message)
            // Not "made": they may have been, and only couldn't be added.
            if (!retryable)
                return ["It failed, so no picture was added.", said + "Press Generate to send a new request."]
            const comfy = e.code === "comfyui.unreachable" || e.code === "engine.exited"
            if (j.substatus === "interrupted")
                return [(comfy ? "ComfyUI" : "LILITH") + " stopped before the pictures were finished.",
                        said + "Press Retry to draw them again."]
            if (comfy)
                return ["ComfyUI can't be used right now, so no picture was made.",
                        said + "Then press Retry: LILITH starts ComfyUI itself when it isn't running."]
            if (e.code === "model.missing")
                return ["A file of the model is missing, so no picture was made.",
                        said + "Put it in its folder, then press Retry."]
            return ["It failed, so no picture was added.",
                    said + (e.fix && e.fix.user_hint ? shown(e.fix.user_hint, 300) + " " : "") + "Press Retry to try again."]
        }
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
