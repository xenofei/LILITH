// The words and small formats the Diagnostics cards share, also used by the Libraries and Settings
// panels and the first-start card.
.pragma library

// What every card says of a version or a figure it can't read: never an empty line.
const notKnown = "not known"

// Untrusted text as shown (Core.shownText, P4a-R8); nothing once the core has gone.
function shown(core, text, maxChars) {
    if (!core || text === null || text === undefined)
        return ""
    return core.shownText(String(text), maxChars || 200)
}

// What an occurrence is about, by its `data`: "Project sketchbook", "Asset sketchbook/crane"; ""
// when it names neither. The core never writes these names into its message.
function aboutText(core, data) {
    const name = key => data && typeof data[key] === "string" ? data[key] : ""
    const project = name("project")
    const asset = name("asset_id") || name("asset")
    if (asset !== "")
        return "Asset " + shown(core, project !== "" ? project + "/" + asset : asset)
    return project !== "" ? "Project " + shown(core, project) : ""
}

// Which projects and assets a finding is about, when its occurrences name more than one: the first
// five, and at least how many more (the list may not hold every occurrence); else "".
function aboutLine(core, occurrences) {
    const names = Array.from(new Set((occurrences || []).map(o => aboutText(core, o.data)).filter(t => t !== ""))).sort()
    const more = names.length > 5 ? " and at least " + (names.length - 5) + " more" : ""
    return names.length > 1 ? "It happened in more than one place: " + names.slice(0, 5).join(", ") + more : ""
}

// An RFC 3339 time in this PC's time; a time that doesn't read is shown as it came.
function when(core, iso) {
    const date = new Date(iso)
    return isNaN(date.getTime()) ? shown(core, iso, 40) : Qt.formatDateTime(date, "yyyy-MM-dd HH:mm:ss")
}

// An ErrorBody in words: its message, its hint, and its fix's label, unless `fixHasButton` (the
// panel offers that fix as a button: `show_job` with its job). Any other action is shown by its
// label and does nothing else.
function errorText(core, error, fixHasButton) {
    if (!error)
        return ""
    const parts = [shown(core, error.message, 400)]
    const fix = error.fix || null
    if (fix && fix.user_hint)
        parts.push(shown(core, fix.user_hint, 300))
    if (fix && fix.ui_action && !fixHasButton)
        parts.push(shown(core, fix.ui_action.label, 80))
    return parts.filter(p => p !== "").join(" ")
}

// The job an ErrorBody's `show_job` fix opens, or "" when it has none or names no job.
function fixJob(error) {
    const action = error && error.fix ? error.fix.ui_action : null
    const job = error && error.data ? error.data.job_id : null
    return action && action.id === "show_job" && typeof job === "string" ? job : ""
}

// --- Findings (QA-111, QA-113, QA-116) -----------------------------------------------------------
// The words the quiet panel shows of a finding: never a code, a raw place or an id, but for the
// operation of a core's fault that has no words here (operationLine). A code's words
// are its explanation page's, which the app reads from the pages the suite ships
// (`core.explanationPage`); none are copied here.

// The states a finding is open in, and those the status line counts (Appendix M "The status line").
const openStates = ["new", "ongoing", "came_back", "snoozed", "verifying"]
const countedStates = ["new", "ongoing", "came_back", "snoozed"]

// The code of Diagnostics' own store failing (QA-117): while it is open, as while the store keeps
// this run in memory, the status line says "Diagnostics itself has a problem".
const ownProblemCodes = ["diagnostics.store_unavailable"]

// `code`'s page, `{happened, matters, todo}`, or null.
function page(core, code) {
    if (!core || typeof core.explanationPage !== "function" || !code)
        return null
    const p = core.explanationPage(String(code))
    return p && p.happened !== undefined ? p : null
}

// The codes whose title is a short one of the app's, not their page's first sentence (Appendix M
// "Explanation pages"): the workspace check's orphans, which read apart from the orphan finding
// that causes them (the owner's choice, 2026-12-21). The page keeps its whole sentence.
const ownTitles = {"check.workspace.orphans": "Orphans in the workspace: files no asset uses."}

// A finding's title: its own short one, else the first sentence of its page's "what happened".
// Every place that names a finding uses it: its row, its page's heading, "Comes from: …", the
// recent errors and the accessible names.
function findingTitle(core, code) {
    if (ownTitles[code] !== undefined)
        return ownTitles[code]
    const p = page(core, code)
    if (!p)
        return "A problem Diagnostics found"
    const text = String(p.happened)
    const end = text.search(/[.!?](\s|$)/)
    return end < 0 ? text : text.slice(0, end + 1)
}

// The app's name in a process name `lil-<app>`: "Image" for `lil-image`.
function appName(process) {
    const name = process.slice(4)
    return name.charAt(0).toUpperCase() + name.slice(1)
}

// `text` with its first letter a capital, as a line starts.
function sentence(text) {
    const t = String(text)
    return t.charAt(0).toUpperCase() + t.slice(1)
}

// What the core was doing when it met a fault in its own code, by the operation its place names,
// and, where a good run can be of something else than what failed, what that is.
const operations = {
    "confirm.notify_reachable": {doing: "while checking whether a notification can reach you"},
    "desktop.read_state": {doing: "while reading the desktop's state"},
    "index.actor": {doing: "while using the index"},
    "notify.post_toast": {doing: "while showing a notification"},
    "notify.remove_toast": {doing: "while removing a notification"},
    "pick_log.cleanup": {doing: "while cleaning up the pick log"},
    "server.close_state": {doing: "while closing its databases"},
    "server.shutdown": {doing: "while shutting down"},
    "state.actor": {doing: "while using its database", on: "database"},
    "telemetry.energy": {doing: "while reading a job's energy"},
    "telemetry.sample": {doing: "while reading the hardware's figures"},
    "thumbs.render": {doing: "while drawing a preview", on: "file"},
    "thumbs.work": {doing: "while preparing a preview", on: "file"},
    "tools.record_stage": {doing: "while recording a tool's result", on: "tool"},
    "workspace.close": {doing: "while closing a workspace", on: "workspace"}
}

// The operation a core's fault names in its place (`process:lil-core:<operation>`,
// `workspace:<id>:<operation>`), or "".
function operationOf(place) {
    const parts = String(place || "").split(":")
    return parts[0] === "process" || parts[0] === "workspace" ? parts.slice(2).join(":") : ""
}

// The small print that tells two faults of the core apart when the operation has no words above.
function operationLine(core, place) {
    const operation = operationOf(place)
    return operation === "" || operations[operation] ? "" : "Operation: " + shown(core, operation, 80)
}

// Where a finding is, in plain words (Appendix M "Places"). `names` holds each workspace's name by
// its id (`workspaces.list`): a workspace is named by it, so two read apart.
function placeText(core, place, names) {
    const known = operations[operationOf(place)]
    return ownerText(core, place, names) + (known ? ", " + known.doing : "")
}

// What a place belongs to, without a core's operation.
function ownerText(core, place, names) {
    const text = String(place || "")
    const at = text.indexOf(":")
    const component = at < 0 ? "" : text.slice(0, at)
    let subject = at < 0 ? "" : text.slice(at + 1)
    // A fault of the core's own code names its operation too (`process:lil-core:index.actor`).
    if (component === "process" || component === "workspace")
        subject = subject.split(":")[0]
    switch (component) {
    case "engine":
        return subject === "comfyui" ? "ComfyUI" : "an engine"
    case "volume":
        return subject === "network" ? "a network drive" : "a drive on this PC"
    case "workspace":
        return names && names[subject] ? "the " + shown(core, names[subject], 60) + " workspace" : "a workspace"
    case "process":
        if (subject === "lil-core")
            return "the core"
        return /^lil-[a-z0-9]+$/.test(subject) ? "the " + appName(subject) + " app" : "another program of the suite"
    case "qml":
    case "qt":
        return "the app's interface"
    case "check":
        return subject.startsWith("backup.drive.") ? "a backup drive" : "a setup check"
    case "cap":
        return subject === "monthly" ? "the monthly spending cap" : "a spending cap"
    case "hardware":
        return "this PC's hardware"
    case "file":
        return "the file " + shown(core, subject, 120)
    default:
        return "the suite"
    }
}

// A finding's state in words, with its snooze time.
function stateText(core, finding) {
    switch (finding.state) {
    case "new": return "New"
    case "ongoing": return "Ongoing"
    case "came_back": return "Came back"
    case "snoozed": return finding.snoozed_until ? "Snoozed until " + when(core, finding.snoozed_until) : "Snoozed"
    case "verifying": return onlyDismissed(finding) ? "Marked as fixed"
                           : finding.not_checked ? "Fix claimed" : "Fix claimed, being checked"
    case "verified_fixed": return "Fixed"
    case "dismissed": return "Dismissed"
    default: return notKnown
    }
}

// How often and when: "3 times, last 2026-12-20 10:00:00".
function timesText(core, finding) {
    const n = Number(finding.occurrences) || 0
    const times = n === 1 ? "Once" : grouped(n) + " times"
    return times + ", last " + when(core, finding.last_at)
}

// The good runs that make a claimed finding fixed (the core's GOOD_RUNS).
const goodRuns = 5

// Whether nothing LILITH can run tests this finding: a Qt warning that names no file, so no
// session is known to have run what gave it, and it closes only when you dismiss it.
function onlyDismissed(finding) {
    return !!finding && finding.code === "ui.qt_warning" && String(finding.place).startsWith("qt:")
}
// Its page's line, which also says it when the finding was marked as fixed all the same.
function onlyDismissedText(finding) {
    return finding && finding.state === "verifying"
         ? "It was marked as fixed, but Qt's warning names no file, so LILITH can't test that: it stays here until you dismiss it."
         : "Qt's warning names no file, so LILITH can't test whether it is fixed. It stays here until you dismiss it."
}

// The last group's heading and its line: the open findings at a drive or a workspace LILITH doesn't
// look at any more, or of a backup drive that was removed (`not_checked`; Appendix M "Not checked
// any more").
const notCheckedHeading = "Not checked any more"
const notCheckedLine = "LILITH no longer looks at these places, so it can't tell whether these problems are still there."
// Such a finding's page's line, by its place, or "".
function notCheckedText(finding) {
    if (!finding || !finding.not_checked)
        return ""
    if (finding.code === "check.backup.drive")
        return "LILITH no longer checks this, because this backup drive was removed. It stays here until you dismiss it."
    return String(finding.place).startsWith("volume:")
         ? "LILITH no longer checks this, because it doesn't use this drive any more. It stays here until you dismiss it or LILITH uses the drive again."
         : "LILITH no longer checks this, because this workspace isn't open and isn't the default. It stays here until you dismiss it or LILITH looks there again."
}

// The way back for one at a workspace, under its page's "What to do", or "": only the default one's
// buttons work, and only one of `offered` (ids) can be made the default. A page names its buttons in
// quotes, as findings.rs checks. A full drive's page names none, so nothing is said there; a removed
// backup drive's page asks for what is over with the drive.
function notCheckedTodo(core, finding, offered) {
    if (!finding || !finding.not_checked)
        return ""
    if (finding.code === "check.backup.drive")
        return "You removed this drive, so there is nothing to do: dismiss this. If you add or reconnect the drive, LILITH checks it again as a new one."
    if (!offered.some(id => finding.place === "workspace:" + id))
        return ""
    const shipped = page(core, finding.code)
    return shipped && String(shipped.todo).indexOf('"') >= 0
         ? "The buttons this page names come back once LILITH checks there again: make this workspace the default first."
         : "To have LILITH check this again, make this workspace the default."
}

// What the good runs since a finding's claim say, or "": for a finding whose good runs are your
// sessions of an app, how many of them and when the next one counts; for a core's fault, whose good
// runs are its operation's on anything, whether what failed was among them.
function claimText(finding) {
    const claim = finding ? finding.claim : null
    if (!claim || onlyDismissed(finding))
        return ""
    const n = Number(claim.good_runs) || 0
    if (["ui.frozen", "ui.qt_warning", "core.not_answering"].indexOf(finding.code) >= 0)
        return finding.state !== "verifying" ? ""
             : n + " of " + goodRuns + " good sessions. A session counts the next time you open LILITH."
    if (finding.code !== "core.bug" || n === 0 || ["verifying", "verified_fixed"].indexOf(finding.state) < 0)
        return ""
    const on = (operations[operationOf(finding.place)] || {}).on
    return "It worked " + (n === 1 ? "once" : grouped(n) + " times") + " since"
        + (claim.failed_ran ? "." : ", but not yet with " + (on ? "the " + on + " that failed." : "what failed."))
}

// A finding's row read out: its title, where, its state, how often and whether it needs you.
function findingName(core, f, names) {
    const parts = [findingTitle(core, f.code), "at " + placeText(core, f.place, names), operationLine(core, f.place),
                   stateText(core, f), timesText(core, f)].filter(p => p !== "")
    if (f.not_checked)
        parts.push("not checked any more")
    else if (f.needs_you)
        parts.push("needs you")
    return parts.join(", ")
}

// A count with its thousands grouped.
function grouped(n) {
    return String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ",")
}

// The open findings, ordered as the list shows them (QA-113): grouped by code and place, those
// that need you first, each caused one right after its cause (inhibition). `heading`: the row
// starts its code's group, a root whose code isn't the root's before it; a caused row never does,
// as it sits under its cause (`cause`) and says its own title. Those not checked any more come last,
// grouped the same way; `unchecked` marks the first of them.
function ordered(findings) {
    const open = (findings || []).filter(f => openStates.indexOf(f.state) >= 0)
    const ids = open.map(f => f.id)
    const byKey = (a, b) => (b.needs_you - a.needs_you) || (a.code < b.code ? -1 : a.code > b.code ? 1 : 0)
                           || (a.place < b.place ? -1 : a.place > b.place ? 1 : 0)
    const isRoot = f => !f.not_checked && (!f.caused_by || ids.indexOf(f.caused_by) < 0)
    const roots = open.filter(isRoot).sort(byKey)
    const out = []
    let code = null
    for (const f of roots) {
        out.push({finding: f, caused: false, heading: f.code !== code})
        code = f.code
        for (const c of open.filter(c => c.caused_by === f.id).sort(byKey))
            out.push({finding: c, caused: true, heading: false, cause: f})
    }
    code = null
    for (const f of open.filter(f => f.not_checked).sort(byKey)) {
        out.push({finding: f, caused: false, heading: f.code !== code, unchecked: code === null})
        code = f.code
    }
    return out
}

// How many things need you (Appendix M "The status line"): the findings whose code needs you that
// are new, ongoing, came back or snoozed, a caused one counting with its open cause and one not
// checked any more not at all.
function needsYouCount(findings) {
    const list = findings || []
    const open = list.filter(f => openStates.indexOf(f.state) >= 0).map(f => f.id)
    return list.filter(f => f.needs_you && !f.not_checked && countedStates.indexOf(f.state) >= 0
                            && !(f.caused_by && open.indexOf(f.caused_by) >= 0)).length
}

// Whether Diagnostics itself has a problem (QA-117): its store keeps this run in memory, or one of
// its own findings is open.
function ownProblem(findings, health) {
    if (health && health.store === "memory_only")
        return true
    return (findings || []).some(f => ownProblemCodes.indexOf(f.code) >= 0 && countedStates.indexOf(f.state) >= 0)
}

// The status line (QA-116): one of its three forms, or why it can't be said yet. No score.
function statusLine(findings, health) {
    if (ownProblem(findings, health))
        return "Diagnostics itself has a problem"
    if (findings === null || findings === undefined)
        return "Diagnostics hasn't answered yet"
    const n = needsYouCount(findings)
    if (n === 0)
        return "All checks pass"
    return n === 1 ? "1 thing needs you" : grouped(n) + " things need you"
}

// A "what changed" field's name in words (Appendix M "The environment record and runs").
function fieldText(core, field) {
    const f = String(field)
    const rest = (prefix) => shown(core, f.slice(prefix.length), 120)
    const fixed = {
        "suite.version": "The suite's version", "suite.commit": "The suite's build",
        "suite.committed": "The suite's build time", "suite.fixes": "The fixes in the suite's build",
        "windows_build": "Windows", "driver": "The GPU driver", "comfyui.version": "ComfyUI",
        "torch.version": "PyTorch", "torch.cuda": "PyTorch's CUDA version", "git": "Git", "git_lfs": "Git LFS"
    }
    if (fixed[f])
        return fixed[f]
    if (f.indexOf("comfyui.nodes.") === 0)
        return "The ComfyUI node pack " + rest("comfyui.nodes.")
    if (f.indexOf("models.") === 0)
        return "The model " + rest("models.")
    if (f.indexOf("settings.") === 0)
        return "A setting"
    if (f.indexOf("apps.") === 0) {
        const parts = f.split(".")
        return "The " + shown(core, parts[1], 60) + " app's " + (parts[2] === "commit" ? "build" : "version")
    }
    return shown(core, f, 120)
}

// "What changed" in lines (QA-110).
function whatChangedLines(core, wc) {
    if (!wc)
        return []
    if (!wc.against) {
        switch (wc.reason) {
        case "no_earlier_good_run":
            return ["Nothing to compare with: no earlier run went without this problem."]
        case "record_unknown":
            return ["Not known: what this PC had then is no longer kept."]
        default:
            return ["Not known: the run it first happened in isn't recorded."]
        }
    }
    const fields = wc.fields || []
    if (fields.length === 0)
        return ["Nothing changed since the last run that worked (" + when(core, wc.against.ended) + ")."]
    const lines = ["Since the last run that worked (" + when(core, wc.against.ended) + "):"]
    for (const c of fields) {
        const name = fieldText(core, c.field)
        const was = c.was !== undefined ? shown(core, c.was, 120) : ""
        const now = c.now !== undefined ? shown(core, c.now, 120) : ""
        if (c.change === "added")
            lines.push(name + " was added" + (now ? ": " + now : ""))
        else if (c.change === "removed")
            lines.push(name + " was removed" + (was ? " (was " + was + ")" : ""))
        else
            lines.push(name + " changed" + (was || now ? ": " + was + " → " + now : ""))
    }
    return lines
}

// A known issue in words (QA-119).
function knownIssueText(core, issue) {
    if (!issue)
        return ""
    const state = issue.state === "resolved" ? "fixed in version " + shown(core, issue.resolved_in || notKnown, 40)
                : issue.state === "mitigated" ? "worked around" : "confirmed, not fixed yet"
    return "Known issue (" + state + "): " + shown(core, issue.title, 300) + " " + shown(core, issue.fix, 400)
}

// The line a button shows while its confirmation waits for your answer: `rest` says what then
// happens, a button's name in single quotes (no quotes inside quotes). It goes when the
// confirmation ends (ConfirmationWatch).
function waitingLine(rest) {
    return "Waiting for your answer in Confirmations: " + rest
}

// --- The bundle preview (QA-121) -------------------------------------------------------------------
// What the preview calls each kind of thing removed (the core's kinds, Appendix M "Bundles and the
// redaction preview"): one and many. A kind this build doesn't know is shown by its own name.
const removedKinds = {
    path: ["path", "paths"],
    crash_message: ["crash message", "crash messages"],
    profile: ["user folder", "user folders"],
    name: ["profile name or folder", "profile names or folders"],
    user: ["account name", "account names"],
    machine: ["computer name", "computer names"],
    email: ["e-mail address", "e-mail addresses"],
    sid: ["Windows account ID", "Windows account IDs"],
    key: ["secret value", "secret values"],
    secret: ["key or token", "keys or tokens"],
    token: ["link token", "link tokens"],
    link: ["link target", "link targets"],
    credential: ["saved sign-in name", "saved sign-in names"],
    custom_node: ["custom node name", "custom node names"],
    model: ["model file name", "model file names"],
    file: ["file name", "file names"],
    inbox_file: ["Inbox file name", "Inbox file names"],
    finding: ["finding ID", "finding IDs"],
    project: ["project name", "project names"],
    asset: ["asset name", "asset names"],
    collection: ["collection name", "collection names"]
}

// `counts` ({kind: n}, as the core counts a file's or the bundle's) in words, most first:
// "3 paths, 1 e-mail address"; "" for none.
function removedText(counts) {
    const kinds = Object.keys(counts || {}).filter(k => counts[k] > 0)
    kinds.sort((a, b) => counts[b] - counts[a] || (a < b ? -1 : 1))
    return kinds.map(k => {
        const words = removedKinds[k] || [k, k]
        return grouped(counts[k]) + " " + (counts[k] === 1 ? words[0] : words[1])
    }).join(", ")
}

// Whether `answer` is a whole preview. The core cuts an answer too long for one line, and a preview
// with no files is never shown as if it were the bundle.
function isPreview(answer) {
    return !!answer && typeof answer.preview === "string" && typeof answer.dir === "string"
        && Array.isArray(answer.files) && answer.files.length > 0
}
const cutPreviewLine = "the core's answer came without the bundle's files. Nothing was saved."

// The shareable form's line when a crash's message was left out of it.
const crashMessageLine = "What LILITH said when it crashed was left out, as it can quote your prompts or titles; "
    + "where it crashed is shown only if that is in LILITH's own code or a library's. If someone who helps you "
    + "needs the message, the full form keeps it."

// The kind of a mark in words, as a screen reader says it.
function removedKind(kind) {
    return (removedKinds[kind] || [kind])[0]
}

// The findings list's line for a finding opened that Diagnostics no longer holds, or never did.
const findingGoneLine = "The finding you opened is no longer kept."

// The finding page's last line, its id with "Copy": the only words that hold an id.
function findingIdLine(id) {
    return "Finding ID: " + id
}
const copyIdName = "Copy the finding ID"
const copiedIdLine = "Copied the finding ID."

// The finding page's action that makes a bundle from the finding (QA-120): its occurrences and
// the logs of their time, previewed as "Export diagnostics bundle" is.
const findingBundleLabel = "Make a bundle for this finding"
// The preview's line for a bundle made from a finding, `title` its title (findingTitle).
function findingBundleLine(title) {
    return "Made from one finding, with the logs of its time: " + title
}
const findingBundleDescription = "Makes a diagnostics bundle of this finding and the logs of its time, "
    + "and shows it before anything is saved."

// What a look through the bundle is for, by its `form`. None says it holds no names: the removal is
// best effort, and the full form keeps them.
function _checkFor(form) {
    return form === "full" ? "the full form keeps every name and what each job was given."
                           : "LILITH removes the names and paths it can recognise, and it can miss some."
}

// The lines the save step shows (PDF-R18, QA-121).
function checkPreviewLine(form) {
    return "Look through the preview before you share the bundle: " + _checkFor(form)
}
const publicIssueLine = "A bundle attached to a public issue can be downloaded by anyone."
const syncedLine = "This folder is synced to the cloud by another program, so the bundle may be copied "
    + "off this PC as soon as it is saved."
const syncUnknownLine = "LILITH couldn't tell whether another program syncs this folder to the cloud. If one does, "
    + "the bundle may be copied off this PC as soon as it is saved."

// What is true of a bundle once it is saved, the preview gone: where it can go from its folder
// (`synced`: true, false, or "unknown" when the core couldn't tell), then what to look for.
function savedLine(synced, form) {
    const where = synced === true
        ? "LILITH sends it nowhere, but the program that syncs that folder may copy it off this PC."
        : synced === false
        ? "Nothing is sent anywhere: it leaves this PC only when you hand it on."
        : "LILITH sends it nowhere, but it couldn't tell whether another program syncs that folder."
    return where + " Look through the bundle before you share it: " + _checkFor(form)
}
