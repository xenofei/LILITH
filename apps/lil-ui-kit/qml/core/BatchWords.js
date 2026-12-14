// One way to word a batch that wasn't sent or may not have been applied (branch audit L-2), in the
// browser, Review, the Inspector and the Inbox: "N <noun> weren't <verb>: <reason>." and, when the
// outcome isn't known, "N <noun> may not have been <verb>: <reason>.", each with the singular for
// one. The reason comes from here, chosen by what is known: the panel's own drop (the workspace
// changed, or the core isn't connected), or a `core.unreachable` answer's `data.reason`
// (crates/lil-qt/src/requests.rs, client_error), never its message. An answer without that data
// may not have been applied, and the reason is the bridge's message.
.pragma library

const reasons = {
    workspace_changed: "the workspace changed, so nothing was sent",
    not_connected: "the core isn't connected, so nothing was sent",
    closed: "the connection closed while it was under way; it may have run"
}

// The reason in words: `kind` is "workspace_changed", "not_connected" or "closed".
function reason(kind) {
    return reasons[kind]
}

// What a failed call's `error` says of it: {kind: "unsent", why} when its `data.reason` says nothing
// was sent; {kind: "unknown", why} when the connection closed while it was out, or when it is a
// `core.unreachable` without a reason (then `why` is its message, as `shown` shows it); {kind:
// "failed", why: ""} for any other error (the core answered it).
function outcome(error, shown) {
    if (!error || error.code !== "core.unreachable")
        return {kind: "failed", why: ""}
    const r = error.data && typeof error.data === "object" ? error.data.reason : undefined
    if (r === "workspace_changed" || r === "not_connected")
        return {kind: "unsent", why: reasons[r]}
    if (r === "closed")
        return {kind: "unknown", why: reasons.closed}
    return {kind: "unknown", why: shown(String(error.message || "the core couldn't be reached"), 200).replace(/\.$/, "")}
}

// "N <noun> weren't <verb>: <why>." (`nouns`: [one, many]); "" for none.
function notDone(n, nouns, verb, why) {
    if (!(n > 0))
        return ""
    return (n === 1 ? "1 " + nouns[0] + " wasn't " : n + " " + nouns[1] + " weren't ") + verb + ": " + why + "."
}

// "N <noun> may not have been <verb>: <why>."; "" for none.
function mayNot(n, nouns, verb, why) {
    if (!(n > 0))
        return ""
    return (n === 1 ? "1 " + nouns[0] : n + " " + nouns[1]) + " may not have been " + verb + ": " + why + "."
}

// The sentences given, those that aren't "", in one line.
function join(sentences) {
    return sentences.filter(s => s !== "").join(" ")
}
