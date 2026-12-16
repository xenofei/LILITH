// Point and note's states in words and colours, and the owner's moves (plan 4e, Task 9; QA-092,
// QA-096; Appendix K, "States" and "Who makes each move"). The note box, the Point and note panel
// and the note markers share it, so a state reads and looks the same in all three.
//
// The colours are the theme's own (`accent`, `warning`, `ok`, `danger`, `textMuted`), by what the
// state asks of the owner: work under way, the owner's turn or a wait, done, stopped, a draft.
//
// `offers(action, size, state)` mirrors lil-notes' APP_MOVES (crates/lil-notes/src/note.rs): a
// button whose move the app may not make in the note's state is hidden. The bridge checks every
// move again and refuses any other, so a stale list never makes one.
.pragma library

const words = {
    draft: "Draft", queued: "Queued", running: "Running", waiting_quota: "Waiting for the plan limit",
    proposed: "Proposed", approved: "Approved", landed: "Landed", rejected: "Rejected",
    escalated: "Made big", interrupted: "Interrupted", failed: "Failed", refused: "Refused",
    taken: "Taken", waiting_owner: "Waiting for you", building: "Building", in_review: "In review"
}

const tones = {
    draft: "textMuted",
    queued: "accent", running: "accent", taken: "accent", building: "accent", in_review: "accent",
    waiting_quota: "warning", proposed: "warning", waiting_owner: "warning", interrupted: "warning",
    escalated: "warning",
    approved: "ok", landed: "ok",
    failed: "danger", refused: "danger", rejected: "danger"
}

// The state's words; an unknown state by its id, `_` read as a space.
function word(state) {
    return Object.prototype.hasOwnProperty.call(words, state) ? words[state] : String(state).replace(/_/g, " ")
}

// The state's colour from `theme` (the Theme singleton).
function colour(state, theme) {
    return theme[Object.prototype.hasOwnProperty.call(tones, state) ? tones[state] : "textMuted"]
}

// lil-notes' APP_MOVES, row by row: [size now, from, to].
const appMoves = [
    ["small", ["draft"], ["queued"]],                                         // "Send"
    ["big", ["draft"], ["queued"]],                                           // "Send"
    ["small", ["proposed"], ["approved", "rejected"]],                        // "Approve", "Reject"
    ["small", ["proposed", "failed", "interrupted"], ["queued"]],             // "Reply"
    ["small", ["refused"], ["queued"]],                       // "Resend with pictures masked", "Reply"
    ["small", ["proposed", "failed", "refused", "interrupted"], ["escalated"]] // "Make it big"
]

function appMayMove(size, from, to) {
    return appMoves.some(m => m[0] === size && m[1].indexOf(from) >= 0 && m[2].indexOf(to) >= 0)
}

// Whether a note whose size now is `size`, in `state`, offers the owner's `action`: "send",
// "approve", "reject", "makeBig", "resendMasked", "reply" (any sent note: a reply that moves
// nothing is only kept beside it), "tryBuild" (a proposed small note, P4e-R10) or "runChecks"
// (a proposed small note, once its change is read: P4e-R13; it moves nothing).
function offers(action, size, state) {
    switch (action) {
    case "send": return state === "draft" && appMayMove(size, state, "queued")
    case "approve": return appMayMove(size, state, "approved")
    case "reject": return appMayMove(size, state, "rejected")
    case "makeBig": return appMayMove(size, state, "escalated")
    case "resendMasked": return state === "refused" && appMayMove(size, state, "queued")
    case "reply": return state !== "draft"
    case "tryBuild": return state === "proposed" && size === "small"
    case "runChecks": return state === "proposed" && size === "small"
    }
    return false
}

// Whether the shell reads and writes notes, with its bridge's folder `notesDir` ("" for the
// channel's own) and `core`: always in a real app, whatever its channel; with the tests' FakeCore
// (`needsNotesDir`) only once the test has set a folder of its own.
function notesLive(notesDir, core) {
    return notesDir !== "" || !(core && core.needsNotesDir)
}

// A label path as shown (Appendix K, "Labels").
function label(path) {
    return (path || []).join(" › ")
}

// Whether the pointed part `pick` (note.json's) lies in the window whose own QML file is
// `windowFile` (repo-relative): the outermost declaration of its chain is that file's. A part of
// another window (a floating dock window, whose outermost item is KDDockWidgets') is not.
function inWindow(pick, windowFile) {
    const chain = pick && pick.chain ? pick.chain : []
    return chain.length > 0 && chain[chain.length - 1].file === windowFile
}

// Where the pointed part `pick` is, for the note box's header: "" in the window whose own QML
// file is `windowFile`; "In the confirmation window"; "In a floating window: <panel>" for a part
// of a panel (`panels`, Panels.js's `all`) in a floating dock window; else "In another window".
function windowLabel(pick, windowFile, panels) {
    if (inWindow(pick, windowFile))
        return ""
    const chain = pick && pick.chain ? pick.chain : []
    if (chain.some(c => /(^|\/)ConfirmWindow\.qml$/.test(c.file)))
        return "In the confirmation window"
    for (let i = chain.length - 1; i >= 0; --i) {
        const panel = (panels || []).find(p => chain[i].file === "apps/lil-ui-kit/qml/" + p.source.replace(/^\.\.\//, ""))
        if (panel)
            return "In a floating window: " + panel.title
    }
    return "In another window"
}

// How far the window's width or height may be from the note's and still be its layout, in
// logical pixels: rounding, a frame's jitter, a nudge of an edge.
const layoutSlack = 8

// Whether a note made with context `context` (note.json's) was made in the current layout
// `layout` ({visiblePanels, window: {w, h, scale}}): the same panels open, the same scale, and
// the window's width and height each within `layoutSlack`.
function sameLayout(context, layout) {
    if (!layout || !layout.window || !context || !context.window)
        return false
    const a = context.visible_panels, b = layout.visiblePanels
    return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((v, i) => v === b[i])
           && context.window.scale === layout.window.scale
           && Math.abs(context.window.w - layout.window.w) <= layoutSlack
           && Math.abs(context.window.h - layout.window.h) <= layoutSlack
}

// Whether the logical rect `rect` lies whole inside a window of `window` ({w, h}).
function fitsIn(rect, window) {
    return rect.x >= 0 && rect.y >= 0 && rect.x + rect.width <= window.w && rect.y + rect.height <= window.h
}

// `pick`'s rect in logical pixels of its window, the note made at device pixel ratio `scale`.
function logicalRect(pick, scale) {
    const s = scale > 0 ? scale : 1
    return {x: pick.rect.x / s, y: pick.rect.y / s, width: pick.rect.width / s, height: pick.rect.height / s}
}
