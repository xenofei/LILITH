# 13 Browse panels: the grid and the first page

Date: 2026-12-04

GPU: not used. Every check but S0.5 runs on Qt's offscreen platform, where Qt Quick renders with its software backend on the CPU (spike 10, `bench_gui_stalls`).

## 1. Question

Plan 4c, Task 0. Before the browse-and-review panels are built, measure the grid they stand on: a `GridView` of 10,000 rows fed by a Rust list model, tiles drawn as OD-16 chose, thumbnails as `file:` URLs of 256 px PNGs, on the offscreen platform. Tasks 10, 11, 14 and 25 use the settings and the answers; Task 14 pins P4c-R23's number.

- **S0.1 First page (APP-138, P4c-R23):** how long from choosing a source with 10,000 assets to the frame that shows the first page's tiles, with canned pages; and how long the parse of one 200-row page takes in Rust (the Global Constraints' 4 ms line for moving the parse off the GUI thread).
- **S0.2 Scroll (APP-135, APP-038, `gui_stall_p99_ms`):** the GUI thread's stalls at p99 while flicking through 10,000 rows, at tile sizes 96 and 256, with `reuseItems` on and off, and `cacheBuffer` 0 and one screen. Which settings do the panels use?
- **S0.3 Thumbnails (APP-038, P4c-R14):** does `Image { asynchronous: true; sourceSize }` on `file:` URLs show 200 tiles' pictures quickly, what does memory do after scrolling the whole list, and does the offscreen platform need a backend setting for images?
- **S0.4 Keys (P4c-R16, APP-143):** does a key handler on a panel root inside a KDDockWidgets dock receive `P`, `Space` and `1` only when no text field in the panel has focus, and what does a focused `LButton` do with `Space`?
- **S0.5 Drag (P4c-R19, APP-069):** `QDrag::exec` from QML through the shim while the stall watchdog runs: must the watchdog be paused?

## 2. Setup

| Item | Version |
|---|---|
| OS | Windows 11 Pro 10.0.26300 (UBR 9974) |
| CPU and memory | a desktop CPU with 32 logical processors |
| GPU | not used (offscreen, software backend); S0.5 runs on the desktop's display |
| Rust | rustc / cargo 1.99.0, `stable-x86_64-pc-windows-msvc`, edition 2024 |
| C++ | MSVC 19.44.35227 (14.44), CMake 4.4.4, Ninja 1.13.2 |
| Qt | 6.12.0 (`msvc2022_64`) |
| KDDockWidgets | v2.5.0 (commit `884b00a3`, as the root build), Qt Quick frontend |
| cxx-qt | 0.10.0 (cxx-qt-cmake commit `64e63f56`, as the root build) |
| Crates | `serde` 1.0.229, `serde_json` 1.0.154 (the workspace's); `spikes/browse-panels/rust/Cargo.lock` committed |
| PowerShell | 7.7.0 |
| Spike code | `spikes/browse-panels/` (the commit is in §5) |

## 3. Method

`spikes/browse-panels/` is a standalone CMake project outside the `dev` preset, as `spikes/app-shell/` is. It builds one program, `browse_panels_spike.exe`, from `. spikes/toolchain/env.ps1`:

- **`rust/`**, the crate `browse_panels_bridge` (cxx-qt 0.10.0, QML module `BrowseBridge`): `AssetModel`, a `QAbstractListModel` over canned `assets.query` pages. It makes the 50 pages of a 10,000-asset source once, as the core would send them (`{assets: [AssetSummary], next_cursor, total, facets}`, 200 rows a page, the first with facets), and parses a page with `serde_json` into its rows when the source is chosen (page 1) and on `fetchMore` (the next page). Each parse is timed in Rust.
- **The UI kit's own files** (`Theme.qml`, `LBadge`, `LButton`, `LTextField`, `CoreGate.js`) are compiled into a `Lilith.UiKit` module of the spike from `apps/lil-ui-kit/qml/`, unchanged.
- **The shim's own watchdog:** `apps/lil-qt-shim/src/StallWatchdog.cpp` and `LogBridge.cpp` are compiled, unchanged, into the spike's shim DLL beside its drag code, so S0.5 runs the app's watchdog (a 20 ms coarse heartbeat; a stall over 50 ms is logged as `gui_stall`, one over 250 ms also gets `gui_stall_stack`).
- **`qml/GridSpike.qml`:** the grid. A tile is OD-16's: the picture with the status badge top left, the version bottom left and the counters (runs waiting, open notes) top right, the name underneath; `Image { asynchronous: true; sourceSize }` on a `file:` URL; role and name for the accessibility rule. The grid fills the 1280 × 800 offscreen screen's window (more tiles in view than a docked panel has, so the figures lean pessimistic).
- **Thumbnails:** 10,000 generated 256 px PNGs, one per asset, in a folder under the system temporary folder, made before any timed run (so "already in the cache" holds) and removed at the end.
- **The measures** use the clock and the 4 ms precise heartbeat of the QML benches' `BenchProbe` (`apps/lil-ui-kit/tests/main.cpp`): the heartbeat's lateness is the GUI-thread stall figure that `gui_stall_p99_ms` bounds, and the frame interval is the time between `frameSwapped`.

Each check runs in a process of its own under `QT_QPA_PLATFORM=offscreen:configfile=apps/lil-ui-kit/tests/offscreen-screen.json`, started by `run-spike.ps1` with a time limit, its process tree stopped at the end. Raw JSON goes to `spikes/browse-panels/results/` and is not committed (`spikes/README.md` rule 3).

```powershell
pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1                  # build, S0.1 to S0.4
pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -Only S0.3,S0.4  # some checks
pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -Drag            # S0.5, only under the hands-off pop-up
```

- **S0.1:** the model starts empty (no source). A run chooses the source: it takes the time, parses page 1 and resets the model; the run ends at the first `frameSwapped` after which every tile in view of the first page exists with its name and badges. Thumbnails are not waited for (they are recorded). One untimed run first (recorded apart), then 20 timed runs, the model emptied and a few frames left between runs. The Rust parse of one 200-row page is timed on its own, 100 times.
- **S0.2:** 8 runs, one process each: tile size 96 and 256 × `reuseItems` on and off × `cacheBuffer` 0 and one screen (the grid's height). After 3 s of idle measure, the grid scrolls from the top through all 10,000 rows at a steady speed, every frame, so the list passes in about 60 s; the model fetches the next page (a Rust parse on the GUI thread) when the view is within two screens of its loaded end. Recorded per run: the heartbeat's lateness (n, p50, p95, p99, max), the frame interval, the watchdog's `gui_stall` count, delegates made and reused, the pages' parse times.
- **S0.3:** with the settings S0.2 chose, at tile size 96 in a window large enough for 200 tiles in view: the time from choosing a page to every one of its 200 pictures shown (`Image.Ready` and the next frame), 20 runs on 20 different pages (so no picture is in Qt's pixmap cache). Then, at tile size 256, the process's working set and private bytes before and after scrolling through the whole list, and after a further 5 s. The backend question: whether a picture is shown with no backend setting (a pixel of the window's grab against the PNG's colour), and which graphics API the window reports.
- **S0.4:** a KDDockWidgets `DockingArea` with two docks; the first's panel root has a key handler (as P4c-R16's `ScopeKeys` would) and holds an `LTextField`, an `LButton` and the grid; the second dock's root records keys too. Keys are sent as real key events to the window (`QTest::keyClick`). With focus on the grid, on the panel root, on the text field and on the button, each of `P`, `Space` and `1` is sent; recorded: what the handler got, what the field got, whether the button was clicked, and whether the other dock got anything.
- **S0.5:** a real window, so only under the hands-off pop-up (`tools/sandbox/hands-off.ps1`), never `lil-image.exe`. The program shows its own window only, with a tile and a drop target. It starts each drag itself: a thread moves the mouse onto the tile, presses, moves to the target and releases (`SendInput`); the tile's press-and-move calls `QDrag::exec` through the shim. The payload is offered lazily: a `QMimeData` whose `retrieveData` is asked for the file URL and waits a set delay first (0, 50 and 500 ms, one drag each). The app's watchdog runs throughout; the run records its `gui_stall` and `gui_stall_stack` events against the times of `QDrag::exec` and of each `retrieveData` call. A hard limit of 60 s stops the process tree.

## 4. Pass criteria

Copied from the plan (Task 0) before anything ran.

**Scope.** Measure before building: a `GridView` of 10,000 rows fed by a Rust list model, tiles drawn as in OD-16, thumbnails as `file:` URLs of 256 px PNGs, on the offscreen platform.
- S0.1 First page: P4c-R23's measure, p95 of 20 runs, with canned pages (the core's own share is P4b-R23's, already measured). It also times the parse of one 200-row page in Rust.
- S0.2 Scroll: GUI-thread stalls at p99 while flicking through 10,000 rows at tile sizes 96 and 256; with `reuseItems` on and off; with `cacheBuffer` 0 and one screen.
- S0.3 Thumbnails: `Image { asynchronous: true; sourceSize }` on `file:` URLs, 200 on screen: time to all shown; memory after scrolling the whole list; whether the offscreen platform needs a backend setting for images.
- S0.4 Keys: a key handler on a panel root inside a KDDW dock receives `P`, `Space` and `1` only when no text field in the panel has focus; record what a focused `LButton` does with `Space`.
- S0.5 Drag: `QDrag::exec` from QML through the shim while the stall watchdog runs; record whether the watchdog must be paused.

**Produces:** `docs/spikes/13-browse-panels.md` with the numbers, the chosen `GridView` settings, and a yes or no on each of S0.3–S0.5. Tasks 10, 11, 14 and 25 use the settings and the answers; Task 14 pins P4c-R23's number. **Stop** and tell the owner if S0.1's p95 is above 70 ms, or S0.2's p99 is above 16 ms with every setting tried.

P4c-R23's measure: from the moment a source with 10,000 assets is chosen to the frame in which the first page's tiles (200 rows, those in view created) are shown with their names and badges, not counting the wait for the core's answer (canned pages), with thumbnails already in the cache, on the offscreen platform, p95 of 20 runs. The app's share is 90 ms (`asset_browser_first_page_10000_ms = 90`). The Global Constraints add: no GUI-thread stall over 16 ms at p99 (`gui_stall_p99_ms`) while the grid scrolls, and a model moves its JSON parse off the GUI thread only if the parse of a 200-row page is over 4 ms.

## 5. Measurements

## 6. Verdict

## 7. Decision

## 8. Follow-ups
