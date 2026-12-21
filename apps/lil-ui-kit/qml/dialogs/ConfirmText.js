// The words of a confirmation (APP-046, APP-115), for the confirm dialog, the cap prompt, the
// Confirmations panel and the confirm window. Everything from outside goes through `shown`
// (ConfirmInput.shownLine, which marks every invisible character, then shown_text's limit). The
// arguments themselves are lil_qt::confirm_text's, from the JSON as the core sent it: `view.shown`.
.pragma library

// Whether one of the suite's own apps asked (`ui:<app>`): your own click, not an agent's request.
// No field says whether you started the action there, and none is needed: an app asks only for
// an action you started in it (CORE-109), and a model's tool calls never run under an app's
// `ui:*` session, only under a core-built agent session (AI-215). So an app's request reads as
// yours.
function isOwn(callerKind) {
    return String(callerKind).startsWith("ui:")
}

// The app that asked, by its name: "LILITH Image" for `ui:image`.
function appName(callerKind, shown) {
    const name = shown(String(callerKind).slice(3), 60)
    return "LILITH " + name.charAt(0).toUpperCase() + name.slice(1)
}

function who(callerKind, shown) {
    const kind = String(callerKind)
    if (isOwn(kind))
        return appName(kind, shown)
    switch (kind) {
    case "mcp": return "Claude Code"
    case "assistant": return "The assistant"
    case "cli": return "The command line (lil)"
    default: return shown(kind, 60)
    }
}

// Every tool an app of the suite can ask you about, in words (CORE-109: the trash of an asset or
// an orphan, and Diagnostics' fixes that ask first). lil-core's tests check that every tool that
// asks for your own clicks has a name here.
const actionNames = {
    "diagnostics.fix": "a Diagnostics fix",
    "asset.trash": "an asset moved to the trash",
    "orphan.trash": "an orphan moved to the trash"
}

// A tool's name in words, or "" for a tool without one.
function plainAction(tool) {
    const t = String(tool)
    return Object.prototype.hasOwnProperty.call(actionNames, t) ? actionNames[t] : ""
}

// What an app of the suite asks you to run, in words; a tool without a name is "another action in
// <app>", its exact name left to the card's details.
function actionName(tool, callerKind, shown) {
    const name = plainAction(tool)
    return name !== "" ? name : "another action in " + appName(callerKind, shown)
}

function coversCap(view) {
    return !!view && (view.covers || []).indexOf("cap") >= 0
}

function coversConfirm(view) {
    return !!view && (view.covers || []).indexOf("confirm") >= 0
}

// What the dialog shows of this confirmation, as one string: when it changes, the gate re-arms.
function fingerprint(view) {
    if (!view)
        return ""
    return [view.id, view.tool, view.caller_kind, view.project || "", JSON.stringify(view.covers),
            JSON.stringify(view.cap || null), view.shown ? view.shown.digest : "unread"].join("|")
}

// `text` laid out left to right, line by line: right-to-left letters in a value can't then reorder
// what is around them across the line's start. A first strong mark, which isn't drawn.
function ltr(text) {
    return "‎" + String(text).replace(/\n/g, "\n‎")
}

// A name from outside set apart from the words around it (a first strong isolate): right-to-left
// letters in it lay out only the name, never the words or the countdown beside it.
function isolate(text) {
    return "⁨" + text + "⁩"
}

// What an accessible name says of `text`: without the layout marks this file adds (ltr's first
// strong mark and the isolates), which a reader has no use for. Every such character that came
// from outside is already a visible marker (ConfirmInput.shownLine), so nothing sent is lost.
function spoken(text) {
    return String(text).replace(/[‎⁨⁩\uFEFF\u200B]/g, "")
}

// Where the paths in prose (a Diagnostics fix's `will`) may break. A path (a word with a `\` or a
// `/`) that `fits(word)` on a line is kept whole: a zero-width no-break space after its drive
// ("D:") and after each separator, so it moves to the next line as one. A longer one breaks only
// at its separators: never after its drive, and after each `\` (a zero-width space) or `/`. Both
// marks are in the bundled Inter: a mark it lacks (U+2060) would draw from a fallback font and
// make every line taller. Layout marks only: `spoken` drops them, and every such character that
// came from outside is already a visible marker (ConfirmInput.shownLine).
function pathBreaks(text, fits) {
    return String(text).replace(/\S*[\\\/]\S*/g, word => {
        const held = word.replace(/^([^A-Za-z0-9]*[A-Za-z]:)(?=[\\\/])/, "$1\uFEFF")
        return fits(word) ? held.replace(/([\\\/])(?=\S)/g, "$1\uFEFF")
                          : held.replace(/\\(?=\S)/g, "\\\u200B")
    })
}

// "14:02" in local time, from an RFC 3339 time.
function clock(iso) {
    return Qt.formatTime(new Date(iso), "HH:mm")
}

// What has become of it, once it isn't pending. `fromToast`: the core took a notification's Deny
// for it. A row too large to list (`row_cut`, ARCH-025) holds only its state, so only that is said.
function outcome(view, fromToast) {
    if (view.row_cut && view.state !== "pending")
        return "It is " + view.state + "."
    switch (view.state) {
    case "approved":
    case "denied":
        if (view.state === "denied" && fromToast)
            return "Denied from the notification"
        return (view.confirmed_via === "claude_code" ? "Answered in Claude Code" : "Answered in the app")
               + (view.answered ? " at " + clock(view.answered) : "") + ": " + view.state
    case "expired":
        return "This confirmation expired at " + clock(view.expires_at) + ", unanswered."
    case "cancelled":
        return "This confirmation was cancelled: what asked for it has gone."
    default:
        return ""
    }
}

// The time left as "12:04", or "" once it has run out.
function timeLeft(expiresAt, nowMs) {
    const left = Math.ceil((new Date(expiresAt).getTime() - nowMs) / 1000)
    if (left <= 0)
        return ""
    const seconds = left % 60
    return Math.floor(left / 60) + ":" + (seconds < 10 ? "0" : "") + seconds
}

// A refused or failed answer in plain words, never the code.
function errorWords(error, shown) {
    switch (error ? error.code : "") {
    case "confirm.expired": return "This confirmation has ended (it expired or was cancelled), so that answer didn't count."
    case "confirm.already_answered": return "This confirmation was answered somewhere else first."
    case "confirm.unknown": return "LILITH doesn't know this confirmation any more."
    default: return error && error.message ? shown(String(error.message), 300) : "That answer didn't reach the core."
    }
}
