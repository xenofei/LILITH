// The Backups panel's words and small formats (Appendix L "Words": the Backups panel, adding a
// drive, the recovery sheet, restoring). Every label, volume label, provider name, path and core
// message reaches the screen through `shown` (Core.shownText, P4a-R8) and a plain-text Text.
.pragma library

const months = ["January", "February", "March", "April", "May", "June", "July", "August", "September",
                "October", "November", "December"]

// Untrusted text as shown; nothing once the core has gone.
function shown(core, text, maxChars) {
    if (!core || text === null || text === undefined)
        return ""
    return core.shownText(String(text), maxChars || 200)
}

// "1 file", "<n> files".
function files(n) {
    return n === 1 ? "1 file" : n + " files"
}

// A size as the core's restore words give one (backup/restore.rs size_text): GiB, MiB or KiB with
// at most one decimal, rounded half up, else bytes, the whole part grouped by thousands.
function sizeText(bytes) {
    const group = n => String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ",")
    const b = Math.max(0, Number(bytes) || 0)
    for (const [size, unit] of [[1073741824, "GiB"], [1048576, "MiB"], [1024, "KiB"]]) {
        if (b >= size) {
            const tenths = Math.floor((b * 20 + size) / (2 * size))
            const whole = group(Math.floor(tenths / 10))
            return tenths % 10 === 0 ? whole + " " + unit : whole + "." + (tenths % 10) + " " + unit
        }
    }
    return group(b) + " B"
}

// `<when>`: `secs` ago, in whole units rounded down.
function when(secs) {
    const s = Math.max(0, Math.floor(secs))
    if (s < 60)
        return "just now"
    const [n, unit] = s < 3600 ? [Math.floor(s / 60), "minute"] : s < 86400 ? [Math.floor(s / 3600), "hour"]
                                                                          : [Math.floor(s / 86400), "day"]
    return n === 1 ? "1 " + unit + " ago" : n + " " + unit + "s ago"
}

// `<when>` of an RFC 3339 time at `nowMs`.
function whenOf(iso, nowMs) {
    return when((nowMs - Date.parse(iso)) / 1000)
}

// A backup's name, in local time: "Backup of 12 December, 14:03", the year after the month when it
// isn't this year.
function backupName(iso, nowMs) {
    const at = new Date(iso)
    if (isNaN(at.getTime()))
        return "Backup of " + String(iso)
    const pad = n => (n < 10 ? "0" : "") + n
    const year = at.getFullYear() === new Date(nowMs).getFullYear() ? "" : " " + at.getFullYear()
    return "Backup of " + at.getDate() + " " + months[at.getMonth()] + year + ", " + pad(at.getHours()) + ":"
           + pad(at.getMinutes())
}

// A run's phase (`running.phase`, `backup_changed`'s `phase`).
function runPhase(key) {
    switch (key) {
    case "staging": return "Getting ready"
    case "backup": return "Backing up files"
    case "second pass": return "Catching files that changed"
    case "retention": return "Removing old backups"
    case "check": return "Checking the backups"
    default: return String(key || "")
    }
}

// The status line's tone (Appendix L "The status line"): `none`, `warning` and `failed`, and no
// good answer (a read that failed), are warnings. `status` is the last good `backup.status` answer,
// or null.
function statusWarns(status) {
    return !status || status.state === "none" || status.state === "warning" || status.state === "failed"
}

// The status line when its read failed (Appendix L "The status line"): the error's message, "The
// core didn't answer." with none, and for a core with no backup tools (`tool.unknown`: it doesn't
// share `backups.v1`) that it is too old.
function statusProblem(core, error) {
    if (error && error.code === "tool.unknown")
        return "This LILITH core is too old for backups. Update LILITH."
    return error && error.message ? shown(core, error.message, 400) : "The core didn't answer."
}

// A whole percent, or "" for none.
function percent(n) {
    return n === null || n === undefined ? "" : " " + Math.round(n) + "%"
}

function runningLine(phase, n) {
    return "Backing up: " + runPhase(phase) + percent(n)
}

// A restore job's phase.
function restorePhase(key) {
    switch (key) {
    case "restore": return "Restoring files"
    case "verify": return "Checking restored files"
    case "overlay": return "Putting local data in place"
    default: return String(key || "")
    }
}

function restoringLine(phase, n) {
    return "Restoring: " + restorePhase(phase) + percent(n)
}

const dayMs = 86400 * 1000

// When the newest backup on any of `destinations` but the one with `id` was made, or "".
function newestElsewhere(destinations, id) {
    return destinations.filter(d => d.id !== id && d.last_ok)
        .reduce((newest, d) => newest === "" || Date.parse(d.last_ok) > Date.parse(newest) ? d.last_ok : newest, "")
}

// The panel's lines for one destination of `backup.status`, in order: [{text, tone}], `tone` ""
// or "warning". The label in a card's title is the card's own. `elsewhereOk` is newestElsewhere():
// while that is under 7 days old, a drive merely `away` is used in turn with another and has 30 days.
function destinationLines(core, d, nowMs, elsewhereOk) {
    const out = []
    const add = (text, tone) => out.push({text: text, tone: tone || ""})
    const label = shown(core, d.label, 64)
    const run = d.last_run || null
    const message = run ? shown(core, run.message || "", 400) : ""
    if (d.last_ok)
        add("Last backup: " + backupName(d.last_ok, nowMs) + " (" + whenOf(d.last_ok, nowMs) + ")")
    else
        add("No backups yet")
    add(d.size_bytes === null || d.size_bytes === undefined ? "Size: unknown" : "Size: " + sizeText(d.size_bytes))
    if (d.protection === "this PC")
        add("Protection: a drive at this PC")
    if (!d.seen)
        add(d.backups_missing ? "Connected, but its backups weren't found" : "Not connected", "warning")
    const awayDays = d.away && elsewhereOk && nowMs - Date.parse(elsewhereOk) < 7 * dayMs ? 30 : 7
    if (d.last_ok && !d.seen && !d.backups_missing && (!d.last_seen || nowMs - Date.parse(d.last_seen) >= awayDays * dayMs))
        add("Backup drive not seen for " + awayDays + " days", "warning")
    if (run && run.outcome === "failed")
        add("Last backup failed: " + message, "warning")
    const checkFailedLast = run && run.failed_step === "check"
    if (checkFailedLast || d.check_problem) {
        add("The last check of " + label + " found a problem: "
            + (checkFailedLast ? message : shown(core, d.check_problem, 400)), "warning")
        add("The backups on this drive may be damaged. LILITH won't remove old backups from it until a check passes. "
            + "Add another backup drive and back up to it.", "warning")
    }
    if (run && (run.failed_step === "retention" || run.failed_step === "prune"))
        add("Old backups on " + label + " couldn't be removed: " + message, "warning")
    if (run && run.failed_step === "second pass")
        add("Backed up " + (d.last_ok ? whenOf(d.last_ok, nowMs) : whenOf(run.at, nowMs))
            + ", but the second pass didn't finish: " + message, "warning")
    if (run && run.outcome === "partial")
        add("Partial backup: " + files(Math.max(1, run.partial_count || 0)) + " could not be read", "warning")
    return out
}

// Adding a drive: one candidate, "<volume label, or Unnamed drive> (<root>), <size> free".
function candidateText(core, c) {
    const name = c.label ? shown(core, c.label, 64) : "Unnamed drive"
    return name + " (" + shown(core, c.root, 260) + "), " + sizeText(c.free_bytes) + " free"
}

// Why a candidate can't hold backups, or "" when it can.
function candidateReason(core, c) {
    switch (c.why_not) {
    case null:
    case undefined:
        return ""
    case "same_disk": return "A backup can't live on the disk it protects"
    case "synced": return "This folder is synced by " + shown(core, c.provider || "another program", 60) + ": a backup can't live there"
    case "no_room": return "Not enough free space for a first backup"
    case "not_fixed_or_removable": return "Backups need a drive in or plugged into this PC, not a network or disc drive"
    default: return shown(core, c.why_not, 60)
    }
}

// What a restore restores, by `what.kind`, in the order "What" lists them.
const whatKinds = ["workspace", "project", "asset", "file"]
const whatWords = ["The whole workspace", "A project", "An asset", "A file"]
// The field for the kinds that name something (proposed words, not yet in Appendix L).
const whatField = {project: "Project", asset: "Asset", file: "File"}
const whatHint = {project: "project-slug", asset: "project-slug/asset-id", file: "path/in/the/workspace"}

// A finished restore's lines (its job's result): [{text, tone}], then the list of mismatched paths
// is the caller's to show under the last line.
function restoredLines(core, r) {
    const out = []
    const n = Number(r.files) || 0
    const folder = shown(core, r.folder, 260)
    out.push({text: (n === 1 ? "Restored 1 file (" : "Restored " + n + " files (") + sizeText(r.bytes) + ") into "
                    + folder + ".", tone: ""})
    const v = Number(r.verified) || 0
    out.push({text: v === 1 ? "1 sealed file matches its record." : v + " sealed files match their records.", tone: ""})
    const m = (r.mismatched || []).length
    if (m > 0)
        out.push({text: m === 1 ? "1 file doesn't match its record:" : m + " files don't match their records:",
                  tone: "warning"})
    return out
}
