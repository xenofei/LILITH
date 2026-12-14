// A region note's words (APP-165; Appendix J "Notes in Review and the Inspector"), the same on its
// note pin, in the Inspector's Notes list and in Review's editor: its number, whose it is and who
// wrote it, and its length as the core counts it. "Copy open notes as instructions" says the same
// in Rust (crates/lil-qt/src/notes_text.rs).
.pragma library

// The number in a note's id: `n_0000000a` is "10"; it never changes when another note goes. An
// id of another form is shown as itself.
function number(id) {
    const s = String(id === undefined || id === null ? "" : id)
    const m = /^n_([0-9a-f]{8})$/.exec(s)
    return m ? String(parseInt(m[1], 16)) : s
}

// A note of yours (`by.kind` "owner"); any other kind is an agent's (the warning colour, as the
// core's `untrusted`).
function isYours(byKind) {
    return String(byKind || "") === "owner"
}

// Who wrote a note, in words: "you", or the agent's name; no kind is "an unknown author"; a kind
// without a name of its own is its id through `shown` (the caller's Core.shownText), quoted
// (`agent "you"`), so it can't read as a name; a `\` or `"` in it is escaped with a `\`, so the
// quotes hold one id. The copy names them the same way.
function author(byKind, shown) {
    const words = {owner: "you", claude_code: "Claude Code", tether: "TETHER", director: "Director", cli: "lil",
                   core: "LILITH"}
    const kind = String(byKind || "")
    if (kind === "")
        return "an unknown author"
    if (words.hasOwnProperty(kind))
        return words[kind]
    return "agent \"" + shown(kind, 200).replace(/\\/g, "\\\\").replace(/"/g, "\\\"") + "\""
}

// Unicode code points in `s` (a surrogate pair is one). Counted by hand: the engine's string
// iterator gives a pair as two.
function codePoints(s) {
    let n = 0
    for (let i = 0; i < s.length; ++i) {
        const c = s.charCodeAt(i)
        if (c >= 0xD800 && c <= 0xDBFF && i + 1 < s.length) {
            const d = s.charCodeAt(i + 1)
            if (d >= 0xDC00 && d <= 0xDFFF)
                ++i
        }
        ++n
    }
    return n
}

// A text's length as the core counts a note: Unicode code points of the trimmed text (not
// `length`, which counts UTF-16 units).
function length(text) {
    return codePoints(String(text || "").trim())
}

// A note's text as shown, plain: each line through `shown` (the caller's Core.shownText, which
// takes out control characters, line breaks among them), the line breaks kept, cut to `max`
// characters in all, the last one an ellipsis when it was longer.
function plain(text, max, shown) {
    const lines = String(text === undefined || text === null ? "" : text).split(/\r\n|\r|\n/)
    const out = []
    let left = max
    for (let i = 0; i < lines.length; ++i) {
        if (left <= 1) {
            out[out.length - 1] += "\u2026"
            break
        }
        const whole = shown(lines[i], 100000)
        const s = shown(lines[i], left)
        out.push(s)
        if (s !== whole)
            break
        left -= codePoints(s) + 1
    }
    return out.join("\n")
}

// The most a note may hold (CORE-180).
const maxLength = 2000
