# Diagnostics compared with the reference products

The side-by-side comparison of plan DF (Diagnostics foundation) that QA-104 asks for, for the register's Diagnostics row (`reference-products.md`). It sets what plan DF built beside three products that keep, group, explain and fix the problems of a desktop app on one PC, step by step, and ends with the gaps as questions and proposed backlog rows. You judge it; nothing here starts work.

- **The products** come from their public documentation, read on 2026-12-21 (Sources, at the end). Nothing is copied from them: what each does is said in this file's own words. Where the documentation leaves something out, this file says so and doesn't guess.
- **Plan DF** is described from the spec (§6.12, QA-105 to QA-125, with QA-084 and QA-098), the plan (`docs/superpowers/plans/2026-12-19-plan-df-diagnostics-foundation.md`), the code on the plan's branch at the commit this comparison started from (`crates/lil-core/src/diagnostics/`, `apps/lil-ui-kit/qml/panels/diagnostics/`) and the panel's grabs (Task 25 and Task 27, made with fixture data). Parts that come with later plans (QA-123) are named as later, not as built.

## The products, and why these three

| Product | What it is | Why it was chosen |
|---|---|---|
| **Windows Reliability Monitor, with Windows Error Reporting** | Windows' own record of failures on this PC: a day-by-day stability chart, a report of each day's failures and installs, and the problem reports Windows Error Reporting keeps. | It is on every Windows PC, it keeps its record locally, and it records the failures of every program, the suite's included. It is the one product here that correlates failures with what changed on the PC. |
| **Sentry, with its Native SDK** | A crash-and-error reporting service; the Native SDK is its client for C and C++ desktop programs on Windows, macOS and Linux. Self-hosting is documented. | It is the reference model for grouping repeats into one problem, problem states, regressions, fixes claimed from commits and alert rules. Plan DF's finding states and `Fixes:` trailer follow the same pattern. |
| **JetBrains IDEs (the IntelliJ Platform's built-in diagnostics)** | The diagnostics a large desktop program builds into itself: the internal-errors indicator and dialog, freeze detection with automatic thread dumps, "Collect Logs and Diagnostic Data", and Repair IDE. | It is the closest match to what plan DF is: diagnostics inside the app, on one PC, with a guided repair. |

Considered and not chosen: Crashpad, a crash-capture library with no viewer of its own (Sentry's Native SDK uses it as one of its backends).

## Step 1: a failure happening

**Windows Reliability Monitor and Windows Error Reporting.** Windows notices an app that stops working or stops responding, a Windows failure, a hardware failure or an unexpected shutdown without the app doing anything; an app can also file its own report for a problem that isn't a crash through the error-reporting API. Each becomes a reliability event on its day; installs and removals of software, drivers and updates, and large clock changes, are recorded beside them. Local crash dumps are off by default and need an administrator to turn on.

**Sentry.** The SDK, once started in the program, catches crashes (through an out-of-process handler shipped with the program) and the errors and messages the program sends. An experimental option watches one thread for hangs: past a timeout of at least one second it sends one event with that thread's stack. Events wait in a local folder; a crash is sent at the next start, and keeping a local cache of events is off by default and capped by count, size and age.

**JetBrains IDEs.** The IDE catches its own fatal errors and every error-level log message. A watcher thread notices when the interface stops answering and writes thread dumps to the log folder while the freeze lasts (every five seconds, by the plugin documentation). Performance problems are captured by profiling you start from the Help menu.

**Plan DF.** Problems reach one call, `Diagnostics::report`, from four sources:
- every background failure has its own error code and is reported when it happens (QA-106): the index closing, the folder watcher lost, a failed rescan, telemetry kept in memory only, the inbox unable to watch, usage rows left pending, a thumbnail that can't be made, a log at its daily cap, an engine that exits;
- six detectors and the stale-lock detector run every minute and only report (QA-109): a frozen interface (5 s), a disk about to fill (within an hour at the last 15 minutes' rate, or under 1 GiB), a job held in the queue (10 minutes), an engine that exited (with its exit code and the last lines of its error output, paths left out), usage tracking in memory only, a log at its size limit;
- the diagnostics checks run at app start and when the PC is idle, at most every 6 hours each, and from `lil doctor --check <id>` (QA-108), the Git and git-lfs floor and ComfyUI's PyTorch build among them;
- the apps report what only they see (QA-118, PDF-R15): every Qt and QML warning, a frozen interface and a core that doesn't answer.

Every event the core publishes is also kept in the store, so the event log shows the events from before the app started (QA-106).

**What plan DF offers that they lack.** Failures that aren't crashes are caught as they happen, each with its own code, in the core, the engines and the apps alike, including the ones a crash reporter never sees because nothing crashed; a build check fails a background warning logged without its coded report (QA-122). Problems that haven't failed yet (a disk filling, a held job, a log at its cap, an old Git) are found before they become a crash. Every detector is proven by a test that forces its fault (QA-122).

**What they offer that plan DF lacks.**
- **A crash of the suite's own programs.** All three capture a crash of the program itself, and Windows and Sentry keep a dump of it. On this branch a crash of `lil-image` or of the core opens no finding: crash dumps and freeze stack dumps come with plan 6a (ARCH-120, QA-123), and the frozen-interface detector reports the freeze without the interface thread's stacks until then. Windows records such crashes in Reliability Monitor in the meantime.
- **Changes made outside the suite.** Reliability Monitor records every install, removal and update on the PC, the suite's or not; plan DF records only what its environment record names (QA-110).

## Step 2: the finding and its page

**Windows Reliability Monitor and Windows Error Reporting.** Failures are listed by day under their category, with the program, its version and the failure type; a separate list shows every problem report. Windows Error Reporting names a problem by its report parameters (the program and its version, the module and its version, an error code), and the same parameters are the same problem: that is its grouping, in technical terms. Explaining comes from Microsoft's service: a check for a solution asks it whether the problem is known, and shows a solution when there is one. History is kept for up to a year; the problem-report archive holds 1,000 files by default. There are no states beyond a report waiting in the queue or archived once sent.

**Sentry.** Events with the same fingerprint (built from the stack trace, else the exception, else the message without its parameters) are one issue (Sentry's word). You can merge and unmerge issues and write your own fingerprint rules, and Sentry also merges a new error into an existing issue that a model finds similar enough. An issue is new for its first 7 days, then ongoing; it can be escalating (more events than forecast), regressed (back after it was resolved), archived (forever, for a time, until it happens a number of times, or until it reaches a number of users) or resolved. Its page shows counts, first and last seen with their releases, the distribution of each tag across its events, the breadcrumbs that led to it, the stack trace, suspect commits and an activity history. Explaining is the stack trace and its context; Seer, Sentry's AI feature, adds a guessed root cause and a proposed code fix.

**JetBrains IDEs.** The internal-errors indicator in the status bar opens a dialog with each error's stack trace and attachments; for a third-party plugin it offers to report the error to the plugin's author or to disable the plugin. Freeze reports sent through JetBrains Marketplace are grouped there into piles of similar freezes for the plugin's author (the plugin documentation), not on the PC.

**Plan DF.** A finding is one code at one place (QA-113, PDF-R7). A repeat is an occurrence of it, never a new finding, so 10,000 identical reports in a second make one finding with 10,000 occurrences. Its id, `F-` and six hex digits from its code and place, is the same on every channel. It is new until you see it, then ongoing; it came back if it happens after it was closed; you can snooze it for an hour, a day or a week, dismiss it, or mark it fixed. The panel opens with one status line ("All checks pass", "<n> things need you", or "Diagnostics itself has a problem", QA-116) and lists findings by code and place, those that need you first; a finding another one caused is listed under its cause (QA-115). The finding's page shows its place, state and counts, its code's explanation in three parts (what happened, why it matters, what to do), a matching known issue with its fix and state (QA-119), what changed (step 3), its fixes and other actions (step 4) and its newest occurrences. The 136 explanation pages ship with the suite, are read with no network and are checked by a test against written wording rules (QA-111). Findings, occurrences, error outcomes and events are kept 90 days and at most 100 MB; an open finding's evidence is kept outside that pruning, under 50 MB, until 14 days after it is verified fixed (QA-105). A card shows Diagnostics' own health (QA-117).

**What plan DF offers that they lack.** A plain-words page for every code, on this PC, tested; known issues with states; a finding that causes others holds them under itself; findings that need you are sorted first and counted in one line, with no score; Diagnostics reports its own drops, failed writes and late detectors; open findings keep their evidence past the store's cap. Nothing in it needs a service: Windows' solutions come from Microsoft's service, and Sentry's pages from a Sentry server.

**What they offer that plan DF lacks.**
- **The finding id where you can copy it.** A Sentry issue carries a short id, the one a commit or pull request names to resolve it. On this branch the panel shows no finding id: this comparison found no place in `FindingDetail.qml` or `FindingsList.qml` that shows `F-<id>` as text. The id is in the bundle's `finding.json` and in the `diagnostics.findings` answer, so writing a `Fixes: F-<id>` trailer (QA-114) means opening a bundle or calling the tool.
- **A spread across occurrences.** Sentry shows, for an issue, how its events spread over each tag (an OS version, a release). Plan DF keeps each occurrence's environment record (the bundle shows them) and shows the "what changed" diff of the first occurrence, but no spread across occurrences.
- **Snoozing until it happens again.** Sentry can archive an issue until it happens a number of times or gets worse; plan DF's snooze ends only at a time.
- **Merging.** Sentry can merge two issues by hand. Plan DF groups by code and place only (QA-125 leaves out AI grouping; manual merging isn't decided either way).
- **Errors you can see the code of.** Sentry and the IDE show the stack trace; plan DF shows codes and messages, and stacks come with plan 6a's dumps.

## Step 3: what changed

**Windows Reliability Monitor.** Its point is correlation: the stability chart and each day's report put the installs, removals, updates and driver changes of that day beside its failures, so a change in stability can be traced to a day and a change. It compares days, not runs: nothing names the last time the failing program worked.

**Sentry.** An issue shows the first and last release it was seen in, and suspect commits: commits of the release that changed the files in the stack trace. Tags on events (OS, release, custom tags) show what the failing events share. There is no field-by-field comparison with the last run that worked.

**JetBrains IDEs.** The documentation read names no "what changed" view. The internal-errors dialog points to the plugin an error comes from, when it comes from one.

**Plan DF.** At each core start and each job, the suite records its build and each app's, Windows' build, the graphics driver, ComfyUI's version and its node packs, the PyTorch and CUDA build, Git and git-lfs, each model file's SHA-256 and one hash per setting; an equal record is stored once (QA-110). A finding's page shows what differs between the record of its first occurrence and that of the newest earlier run of the same kind that ended without it, field by field ("The suite's version changed: 0.4.0 → 0.5.0" in the grab); a setting is named by its key, never its value. A known issue matches on the same fields (a driver or engine version).

**What plan DF offers that they lack.** A diff per finding against the last run of the same kind that worked, down to a node pack, a model file's hash or a setting, kept on this PC, with no value of a setting stored.

**What they offer that plan DF lacks.** Reliability Monitor's view over days: a chart that shows when stability changed across every program on the PC, with every install beside it. Plan 6a's event viewer brings a day strip (QA-123); the record of changes outside the suite's fields isn't planned. Sentry's suspect commits name code that changed; for plan DF, the build in the record names the commit, and a commit list between two builds isn't shown.

## Step 4: a fix and its undo

**Windows Reliability Monitor and Windows Error Reporting.** A check for solutions asks Microsoft's service whether a fix is known and shows it when there is one; the rest is yours to do. Nothing is run by a button and nothing is undone.

**Sentry.** A fix is code: you mark an issue resolved (now, in the next release, in a named release, or from a commit or pull request that names its short id, resolved once a release holds it). An event after that marks the issue regressed. Seer can propose a code change and open a pull request. Nothing runs on the user's PC.

**JetBrains IDEs.** Repair IDE runs a fixed sequence of repairs (refresh the file system, rescan the indexes, reopen the project, drop shared indexes, rebuild the indexes), asking after each whether everything works now; Invalidate Caches and Restart comes after it. The errors dialog can disable the plugin that caused an error. The documentation read names no undo beyond turning the plugin on again.

**Plan DF.** A fix is a working button where it is safe and can be undone (QA-112). The fixes on this branch: "Put the orphan back" (runs at once, can be undone), "Move the orphan to the trash" (asks first, can be undone from the trash), "Remove the stale lock" and "Restart the core" (ask first), "Run the check again" and "Show the job" (safe), and the four `workspace.doctor` offers (ask first). A fix that asks shows the confirmation window, naming what it will do, and runs only on Approve; once it has run the page says what it did and offers "Undo: <fix>" while it can be undone. A fix with no safe button is the page's "what to do". The fix lifecycle (QA-114): a fix is claimed by a button, by "Mark as fixed" or by a build whose commits carry `Fixes: F-<id>`; it is verifying until its detector or check passes again, or until the operation that failed has run 5 times without it in builds that hold the fix; an occurrence after a claim says the finding came back after that fix. Nothing is verified fixed by time alone.

**What plan DF offers that they lack.** Fixes that run on this PC from the finding's page, ask first when they delete, install or touch security, and can be undone; a fix that is verified by the detector that found the problem, not only claimed. Sentry's "resolved" is a claim until an event says otherwise; Windows and the IDE have no fix state.

**What they offer that plan DF lacks.**
- **A guided repair.** Repair IDE's sequence, with "does it work now?" after each step, fits a problem with no single known cause. Plan DF's fixes are one button per finding.
- **Disable the cause.** The IDE disables the plugin an error came from; plan DF's matching safe mode for ComfyUI's node packs comes with plan 6a (QA-123).
- **Noted, not from a product:** plan DF's page offers "Undo" for a fix run, but none for "Mark as fixed" or "Dismiss" (an occurrence reopens such a finding as came back). The documentation read for the products doesn't say how each undoes its own states, so this is a question, not a gap against them.

## Step 5: the notification

**Windows Error Reporting.** When Microsoft's service knows a solution, Windows shows it to you; a setting sets how often it reminds you to check for solutions to queued reports. The documentation read says nothing more about notifications.

**Sentry.** Alert rules decide what notifies: a new issue, an issue that comes back or escalates, an assignment, or a count past a threshold, through the integrations set up (chat, issue trackers, webhooks), with a throttling setting. Archiving pauses an issue's alerts until it gets worse. The alerts page names no notification on the user's desktop.

**JetBrains IDEs.** Errors show as a red indicator in the status bar and as balloons; the Notifications tool window keeps them, with a red dot for errors. Each notification group can be a balloon that fades, a sticky balloon, or no balloon, with or without a sound. With automatic reporting on, the error and freeze reports of plugins that report through JetBrains Marketplace are sent with no dialog.

**Plan DF.** A Windows notification goes out only for a finding that needs you and is new or came back, in its own category, "Diagnostics", on by default (QA-115). One per finding and change of state, never one per occurrence. A finding caused by another is held back by its cause's notification. At most one in 10 minutes; held findings are looked at again when the cap ends, and several make one "<n> things need you" notification. A disk about to fill or a store that can't write passes the cap. APP-146's rules hold: nothing while a suite window is in front, quiet while fullscreen. The title says whether the finding is new or came back; the body is the first part of its explanation page; the tag is the finding id, so its next notification replaces its last. Qt and QML warnings never notify.

**What plan DF offers that they lack.** Quiet by rule rather than by setting: only what needs you, once per change of state, held back by its cause, capped, with an exception for work about to be lost, and nothing while you are looking at the suite.

**What they offer that plan DF lacks.**
- **A click that leads to the problem.** In the IDE's Notifications tool window an error links to a dialog or tool window with its details. The Diagnostics notification on this branch carries no link (`launch: None` in `crates/lil-core/src/interchange/notify.rs`), where the suite's job notifications open their job; clicking it doesn't open the finding.
- **Your own rules.** Sentry and the IDE let you choose per group or per rule whether and how it notifies. Plan DF has the one category's switch, and the finding's snooze and dismiss.

## Step 6: a bundle and its preview

**Windows Error Reporting.** A report gathers its parameters, dumps and files and sends them to Microsoft when its settings allow; when more data is asked for, Windows asks you for permission. There is no bundle to hand to someone else.

**Sentry.** Each event carries its context, breadcrumbs and attachments, and goes to the Sentry server, not to a file you hand on. Removing personal data happens in code before sending (a `before_send` hook) and on the server (on by default: values that look like card numbers, and keys or values with words such as password, secret or token, plus fields you add, and finer rules of your own). An option holds every upload until the user consents. The documentation read shows the user no preview of what is sent or removed.

**JetBrains IDEs.** Help | Collect Logs and Diagnostic Data makes a zip of the logs and other diagnostic data, to attach to a support request or a bug report; large files go through the vendor's upload service. The documentation read describes no preview and no removal of names. The internal-errors dialog lets you review an error's details and attachments before reporting it.

**Plan DF.** "Export diagnostics bundle" builds a preview first (QA-120, QA-121, PDF-R17): every file with its size and what was removed from it, each removed span marked in the file's text, a count per kind (paths, model file names, account names and the rest), a box that searches the whole bundle for any text you type, and lines that differ in the full form marked. The save step offers the full form (every name and what each job was given) only when you tick it, warns when the folder is synced to the cloud by another program and that a bundle on a public issue can be downloaded by anyone, and says the removal is best effort. Nothing is written outside the diagnostics folder until Save; Discard removes the preview. The bundle holds Diagnostics' health first, versions, redacted settings, recent errors, a hardware snapshot, the engines' status and environment, the logs, and, when made from a finding, its occurrences one by one with their records, "what changed" and known issue, and every process's logs for the time around them. The shareable form never holds a job's arguments. Nothing is sent: you hand the file on (ARCH-122).

**What plan DF offers that they lack.** A preview of every file before anything is saved, showing what was removed and where, with a search for your own words; a shareable form by default and a full form only by name; a warning about where the file is going. None of the three shows the user what was removed.

**What they offer that plan DF lacks.**
- **Sending.** Windows and Sentry send without a file to carry; the IDE has an upload service. Plan DF sends nothing, by decision (QA-085, ARCH-122); the issue draft for the public tracker is reserved for later (QA-123).
- **Dumps and thread stacks in the bundle.** All three attach a dump or thread dumps; plan DF's bundle has none until plan 6a.
- **A bundle from the finding you are looking at.** The core makes a bundle from a finding (`diagnostics.bundle` with `finding`), with the incident's logs and occurrences. The panel's "Export diagnostics bundle" sends no finding, and the finding's page has no bundle button, so from the panel a bundle never holds `finding.json` or the incident's time; an agent calling the tool can ask for one.

## The comparison in short

| Step | Plan DF leads on | The products lead on |
|---|---|---|
| A failure happening | Coded failures from every part, detectors for problems before they fail, checks of the setup | Crashes of the program itself, with dumps (plan 6a); changes made outside the suite |
| The finding and its page | Plain pages on this PC, known issues, causes, needs-you first, Diagnostics' own health | The finding id shown; spread across occurrences; snooze until it happens again; manual merge |
| What changed | A per-finding diff against the last run that worked | Reliability Monitor's day view with every install |
| A fix and its undo | Working fix buttons with undo, verified by the detector | Repair IDE's guided sequence; disabling the cause (plan 6a) |
| The notification | Only what needs you, once, held by its cause, capped | A click that opens the problem; per-rule settings |
| A bundle and its preview | The redaction preview, two forms, where it is going | Sending; dumps; a bundle from the finding on the page |

## Gaps: questions for you, and proposed backlog rows

Each gap is a question first. Where you say yes, it becomes a row in the roadmap's backlog table (`docs/superpowers/plans/2026-10-12-roadmap.md`, the `| Id | Verdict | Target | Note |` table), with the next free id given when it is added; the rows below are written in that table's form, without an id, for that step. Nothing is started before you answer.

1. **Show the finding id.** Should the finding's page show its `F-<id>`, with a way to copy it, so a commit can name it in `Fixes: F-<id>`?
2. **A notification that opens the finding.** Should clicking a Diagnostics notification open Diagnostics at that finding, as a job's notification opens its job?
3. **A bundle from the finding on the page.** Should the finding's page have "Export a bundle for this finding", so the bundle holds its occurrences and the logs of its time (QA-120's "incident's time")?
4. **The suite's own crashes before plan 6a.** Plan 6a brings crash dumps. Until then, should a diagnostics check read the crashes and hangs Windows has already recorded for the suite's own programs on this PC (a local read, nothing sent) and open a finding for each, or should this wait for plan 6a?
5. **Snooze until it happens again.** Should snooze also offer "until it happens again N times", as Sentry's archive does, or is a time enough?
6. **Undo of "Mark as fixed" and "Dismiss".** Should the finding's page offer an undo for these two, as it does for fixes?
7. **A guided repair.** For a problem with no single known cause (a workspace that won't open, an engine that won't start), should there be a repair sequence that asks "does it work now?" after each step, as Repair IDE does? This would be a feature plan's choice; this comparison only names it.
8. **Spread across occurrences.** Should a finding's page show how its occurrences spread over a few fields of the environment record (driver, ComfyUI version, the suite's build)? Plan 6a's comparison of a kind's failed jobs with its successful ones (QA-123) may answer this; the question is whether that is enough.

Proposed rows, for the gaps you say yes to (the target is a proposal for you to change):

| Id | Verdict | Target | Note |
|---|---|---|---|
| (when added) | proposed | the next Diagnostics change, or 6a | **The finding id on the page:** the finding's page shows `F-<id>` with a copy button, for `Fixes:` trailers (QA-114). |
| (when added) | proposed | 6a | **A Diagnostics notification opens its finding:** the toast's launch opens Diagnostics at the finding, as a job's toast opens its job (QA-115). |
| (when added) | proposed | the next Diagnostics change, or 6a | **A bundle from the finding:** an export button on the finding's page passes `finding`, so the bundle holds its occurrences and the incident's logs (QA-120). |
| (when added) | proposed | before 6a, or 6a | **Windows' record of the suite's crashes:** a diagnostics check reads the crashes and hangs Windows recorded for the suite's programs, on this PC only, and opens a finding for each (ARCH-120 brings the dumps). |
| (when added) | proposed | 6a | **Snooze until it happens again:** a snooze that ends after N more occurrences as well as at a time (QA-113). |
| (when added) | proposed | 6a | **Undo of a claim or a dismissal:** "Mark as fixed" and "Dismiss" can be undone from the finding's page (QA-114). |
| (when added) | proposed | a feature plan, by its writer | **Guided repair:** a sequence of safe fixes for a problem with no single cause, asking after each whether it works now (QA-112). |
| (when added) | proposed | 6a, with the comparison of failed and successful jobs | **Spread across occurrences:** a finding's page shows how its occurrences spread over a few environment-record fields (QA-110). |

## Sources

All checked on 2026-12-21.

Windows Reliability Monitor and Windows Error Reporting:
- Use Reliability Monitor to Troubleshoot (written for Windows Vista and Windows Server 2008; the page was last updated 2023-09-05): https://learn.microsoft.com/en-us/previous-versions/windows/it-pro/windows-vista/cc749583(v=ws.10)
- perfmon (`/rel` starts Reliability Monitor): https://learn.microsoft.com/windows-server/administration/windows-commands/perfmon
- Compatibility and Reliability (the Reliability Analysis Component and its WMI interface): https://learn.microsoft.com/windows/win32/win7devguide/compatibility-and-reliability
- About WER: https://learn.microsoft.com/en-us/windows/win32/wer/about-wer
- WER Settings (archive and queue sizes, reminders): https://learn.microsoft.com/windows/win32/wer/wer-settings
- Collecting User-Mode Dumps: https://learn.microsoft.com/windows/win32/wer/collecting-user-mode-dumps
- On a current Windows 11 build, the reliability WMI classes (`Win32_ReliabilityRecords`, `Win32_ReliabilityStabilityMetrics`) and `perfmon.exe` are present: checked by reading the classes' schema, not their records.

Sentry:
- Issue states and triage: https://docs.sentry.io/product/issues/states-triage/
- Event grouping: https://docs.sentry.io/concepts/data-management/event-grouping/
- Issue details: https://docs.sentry.io/product/issues/issue-details/
- Associate commits (resolving from a commit): https://docs.sentry.io/product/releases/associate-commits/
- Alerts: https://docs.sentry.io/product/alerts/
- Native SDK: https://docs.sentry.io/platforms/native/
- Native SDK options (database path, cache, hooks, consent): https://docs.sentry.io/platforms/native/configuration/options/
- Native SDK app hangs: https://docs.sentry.io/platforms/native/app-hangs/
- Native SDK enriching events: https://docs.sentry.io/platforms/native/enriching-events/
- Scrubbing sensitive data: https://docs.sentry.io/security-legal-pii/scrubbing/
- Server-side data scrubbing: https://docs.sentry.io/security-legal-pii/scrubbing/server-side-scrubbing/
- Seer: https://docs.sentry.io/product/ai-in-sentry/seer/
- Self-hosted Sentry (requirements and licence): https://develop.sentry.dev/self-hosted/

JetBrains IDEs:
- IDE infrastructure (the fatal-errors dialog and the status-bar indicator): https://plugins.jetbrains.com/docs/intellij/ide-infrastructure.html
- Error reporting through JetBrains Marketplace (the internal-errors dialog, freeze reports): https://plugins.jetbrains.com/docs/marketplace/error-handler.html
- Repair IDE: https://www.jetbrains.com/help/idea/repair-ide.html
- Notifications: https://www.jetbrains.com/help/idea/notifications.html
- The IDE does not respond (automatic thread dumps): https://www.jetbrains.com/help/go/performance-issues-ide-does-not-respond.html
- Report performance issues (uploads): https://www.jetbrains.com/help/go/reporting-performance-issues.html
- Support and assistance (Collect Logs and Diagnostic Data): https://www.jetbrains.com/help/webstorm/getting-help.html
