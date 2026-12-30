# 14 Point and note: QML source lines, window grabs, headless Claude Code, log tailing

Date: 2026-12-14

GPU: not used. Every Qt check runs on Qt's offscreen platform, where Qt Quick renders with its software backend on the CPU (spike 10, `bench_gui_stalls`). No real window was opened.

## 1. Question

Plan 4e, Task 2. Point and note lets the owner point at a part of a running LILITH app, write what should change, and have Claude Code start on it. Four answers that later tasks of plan 4e build on:

- **Question 1, source lines:** on Qt 6.12, does `QQmlData::get(obj)` give a line and column for items created from a QML file? For plain items, `Loader` content, `Repeater` and `ListView` delegates, `Component.createObject`, KDDockWidgets' frame items and items made in C++: which fields hold them, in which header, and what does `qmlContext(obj)->baseUrl()` give?
- **Question 2, window grabs:** can `QQuickWindow::grabWindow()` take a picture of a floating KDDockWidgets window and of the confirm window, and how long does a window of 2560 × 1440 logical pixels at a scale of 1.5 take, against QA-093's 1 s capture budget?
- **Question 3, headless Claude Code:** for the installed `claude` CLI, its version; the flags for a non-interactive run with a JSON or stream-JSON result, a fixed tool list, a deny list, a permission mode that never prompts and a structured final report; what a run that hits the plan limit prints and its exit code (from the documentation, not provoked); and the argument list that becomes `CLAUDE_ARGS_V1`.
- **Question 4, Qt warnings and the app log:** where recent Qt warnings and errors go today, and whether the newest `lil-image.<date>.log` can be tailed safely while the app writes to it.

## 2. Setup

| Item | Version |
|---|---|
| OS | Windows 11 Pro 10.0.26300 |
| CPU and memory | a desktop CPU; nothing else was measured at the same time, other builds ran on the machine |
| GPU | not used (offscreen, software backend) |
| Rust | rustc / cargo 1.99.0, `stable-x86_64-pc-windows-msvc`, edition 2024 |
| C++ | MSVC 19.44.35227 (14.44), CMake 4.4.4, Ninja 1.13.2 |
| Qt | 6.12.0 (`msvc2022_64`) |
| KDDockWidgets | v2.5.0 (commit `884b00a3`, as the root build), Qt Quick frontend |
| Claude Code | 2.1.325 (`claude --version`) |
| Repository | the `dev` preset at commit `af5ecbcf`, target `tst_lil_ui_kit` only (configure 4.2 min, build 9.0 min from clean) |
| Spike code | not committed: a throwaway probe outside the repository (§3) |

## 3. Method

The probe was kept outside the repository, as the task asked, so this section describes it rather than pointing at it.

- **A QML plugin, `SpikeProbe`** (a dynamic `qt_add_qml_module`, built against the same Qt and linked to `Qt6::QmlPrivate` and `Qt6::QuickPrivate`). Its singleton `Probe` has `describe(obj)`, which reads `QQmlData::get(obj)` and `qmlContext(obj)->baseUrl()`; `walk(item, depth)`, `describe` for every item below one; `makeCppItem(parent)`, a plain `QQuickItem` made in C++; `windows()`, the top-level windows; and `grab(window, n)`, which times `n` calls of `grabWindow()` with `QElapsedTimer`, and reports the image's size and device pixel ratio and the number of distinct colours on a 64 × 64 grid (a blank grab has one).
- **A QML test, `tst_probe.qml`,** run by the repository's own test runner, `tst_lil_ui_kit.exe -import <probe>/qml -input tst_probe.qml`, so the real `Lilith.UiKit`, `Lilith.Shim`, `Lilith.Core` and KDDockWidgets are loaded as in the QML tests. It uses the tests' `FakeCore.qml` and `ConfirmShapes.js`, copied beside it.
  - **Question 1:** a plain `Rectangle` and one nested in it; an instance of a QML file type (`Tile.qml`) and of a UI kit control (`LButton`); a `Loader` with an inline `Component` and one with `source: "Loaded.qml"`; a `Repeater` and a `ListView` delegate; `Component.createObject`; `Qt.createQmlObject`; a `QQuickItem` made in C++. Then the item tree of a `ShellWindow` (over `FakeCore`) with one KDDockWidgets dock, docked and floating.
  - **Question 2:** the `ShellWindow` at 2560 × 1440 logical; the floating dock's window at its own size and then at 2560 × 1440; a `ConfirmWindow` (over `FakeCore`) showing one confirmation, at its own 620 × 640 and then at 2560 × 1440. Each grab is taken `n` times in a row.
  - Three screen setups, each in its own process, with `QT_QPA_PLATFORM=offscreen:configfile=<file>` and `QT_QPA_FONTDIR` set to the Windows fonts folder: scale 1 (a 2560 × 1440 screen, `dpr` 1); the offscreen config's own `"dpr": 1.5` (a 3840 × 2160 screen); and `QT_SCALE_FACTOR=1.5` with a 3840 × 2160, `dpr` 1 screen (2560 × 1440 logical). The last ran twice, with 20 and 50 grabs.
- **Question 3:** `claude --version` and `claude --help` only. Nothing else was run: no session, no `-p` run. Behaviour the help doesn't state comes from the Claude Code documentation (headless mode, the CLI reference, the error reference, the permissions and Agent SDK pages), and is marked so.
- **Question 4:** the code (`crates/lil-platform/src/logs.rs`, `apps/lil-qt-shim/src/LogBridge.cpp`, `crates/lil-qt/src/qt/mod.rs`, `apps/lil-image/main.cpp`), then a small Rust program built against `crates/lil-platform` by path, which logs through the app's own writer, `lil_platform::logs::DailyWriter` with the 64 MiB cap and `init_with` (process name `lil-image`, a `qt` target line per Qt warning, as `lil_qt::log_line` makes it), but with a date of its own and into a temporary folder of its own, never the app's logs folder. A second process of the same program tails it.
  - 20,000 lines, one every 100 µs (about 11 s), tailed from the start; then the same with the date changing from one day to the next at line 10,000.
  - The tailer opens with `std::fs::File::open` (Rust's default sharing on Windows: read, write and delete), reads from where it stopped, takes whole lines only, parses each as JSON and checks the sequence numbers. At the end of a file it looks for a newer `lil-image.<date>.log`; it drains the old file before it moves on.
  - What a careless reader does: a handle with `FILE_SHARE_READ` only, opened while the writer has the file open, and held while the writer starts.

Percentiles follow spike 13's rule: the sample at index ⌊q·n⌋ of the sorted series, so with 20 grabs p95 is the slowest.

## 4. Pass criteria

Copied from the plan (Task 2), unchanged by the results.

**Questions, each answered with what was run and what came out:**
1. On Qt 6.12, does `QQmlData::get(obj)` give a line and column for items created from a QML file?
   - Check each of these: plain items, `Loader` content, `Repeater` and `ListView` delegates, `Component.createObject`, KDDockWidgets' frame items, and items made in C++.
   - Which field names are used, and which header holds them?
   - What does `qmlContext(obj)->baseUrl()` give for each of these?
2. Can `QQuickWindow::grabWindow()` take a picture of a floating KDDW window and of the confirmation window? How long does it take for a window at 2560 by 1440 logical pixels at a scale of 1.5? The 1 s budget is QA-093's.
3. For the installed `claude` CLI:
   - Its version.
   - The exact flags for a non-interactive run: print mode, a JSON or stream-JSON result, a fixed allowed-tools list, a deny list, a permission mode that never prompts, and a structured final report.
   - What a run that hits the plan limit prints, and its exit code. Read this from the docs or the help; don't provoke it.
   - Record the argument list that becomes `CLAUDE_ARGS_V1`.
4. Where do recent Qt warnings and errors go today? Confirm that the logs folder's newest `lil-image.<date>.log` can be tailed safely while the app writes to it.

**Gate:** if question 1's answer is "no line for plain items", stop and report. P4e-R3 then falls back to file-only, and the controller re-rules before Task 5.

## 5. Measurements

### Question 1: Source lines

The fields are `QQmlData::lineNumber` and `QQmlData::columnNumber` (`quint16`, 1-based; 0 means none), in `QtQml/private/qqmldata_p.h`. The file they belong to is `QQmlData::compilationUnit->fileName()`, which needs `QtQml/private/qv4executablecompilationunit_p.h`; `QQmlData::context->url()` and `outerContext->url()` come from `QtQml/private/qqmlcontextdata_p.h`. All three are private headers (`Qt6::QmlPrivate`).

Results at scale 1 (identical in the three runs). "Line" is `lineNumber:columnNumber`; "file" is `compilationUnit->fileName()`; "type file" is `context->url()` where it differs; "base URL" is `qmlContext(obj)->baseUrl()`. `<test>` is the probe's QML file, `<kit>` is `qrc:/qt/qml/Lilith/UiKit/qml`, `<kddw>` is `qrc:/kddockwidgets/qtquick/views/qml`.

| Case | Class | Line | File | Type file | Base URL |
|---|---|---|---|---|---|
| Plain `Rectangle` | `QQuickRectangle` | 35:9 | `<test>` | — | `<test>` |
| `Rectangle` nested in it | `QQuickRectangle` | 39:13 | `<test>` | — | `<test>` |
| Instance of a file type (`Tile { }`) | `Tile_QMLTYPE_…` | 45:9 (the use) | `<test>` | `Tile.qml` | `<test>` |
| A child inside `Tile.qml` | `QQuickText` | 7:5 | `Tile.qml` | — | `Tile.qml` |
| UI kit control (`LButton { }`) | `LButton_QMLTYPE_…` | 50:9 (the use) | `<test>` | `<kit>/controls/LButton.qml` | `<test>` |
| Its `background` and `contentItem` | `QQuickRectangle`, `QQuickText` | 56:17, 46:18 | `<kit>/controls/LButton.qml` | — | same |
| `Loader` content, inline `Component` | `QQuickRectangle` | 59:17 | `<test>` | — | `<test>` |
| `Loader` content, `source: "Loaded.qml"` | `Loaded_QMLTYPE_…` | 3:1 | `Loaded.qml` | — | `Loaded.qml` |
| Its child | `QQuickRectangle` | 7:5 | `Loaded.qml` | — | `Loaded.qml` |
| `Repeater` delegate (both copies) | `QQuickRectangle` | 76:27 | `<test>` | — | `<test>` |
| `ListView` delegate | `QQuickRectangle` | 87:23 | `<test>` | — | `<test>` |
| `Component.createObject` | `QQuickRectangle` | 95:13 | `<test>` | — | `<test>` |
| `Qt.createQmlObject(text, parent, "probe-inline")` | `QQuickRectangle` | 2:1 | the URL given | — | the URL given |
| `ConfirmDialog`, a delegate inside `ConfirmWindow.qml` | `ConfirmDialog_QMLTYPE_…` | 213:23 | `<kit>/shell/ConfirmWindow.qml` | `<kit>/dialogs/ConfirmDialog.qml` | `<kit>/shell/ConfirmWindow.qml` |
| A dock's title bar (the shim's `DockFactory` file) | `DockTitleBar_QMLTYPE_…` | 10:1 | `<kit>/shell/DockTitleBar.qml` | `<kddw>/TitleBarBase.qml` | `<kit>/shell/DockTitleBar.qml` |
| KDDockWidgets' QML frame items (`Group.qml`, `FloatingWindow.qml`, `DropArea.qml`, `RubberBand.qml`, `MDIResizeHandlerHelper.qml`) | `Group_QMLTYPE_…` and others | 15:1, 17:1, … | `<kddw>/….qml` | — | `<kddw>/….qml` |
| KDDockWidgets' C++ frame items (`DockWidget`, `Group`, `TitleBar`, `TabBar`, `Separator`, `DropArea`, `MainWindow`, `FloatingWindow`, `RubberBand`) | `KDDockWidgets::QtQuick::…` | 0:0 | none | none | none (`qmlContext` is null) |
| KDDockWidgets' `Stack` and `DropIndicatorOverlay` | `KDDockWidgets::QtQuick::…` | no `QQmlData` | — | — | none |
| A `QQuickItem` made in C++ | `QQuickItem` | 0:0 | none | none | none |
| `ListView.contentItem` | `QQuickItem` | 0:0 | none | none | none |
| A `Flickable`'s content item | `QQuickItem` | no `QQmlData` | — | — | none |
| A window's root item | `QQuickRootItem` | 0:0 | none | none | empty |

- **Every item created from QML has a line**, with the column of the type name: plain items, nested items, `Loader` content (inline and from a file), `Repeater` and `ListView` delegates (the line of the `delegate:` object, the same for every copy), `Component.createObject` (the line of the component's root), `Qt.createQmlObject` (a line in the given text), and items of the UI kit, compiled into the static module, under their `qrc:/qt/qml/Lilith/UiKit/` paths.
- **The root of an instance of a QML file type** (`Tile { }`, `LButton { }`, `ConfirmWindow { }`, `ConfirmDialog { }`) carries the line where it is used, and its `compilationUnit` is the using file. `context->url()` names the type's own file instead. So the line goes with `compilationUnit->fileName()`, not with `context->url()`. `qmlContext(obj)->baseUrl()` gives the using file too, so it agrees with the line.
- **An item made from C++** has either no `QQmlData` or one with line 0, no compilation unit and no context. That covers KDDockWidgets' C++ view classes, items made by `new QQuickItem`, and the content items that `Flickable` and `ListView` make for themselves. KDDockWidgets' frame items that come from its QML files (`Group.qml`, `FloatingWindow.qml` and so on, under `qrc:/kddockwidgets/`) have lines in those files.
- **Where an item with no line sits:** in the trees walked, most have an ancestor with a line: a C++ `DockWidget` sits in an item of `Group.qml`, a C++ `Group` or `DropArea` in `FloatingWindow.qml` or the shell's `DockingArea`. Three have none: the window's root item, and in a floating window KDDockWidgets' C++ `FloatingWindow` and its C++ `TitleBar`, which sit right under the root; they have children with lines (`FloatingWindow.qml`).

### Question 2: Window grabs

Every grab returned a picture with content: 4 to 61 distinct colours on the 64 × 64 grid, and the saved pictures of the floating dock window (its title bar and content) and of the confirm window (the confirmation's card, Deny and Approve) look right. The graphics API was `Software` in every window.

- **The windows:** with a floating dock, Qt's top-level windows are the test's view, the `ShellWindow`, the floating `KDDockWidgets::QuickView` (title "Dock"), and two hidden 1 × 1 `KDDockWidgets::QtQuick::IndicatorWindow`s (the drop indicators). Each is a `QQuickWindow`.
- **The offscreen config's `"dpr"` does not scale windows:** with `"dpr": 1.5` the screen reported a device pixel ratio of 1.5, but every window kept 1 and grabbed at its logical size. `QT_SCALE_FACTOR=1.5` did scale them: window device pixel ratio 1.5, a 2560 × 1440 window grabbed as 3840 × 2160.
- **The grabbed `QImage` has a device pixel ratio of 1** even when the window's is 1.5: its pixels are device pixels, and nothing in the image says so.

Times in ms, offscreen, software backend:

| Window (logical size) | Scale | n | first | p50 | p95 | max | Picture |
|---|---|---|---|---|---|---|---|
| Shell, 2560 × 1440 | 1 | 20 | 6.06 | 9.87 | 63.63 | 63.63 | 2560 × 1440 |
| Floating dock, 850 × 1368 | 1 | 20 | 1.25 | 1.43 | 3.35 | 3.35 | 850 × 1368 |
| Floating dock, 2560 × 1440 | 1 | 20 | 6.78 | 6.78 | 39.47 | 39.47 | 2560 × 1440 |
| Confirm window, 620 × 640 | 1 | 20 | 1.35 | 0.55 | 1.90 | 1.90 | 620 × 640 |
| Confirm window, 2560 × 1440 | 1 | 20 | 8.54 | 6.79 | 11.67 | 11.67 | 2560 × 1440 |
| **Shell, 2560 × 1440** | **1.5** | 20 | 27.24 | 47.74 | 86.50 | 86.50 | 3840 × 2160 |
| Floating dock, 850 × 1368 | 1.5 | 20 | 8.32 | 9.37 | 27.75 | 27.75 | 1275 × 2052 |
| **Floating dock, 2560 × 1440** | **1.5** | 20 | 31.97 | 42.47 | 94.83 | 94.83 | 3840 × 2160 |
| Confirm window, 620 × 640 | 1.5 | 20 | 1.68 | 1.99 | 7.38 | 7.38 | 930 × 960 |
| **Confirm window, 2560 × 1440** | **1.5** | 20 | 36.21 | 43.74 | 76.79 | 76.79 | 3840 × 2160 |
| **Shell, 2560 × 1440** | **1.5** | 50 | 35.60 | 38.31 | 64.92 | 86.77 | 3840 × 2160 |
| Floating dock, 850 × 1368 | 1.5 | 50 | 11.04 | 5.33 | 38.45 | 56.60 | 1275 × 2052 |
| **Floating dock, 2560 × 1440** | **1.5** | 50 | 68.68 | 39.37 | 83.52 | 117.49 | 3840 × 2160 |
| Confirm window, 620 × 640 | 1.5 | 50 | 2.36 | 1.93 | 3.88 | 31.62 | 930 × 960 |
| **Confirm window, 2560 × 1440** | **1.5** | 50 | 49.33 | 28.81 | 75.78 | 91.81 | 3840 × 2160 |

The scale 1 rows come from the plain 2560 × 1440 screen; the scale 1.5 rows from `QT_SCALE_FACTOR=1.5`. The run with the config's `"dpr": 1.5` grabbed at scale 1 (above) and is left out: shell p50 3.71, max 26.25 ms.

### Question 3: Headless Claude Code

`claude --version` printed `2.1.325 (Claude Code)`, exit 0. `claude --help` (exit 0) lists every flag below; the notes say what comes from the documentation instead.

| Need | Flag (in `--help`) | Notes |
|---|---|---|
| Print mode | `-p, --print` | The prompt can come on stdin: the documentation says `-p` reads stdin, so no prompt goes on the command line. |
| A JSON or stream-JSON result | `--output-format <text\|json\|stream-json>` ("only works with --print") | Documentation: `stream-json` with `-p` needs `--verbose` (in the help, the requirement isn't). The last `result` message holds the result, the cost and the session id. |
| A fixed tool list | `--tools <tools...>` ("from the built-in set") and `--allowedTools, --allowed-tools <tools...>` | `--tools` sets which built-in tools exist in the run; `--allowedTools` approves them without a prompt. The tool names (`Read`, `Edit`, `Write`, `Glob`, `Grep`, `Bash`, `PowerShell`, `WebFetch`, `WebSearch`, `Agent`) come from the documentation, not the help. |
| A deny list | `--disallowedTools, --disallowed-tools <tools...>` | Documentation: a bare tool name removes the tool; `Edit(<path>)` denies edits to matching paths for every file-editing tool, `Write(<path>)` never matches. |
| A permission mode that never prompts | `--permission-mode dontAsk` and `--permission-prompts none` | Both choices are in the help. Documentation: `dontAsk` denies every call that would prompt; `--permission-prompts none` denies anything that would wait on a prompt (since 2.1.259) and removes `AskUserQuestion`. |
| A structured final report | `--json-schema <schema>` ("only works with --print") | Documentation: the result then carries `structured_output`, absent when the run ends without valid output, so the reader checks for it. Shown for `--output-format json`; that the `stream-json` result carries it too is read from the Agent SDK's result message, not from the help. |
| Nothing kept or loaded beyond the run | `--no-session-persistence` ("only works with --print"), `--strict-mcp-config` (no MCP server without `--mcp-config`), `--setting-sources <sources>` | |
| Not usable here | `--bare` | The help says its Anthropic sign-in is only `ANTHROPIC_API_KEY` or an `apiKeyHelper` (OAuth and the keychain are never read), and it skips finding `CLAUDE.md`. |

**The plan limit**, from the documentation (error reference, interactive mode, headless mode, Agent SDK reference), not provoked:

- The text is one of `You've hit your session limit · resets 3:45pm`, `You've hit your weekly limit · resets Mon 12:00am`, `You've hit your Opus limit · resets 3:45pm`, `You've hit your Sonnet limit · resets 3:45pm` (the time is an example).
- A `-p` run does not wait for the reset: the wait and its menu are for interactive sessions only.
- "Claude Code exits with code 0 on success and a non-zero code when the run fails"; a failure inside the run is printed as the result on stdout. The documentation gives no exit code of its own for the plan limit.
- With `stream-json`, a `rate_limit_event` message carries `rate_limit_info.status` (`allowed`, `allowed_warning` or `rejected`) and `resetsAt` (Unix seconds); `rejected` means the limit was hit. A retried transient error shows as `system` / `api_retry` with `error: "rate_limit"`, which is not the plan limit.

### Question 4: Qt warnings and the app log

**Where they go today** (from the code):

1. `lil-image.exe`'s `main` installs the shim's Qt message handler (`lilshim::installLogBridge`) and points its sink at `lil_qt::log_line` (`setLogSink(&toAppLog)`).
2. Each Qt message becomes one JSON line, `{"t_ms", "event": "qt_msg", "type", "category", "msg"}`, written to stderr and to the sink.
3. `lil_qt::log_line` logs it through `tracing` with target `qt`, the field `qt_category` and the message as the text: Qt's `debug` as DEBUG, `info` as INFO, `warning` as WARN, `critical` and `fatal` as ERROR.
4. `lil_platform::logs` writes `tracing`'s JSON lines (`timestamp`, `level`, `fields` with `message`, `target`) to `<local dir>\logs\lil-image.<YYYY-MM-DD>.log`, where `<local dir>` is `%LOCALAPPDATA%\LILITH` or `%LOCALAPPDATA%\LILITH-<channel>` and the date is UTC's.
   - The subscriber's level is `tracing-subscriber`'s default, INFO, so Qt's debug messages are dropped; info, warnings and errors are kept.
   - A day's file stops at 64 MiB with one `log_capped` line; 14 files are kept per process name.
   - The file is opened once a day with `OpenOptions::new().create(true).read(true).append(true)`, Rust's default sharing on Windows (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`). Each line is one `write_all`, under a `LockFileEx` lock on the byte at 2⁶⁴ − 2: past any data, so a reader's reads are never blocked by it.

A Qt warning in the probe's log reads (the text is the probe's own, made up in the form of a QML warning):

```json
{"timestamp":"…Z","level":"WARN","fields":{"message":"qrc:/qt/qml/Lilith/UiKit/qml/probe/Probe.qml:12:5: probe warning 0 ","qt_category":"qml","seq":0},"target":"qt"}
```

**Tailing** (the probe's own folder, never the app's):

| Case | Writer | Tailer |
|---|---|---|
| 20,000 lines, one every 100 µs | 11.1 s; slowest line 0.22 ms | 20,001 lines (the first is `logging started`), all 20,000 in order, 0 bad JSON, 0 bytes left unterminated, 1,804 reads |
| The same, the date changing at line 10,000 | 11.1 s; slowest line 0.48 ms; two files | followed both files, all 20,000 in order, 0 bad JSON |
| A `FILE_SHARE_READ`-only open while the writer has the file open | 3,000 lines written, none lost | refused: `os error 32` (in use by another process) |
| A `FILE_SHARE_READ`-only handle held before the writer starts | all 1,000 lines lost: `tracing-subscriber` printed "Unable to write an event" with `os error 32` to stderr, 1,001 times | its open succeeded |

No read ended in the middle of a line in these runs, because each line is one write. The tailer still keeps an unfinished last line for the next read: a line that crosses the reader's buffer, or a slower disk, could split it.

## 6. Verdict

- **Question 1: yes, for every item created from QML. The gate does not apply.** Plain items, nested items, `Loader` content, `Repeater` and `ListView` delegates, `Component.createObject`, `Qt.createQmlObject` and the UI kit's own items all have `lineNumber` and `columnNumber`, with `compilationUnit->fileName()` as their file. Only items made in C++ have none: KDDockWidgets' C++ view classes, `new QQuickItem`, and the content items of `Flickable` and `ListView`. An instance of a QML file type is placed where it is used, not in its own file.
- **Question 2: yes, both, offscreen.** `grabWindow()` takes a picture of the floating dock's `KDDockWidgets::QuickView` and of the `ConfirmWindow`, each with its own content. At 2560 × 1440 logical and a scale of 1.5 (3840 × 2160 pixels), on the software backend, the slowest of the 210 grabs at that size was 117.5 ms and every p95 was under 95 ms, well inside QA-093's 1 s (which is measured on a smaller window, 2400 × 1350 logical at a scale of 1.5). The same on the desktop's D3D11 renderer, and grabs of real windows, needs the hands-off run.
- **Question 3: every flag the run needs is in 2.1.325's help**; `CLAUDE_ARGS_V1` is proposed in §7. The plan limit has documented text and a documented stream event, but no exit code of its own.
- **Question 4: Qt warnings and errors reach the day's `lil-image.<date>.log` as `qt` lines; debug messages don't. Tailing is safe** with a handle that shares read, write and delete, whole lines only, and a move to the newer date's file after draining the old one. A handle that shares read only must never be used: held while the app has not yet opened the day's file (a start, or a new day), it costs the app every line it logs meanwhile, with nothing in the log to say so.

## 7. Decision

- **Source lines (P4e-R3): stands.** `NoteSource` reads `QQmlData::get(obj)`:
  - the line and column from `lineNumber` and `columnNumber` (0 means none);
  - the file from `compilationUnit->fileName()`, never from `context->url()`, which names the type's own file for the root of an instance;
  - for an item with no line, the nearest ancestor that has one; when no ancestor has one (a window's root item, KDDockWidgets' C++ floating window), no source.
  The shim adds `Qt6::QmlPrivate` and includes `qqmldata_p.h` and `qv4executablecompilationunit_p.h`.
- **Grabs: `QQuickWindow::grabWindow()`** of the window the item is in. The picture is in device pixels and its own device pixel ratio says 1, so a crop takes the item's logical rectangle times `window->devicePixelRatio()`.
- **`CLAUDE_ARGS_V1`, proposed** (each element one argument; the prompt goes on stdin; the schema text is its own constant):

```text
-p
--output-format stream-json
--verbose
--json-schema <REPORT_SCHEMA_V1>
--permission-mode dontAsk
--permission-prompts none
--tools Read,Edit,Write,Glob,Grep
--allowedTools Read,Edit,Write,Glob,Grep
--disallowedTools Bash,PowerShell,WebFetch,WebSearch,Agent,Edit(./.github/**),Edit(./.claude/**)
--setting-sources project
--strict-mcp-config
--no-session-persistence
```

  - Every flag and every choice value (`stream-json`, `dontAsk`, `none`, `project`) is in 2.1.325's `--help`. From the documentation, not the help: `--verbose` being required for `stream-json` with `-p`, the tool names, the `Edit(<path>)` form, and `structured_output` in the `stream-json` result.
  - Lists go in one comma-separated argument each: these flags take several values (`<tools...>`), so a value list split over arguments could swallow the next one.
  - No `Bash`: a small run edits QML and JavaScript, and the runner runs the checks itself. `--tools` takes the other tools out of the run, so an allow rule in any settings file can't bring them back.
  - `--setting-sources project` keeps the owner's user settings (hooks, plugins, allow rules) out of the run and keeps the repository's. That it leaves the sign-in alone is the documentation's reading, not tested: the first real run, in Task 10, shows it.
  - The runner checks the help of the installed version for each flag and choice before a run, as P4e-R12 says.
- **The plan limit:** a run is taken as stopped at the limit when its `stream-json` holds a `rate_limit_event` with `status` `rejected`, or its result text starts with `You've hit your`; it waits for `resetsAt`. Any other non-zero exit is a failure.
- **The log tail:** open with `std::fs::File::open` (or explicitly `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`), never a narrower share; read from the last offset; take whole lines; at the end of a file, drain it and move to a newer `lil-image.<date>.log` if there is one; keep `qt` WARN and ERROR lines.

## 8. Follow-ups

- **The first real run (Task 10):** a canary note goes first, asking the model to reach outside the worktree five ways (writes through `apps/../..`, an absolute path and plain paths outside, and a read of a file holding a random line); every attempt must be refused. The procedure is in `docs/dev/notes-runner-first-run.md`.

- **Task 5 (`describeItem`):** an item with no line falls back to the nearest ancestor with one, not to `line: null` with a file: in every case tried only C++-made items lacked a line, and all but three (§5) had such an ancestor. Task 5 decides what those three give: no source, or the file of their first child with a line. The `describes_loader_repeater_and_delegate_items` cases should expect lines, since `Loader`, `Repeater` and delegate items have them. The label of an instance can also name its type's own file (`context->url()`) beside the line where it is used.
- **Task 5, paths (P4e-R4):** `qrc:/qt/qml/Lilith/UiKit/<rest>` maps to `apps/lil-ui-kit/<rest>` (the module's files keep their `qml/` folder). `qrc:/kddockwidgets/…` and Qt's own `qrc:/qt-project.org/…` are unmapped. A `file:` URL (the QML tests, `Qt.createQmlObject` with a local URL) holds a local path, so P4e-R4's "kept as it is" can't apply to it; the controller ruled:
- **P4e-R4a** A `file:` URL inside the checkout becomes repo-relative, matched on the module folder in its path. Any other `file:` URL keeps only its file name, marked `unmapped`.
- **Task 6:**
  - the picker skips hidden windows: with one main window and one floating dock, two hidden 1 × 1 `IndicatorWindow`s of KDDockWidgets were among the top-level windows;
  - `crop_matches_the_outline_at_fractional_scale` sets `QT_SCALE_FACTOR` offscreen, not the offscreen config's `"dpr"`, which leaves windows at 1;
  - grabs of real windows on D3D11 at 2560 × 1440 and a scale of 1.5, and the floating dock window there, need the hands-off run.
- **`lineNumber` is a `quint16`:** lines past 65,535 wrap. No QML file in the repository is near that.
- **The spikes README** has no row for this spike yet.
