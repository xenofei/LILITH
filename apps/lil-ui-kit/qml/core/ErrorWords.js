// An error's words where a panel has room for a few lines (the Generate panel, Review).
.pragma library

// `text` through `shown` (Core.shownText), cut at about 400 characters. The last of several lines
// stays whole, on a line of its own: it names the folder that files are kept in when they were made
// and couldn't be added.
function words(text, shown) {
    const lines = String(text || "").trim().split(/\r?\n/)
    const last = shown(lines.pop(), 400)
    if (lines.length === 0)
        return last
    return shown(lines.join(" "), Math.max(100, 400 - last.length)) + "\n" + last
}
