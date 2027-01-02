// What the Generate panel says of its last request (RunStatus): what happened to it and what to do
// next, in plain words, decided from values alone.
.pragma library
.import "../../core/ErrorWords.js" as ErrorWords
.import "../jobs/PausedText.js" as PausedText

// [title, hint] for the request `s`:
//   core, connected    the core, for its words, and whether it is there
//   sending, cancelSent   it is on its way, and Cancel was pressed meanwhile
//   jobId, job, over   its job, "" and null for none, and whether that is over
//   lost               why the core has no job to show, or null
//   cancelling         a Cancel is out
//   count, named       how many pictures were asked for, 0 when that isn't known, and how many of
//                      them progress has named
//   quiet, slow        ComfyUI said nothing for a while; the job takes longer than its kind does
//   firstCheck         the model's files are checked before its first picture
//   retryable          the job can be sent again
// A job of the kind `image.finish` makes a finished picture from a draft: it has words of its own.
function words(s) {
    if (s.sending)
        return s.cancelSent ? ["Cancelling your request.", ""] : ["Sending your request.", ""]
    if (s.jobId === "")
        return ["", ""]
    if (s.lost)
        return s.lost.code === "job.unknown"
               ? ["This request isn't known any more.",
                  "If it made pictures, they are in the Asset browser. You can send a new request at any time."]
               : ["Your last request can't be read: " + shown(s, s.lost.message, 300), "You can send a new request at any time."]
    // `over` still tells of the last request for a moment when a new one takes its place.
    if (s.job && s.over)
        return ended(s)
    if (!s.connected)
        return ["LILITH's core is away.",
                "Your request goes on if it can, and it shows here again as soon as the core is back."]
    if (s.cancelling || (s.job && s.job.substatus === "cancelling"))
        return ["Stopping.", finishes(s) ? "The draft is kept." : "Pictures that are already finished are kept."]
    if (!s.job)
        return ["Looking for your last request.", ""]
    return s.job.status === "queued" ? waiting(s) : running(s)
}

function finishes(s) {
    return !!s.job && s.job.kind === "image.finish"
}

function shown(s, text, max) {
    return s.core ? s.core.shownText(String(text || ""), max) : ""
}

function waiting(s) {
    const j = s.job
    const reasons = j.pause_reasons || []
    if (j.substatus === "queue_paused" || reasons.length > 0) {
        const alone = reasons.length === 1 && reasons[0] === "fullscreen"
        return [reasons.indexOf("restart") >= 0 ? "Held after a restart." : PausedText.label(reasons, s.core) + ".",
                alone ? "It goes on by itself when no program fills the screen any more."
                      : "Resume the queue in the Jobs panel, and your " + (finishes(s) ? "picture is finished." : "pictures are drawn.")]
    }
    if (j.substatus === "waiting_for_vram")
        return ["Waiting for free memory on the graphics card.",
                "It starts by itself. Closing other programs that use the graphics card helps."]
    if (j.waiting_for_earlier_prompt || j.substatus === "queued_in_engine")
        return ["Waiting for its turn in ComfyUI.", "It starts by itself."]
    if (j.substatus === "submitting")
        return starting(s)
    return ["Waiting behind other work.", "It starts by itself. The Jobs panel shows what comes before it."]
}

function starting(s) {
    return s.firstCheck
           ? ["Checking the model's files.",
              "This is done once, before " + (finishes(s) ? "it finishes its first picture" : "the first picture with this model")
              + ". It can take a few minutes."]
           : [finishes(s) ? "Getting ready to finish the picture." : "Getting ready to draw.",
              "ComfyUI, the program that draws the pictures, may have to start first. That can take a minute."]
}

function running(s) {
    const j = s.job
    const retry = /^retrying_(\d+)_of_(\d+)$/.exec(j.substatus || "")
    if (retry)
        return ["Something went wrong, so it is tried again (" + retry[1] + " of " + retry[2] + ").",
                "You don't have to do anything."]
    if (j.substatus === "ingesting")
        return [finishes(s) ? "Saving the picture." : "Saving the pictures.", ""]
    if (j.substatus === "interrupted_unknown")
        return ["Nobody can tell whether this request was finished.",
                "Press Cancel to clear it, and look for its pictures in the Asset browser."]
    if (j.status !== "running" || j.substatus !== "executing")
        return ["This request is “" + shown(s, j.substatus || j.status, 60) + "”, which this version doesn't know.",
                "The Jobs panel shows more about it."]
    const hint = s.quiet ? "ComfyUI hasn't said anything for a while. It may still be working: you can wait, or press Cancel."
               : s.slow ? "This is taking longer than usual." : ""
    if (s.named > 0 && finishes(s))
        return ["Finishing the picture.", hint]
    if (s.named > 0 && s.count > 0)
        return ["Picture " + Math.min(s.named, s.count) + " of " + s.count, hint]
    if (s.named === 0 && s.firstCheck && !j.phase && !j.progress)
        return starting(s)
    if (s.named === 0 && j.phase === "loading_models")
        return ["Loading the model.", hint || "The first request after a start takes the longest."]
    return [finishes(s) ? "Finishing the picture." : "Drawing", hint]
}

function pictureCount(n) {
    return n === 1 ? "1 picture" : n + " pictures"
}

// How a finish ended. Its draft stays as it was, whatever happened.
function finishEnded(s) {
    const j = s.job
    if (j.status === "cancelled")
        return ["Cancelled. The picture wasn't finished.", "The draft is still in Review."]
    if (j.status === "succeeded")
        return ["Done: the picture is finished.",
                j.result ? "Open it in Review. It is a round of its own, beside its draft." : "It is in the Asset browser."]
    const f = failure(s)
    if (!s.retryable)
        return ["It failed, so the picture wasn't finished.", f.said.trim()]
    if (j.substatus === "interrupted")
        return [(f.comfy ? "ComfyUI" : "LILITH") + " stopped before the picture was finished.", f.said + "Press Retry to try again."]
    if (f.comfy)
        return ["ComfyUI can't be used right now, so the picture wasn't finished.", f.said + f.comfyNext]
    if (f.code === "model.missing")
        return ["A file of the model is missing, so the picture wasn't finished.", f.said + "Press Retry when it is there."]
    return ["It failed, so the picture wasn't finished.", f.said + f.fix + "Press Retry to try again."]
}

// The parts of a failed job's hint: {code, said, fix, comfy, comfyNext}, `said` and `fix` ready to be
// followed by a sentence.
function failure(s) {
    const e = s.job.error || {}
    const message = ErrorWords.words(e.message, (text, max) => shown(s, text, max))
    return {
        code: e.code, said: message === "" ? "" : message + (message.indexOf("\n") >= 0 ? "\n" : " "),
        fix: e.fix && e.fix.user_hint ? shown(s, e.fix.user_hint, 300) + " " : "",
        comfy: e.code === "comfyui.unreachable" || e.code === "engine.exited",
        comfyNext: "Then press Retry: LILITH starts ComfyUI itself when it isn't running."
    }
}

function ended(s) {
    if (finishes(s))
        return finishEnded(s)
    const j = s.job
    if (j.status === "cancelled")
        return ["Cancelled. No picture was made.", "Press Generate to start again."]
    if (j.status === "succeeded") {
        const r = j.result ? j.result.structured : null
        if (!r)
            return ["Done.", "The pictures are in the Asset browser."]
        if (!r.stopped)
            return ["Done: " + pictureCount(r.made) + ".", r.made === 1 ? "Open it in Review to look at it closely."
                                                                    : "Open them in Review to choose the ones you like."]
        const e = r.stopped.error
        return ["Stopped early: " + r.made + " of " + pictureCount(r.requested) + (r.made === 1 ? " is" : " are") + " finished.",
                (r.stopped.why === "cancelled" ? "You cancelled the rest."
                 : "Then it failed" + (e && e.message ? ": " + shown(s, e.message, 300) : "."))
                + " What is finished is kept: open it in Review."]
    }
    const f = failure(s)
    // Not "made": they may have been, and only couldn't be added.
    if (!s.retryable)
        return ["It failed, so no picture was added.", f.said + "Press Generate to send a new request."]
    if (j.substatus === "interrupted")
        return [(f.comfy ? "ComfyUI" : "LILITH") + " stopped before the pictures were finished.",
                f.said + "Press Retry to draw them again."]
    if (f.comfy)
        return ["ComfyUI can't be used right now, so no picture was made.", f.said + f.comfyNext]
    if (f.code === "model.missing")
        return ["A file of the model is missing, so no picture was made.", f.said + "Press Retry when it is there."]
    return ["It failed, so no picture was added.", f.said + f.fix + "Press Retry to try again."]
}
