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
| Spike code | `spikes/browse-panels/`, committed with these results (`spike 13: browse-panels results …`). The measuring files (`GridSpike.qml`, `Tile.qml`, `Probe.*`, `rust/`) have not changed since commit `426809ec`, made minutes after the S0.1 to S0.3 runs. `run-spike.ps1` changed afterwards (every run now sets `QML_DISABLE_DISK_CACHE=1`), and so did the drag harness (`main.cpp`'s drag path, `DragDriver.*`, `DragSpike.qml`; §3) |

## 3. Method

This section was revised after the Step 1 commit to match what ran: the fetch distance, the `configfile` form, S0.3's memory method, the S0.5 self-test, S0.5's safety checks from the task review, and S0.5's timing and one `QDrag::exec` per drag after the first, incomplete drag run; after the audit, the second page's eager fetch (S0.1), S0.3's thumbnail offset, and the drag harness's stricter checks. §4 is unchanged.

`spikes/browse-panels/` is a standalone CMake project outside the `dev` preset, as `spikes/app-shell/` is. It builds one program, `browse_panels_spike.exe`, from `. spikes/toolchain/env.ps1`:

- **`rust/`**, the crate `browse_panels_bridge` (cxx-qt 0.10.0, QML module `BrowseBridge`): `AssetModel`, a `QAbstractListModel` over canned `assets.query` pages. It makes the 50 pages of a 10,000-asset source once, as the core would send them (`{assets: [AssetSummary], next_cursor, total, facets}`, 200 rows a page, the first with facets), and parses a page with `serde_json` into its rows when the source is chosen (page 1) and on `fetchMore` (the next page). Each parse is timed in Rust.
- **The UI kit's own files** (`Theme.qml`, `LBadge`, `LButton`, `LTextField`, `CoreGate.js`) are compiled into a `Lilith.UiKit` module of the spike from `apps/lil-ui-kit/qml/`, unchanged.
- **The shim's own watchdog:** `apps/lil-qt-shim/src/StallWatchdog.cpp` and `LogBridge.cpp` are compiled, unchanged, into the spike's shim DLL beside its drag code, so S0.5 runs the app's watchdog (a 20 ms coarse heartbeat; a stall over 50 ms is logged as `gui_stall`, one over 250 ms also gets `gui_stall_stack`).
- **`qml/GridSpike.qml`:** the grid. A tile is OD-16's: the picture with the status badge top left, the version bottom left and the counters (runs waiting, open notes) top right, the name underneath; `Image { asynchronous: true; sourceSize }` on a `file:` URL; role and name for the accessibility rule. The grid fills the 1280 × 800 offscreen screen's window (more tiles in view than a docked panel has, so the figures lean pessimistic).
- **Thumbnails:** 10,000 generated 256 px PNGs, one per asset, in a folder under the system temporary folder, made before any timed run (so "already in the cache" holds) and removed at the end.
- **The measures** use the clock and the 4 ms precise heartbeat of the QML benches' `BenchProbe` (`apps/lil-ui-kit/tests/main.cpp`): the heartbeat's lateness is the GUI-thread stall figure that `gui_stall_p99_ms` bounds, and the frame interval is the time between `frameSwapped`.

Each check runs in a process of its own under `QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json` with `apps/lil-ui-kit/tests/` as its working folder (the QML benches' 1280 × 800 screen; a path with a drive letter breaks the platform argument), started by `run-spike.ps1` with a time limit, its process tree stopped at the end. Raw JSON goes to `spikes/browse-panels/results/` and is not committed (`spikes/README.md` rule 3).

```powershell
pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1                  # build, S0.1 to S0.4
pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -Only S0.3,S0.4  # some checks
pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -Drag            # S0.5; the script shows the hands-off pop-up itself
```

- **S0.1:** the model starts empty (no source). A run chooses the source: it takes the time, parses page 1 and resets the model; the run ends at the first `frameSwapped` after which every tile in view of the first page exists with its name and badges. Thumbnails are not waited for (they are recorded). One untimed run first (recorded apart), then 20 timed runs, the model emptied and a few frames left between runs. The Rust parse of one 200-row page is timed on its own, 100 times.
  - The reset also fetches page 2: the view asks for more rows inside `endResetModel`, so the span includes page 2's parse (about 0.3 ms) and a 200-row insert. This is inferred from the counters (S0.2's runs parse 50 pages but count 48 fetches, because the counter is zeroed after the reset), not from Qt's source. `chooseSource` therefore returns page 2's parse time, not page 1's; the figures below use the separate 100-parse timing instead. Task 10's model will see the same eager fetch on every source change.
- **S0.2:** 8 runs, one process each: tile size 96 and 256 × `reuseItems` on and off × `cacheBuffer` 0 and one screen (the grid's height). After 3 s of idle measure, the grid scrolls from the top through all 10,000 rows at a steady speed, every frame, so the list passes in about 60 s; the model fetches the next page (a Rust parse on the GUI thread) when the view is within three screens of its loaded end. Recorded per run: the heartbeat's lateness (n, p50, p95, p99, max), the frame interval, the watchdog's `gui_stall` count, delegates made and reused, the pages' parse times.
- **S0.3:** with the settings S0.2 chose, at tile size 96 in a window large enough for 200 tiles in view: the time from choosing a page to every one of its 200 pictures shown (`Image.Ready` and the next frame), 20 runs, each showing model page 1 with a different thumbnail offset (so each run's pictures are other files, and none is in Qt's pixmap cache). Then, at tile sizes 256 and 96 in the 1280 × 800 window, the process's working set and private bytes before and after scrolling through the whole list (60 s, as S0.2), after a further 5 s, and after a garbage collection. The backend question: whether a picture is shown with no backend setting (a pixel of the window's grab against the PNG's colour), and which graphics API the window reports.
- **S0.4:** a KDDockWidgets `DockingArea` with two docks; the first's panel root has a key handler (as P4c-R16's `ScopeKeys` would) and holds an `LTextField`, an `LButton` and the grid; the second dock's root records keys too. Keys are sent as real key events to the window (`QTest::keyClick`). With focus on the grid, on the panel root, on the text field and on the button, each of `P`, `Space` and `1` is sent; recorded: what the handler got, what the field got, whether the button was clicked, and whether the other dock got anything.
- **S0.5:** a real window, so only under the hands-off pop-up (`tools/sandbox/hands-off.ps1`), which `run-spike.ps1 -Drag` shows itself (10 s of warning; no input at all if it is not on screen within 30 s); never `lil-image.exe`. The program shows its own window only, with a tile and a drop target. It starts each drag itself: a thread moves the mouse onto the tile, presses, moves to the target and releases (`SendInput`); the tile's press-and-move calls `QDrag::exec` through the shim, once per drag. After the first three steps of the move (the drag's start) the thread holds still for twice the delay plus 300 ms, since Qt asks the payload for its data as the drag starts, then finishes the move and hovers 400 ms over the target before the release. Just before each press it checks that the left button is up, that the cursor is within 2 px of the tile's centre, that the spike's window is the root window under the tile and under the drop target, and that it is visible and not minimised; during the move and every hold, a cursor more than 8 px from the last injected point cancels the drag and releases the button at once. Either failure ends the run as incomplete. A button-up is sent only for the driver's own press, Escape only into the spike's own window.
  - After the audit: every end that is not the planned drop (a moved cursor, the 12 s stuck timer, the hard limit) cancels before it releases, in this order: Qt's `QDrag::cancel()` on the GUI thread, Escape if the spike's window has the foreground, then the button-up. Just before the drop's release the driver checks again that the cursor is in place and that the root window under the drop point is still the spike's own; if not, it takes the cancel path. The program refuses to drag unless it is given the pop-up's state file and the pop-up's `<file>.shown` marker exists. It is given the script's process id and ends itself, as at the hard limit, when that process is gone (checked about every 250 ms), so it cannot outlive a script killed from outside. The script releases the left button only if it had to stop the program from outside.
  - The valid drag run in §5 ran on the harness before the audit's changes: there the stuck timer and the hard limit released before Escape, the drop point was not checked again, and there was no state file or parent watch. Neither of those paths triggered in that run.
  - Limits of the harness as committed:
    - The cancel is queued to the GUI thread. While that thread is held in a slow `retrieveData` (the 50 and 500 ms drags) the cancel cannot run before the button-up 30 ms later, and Escape is seen no sooner. If the cursor is moved in that window, the release can still drop the file URL on whatever is under the cursor. Before the drag is run again, the driver must wait (with a cap) for the queued cancel to have run before it releases.
    - A kill of the program from outside that the script did not make leaves the left button down: the script releases it only after its own stops.
    - The pop-up's process is not watched during the run: if it ends after it was shown, the run goes on.
  - The drop target is in the same process; a drop onto another program, where OLE asks for the data when that program chooses, is not covered. The payload is offered lazily: a `QMimeData` whose `retrieveData` is asked for the file URL and waits a set delay first (0, 50 and 500 ms, one drag each). The app's watchdog runs throughout; the run records its `gui_stall` and `gui_stall_stack` events against the times of `QDrag::exec` and of each `retrieveData` call. A hard limit of 60 s stops the process tree. An offscreen self-test (`-Only S0.5self`) runs the same analysis with no drag: `retrieveData` is asked directly with each delay, to check that the watchdog's events are matched to the right spans; it also checks the per-drag bookkeeping (one `QDrag::exec`, one record and one step to the next delay per drag) with made-up event orders. Since the audit it also runs, offscreen and with no input, the harness guards that need none: the parent watch with a live parent (no effect) and with a parent that has exited (the program ends itself, exit 5), and `--mode drag` without the state file, with it but no `.shown` (both refused, exit 6) and with both but offscreen (refused, exit 3). The cancel order, the check at the drop and the `leftDown` check before the press need real input; the two runs on this harness recorded in §5 tried them, as far as stated there.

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

S0.1 to S0.4 and S0.5's self-test ran on 2026-12-04 from a normal, non-elevated shell, with the desktop in light use and nothing else measured at the same time: `pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -NoBuild -KeepThumbs -Only S0.1,S0.2` (9.6 min), then `pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -NoBuild -Only S0.3,S0.4,S0.5self` (2.8 min, thumbnails removed at the end). In every run the platform was `offscreen`, the graphics API `software`, frames were rendered on the GUI thread, and none of `QT_QUICK_BACKEND`, `QSG_RHI_BACKEND` or `QSG_RENDER_LOOP` was set. Raw data: `spikes/browse-panels/results/` (raw output kept privately). After the task review's changes to the drag harness, S0.4 and the self-test were run again offscreen (`-Only S0.4,S0.5self`), with the same results; after the audit's changes again, with the same results and the new harness checks passing (5 of 5).

Times are in ms. A series' percentile is the sample at index ⌊q·n⌋ of the sorted series (the probe's rule), so with 20 runs p95 and p99 are both the slowest run; for S0.1 and S0.3 the nearest-rank p95 (the 19th of 20) is given beside it.

### S0.1 First page

The window is 1280 × 800 and the grid fills it. At 96 px there are 11 columns, 66 tiles in view and 77 made. At 256 px there are 4 columns, 12 tiles in view and 15 made. Page 1 is 126,102 bytes of JSON.

The `cacheBuffer`-one-screen rows at 96 px are not like for like. With reuse off, 154 tiles were made inside the span in 19 of the 20 timed runs. With reuse on, 77 were made in every run, and the buffer's tiles were made asynchronously after the frame (the logs show `DelegateModel::cancel: index out range` at each later `clear()`). So the 87.05 ms row includes twice the tile creation of its reuse-on neighbour (52.90 ms), which explains most of the difference. The untimed first run of the reuse-off, `cacheBuffer` 0 series also made 154.

| Tile, `reuseItems`, `cacheBuffer` | n | p50 | p95 | p99 | max | p95 nearest rank | untimed first run | all pictures shown, p95 |
|---|---|---|---|---|---|---|---|---|
| 96 px, on, 0 | 20 | 35.11 | 52.37 | 52.37 | 52.37 | 42.00 | 40.0 | 98.5 |
| 96 px, on, one screen | 20 | 49.06 | 52.90 | 52.90 | 52.90 | 52.72 | 42.2 | 160.5 |
| **96 px, off, 0** | 20 | 47.22 | 50.62 | 50.62 | 50.62 | 50.16 | 63.3 | 90.0 |
| 96 px, off, one screen | 20 | 72.38 | 87.05 | 87.05 | 87.05 | 86.43 | 66.8 | 99.6 |
| 256 px, on, 0 | 20 | 8.26 | 10.43 | 10.43 | 10.43 | 10.35 | 11.4 | 21.1 |
| 256 px, on, one screen | 20 | 10.09 | 16.30 | 16.30 | 16.30 | 10.76 | 10.8 | 22.6 |
| **256 px, off, 0** | 20 | 9.83 | 10.32 | 10.32 | 10.32 | 10.21 | 17.9 | 22.1 |
| 256 px, off, one screen | 20 | 16.89 | 18.56 | 18.56 | 18.56 | 18.23 | 16.7 | 25.2 |

The settings S0.2 chose are in bold.

- **Where the time goes:** most of a run is the model's reset. `endResetModel` makes the tiles in view synchronously (and fetches page 2, §3). Choosing the source (parse, reset and tile creation) has a p50 of 35.7 ms at 96 px and 8.1 ms at 256 px with reuse off and `cacheBuffer` 0, over the timed runs. The rest is the first frame.
- **The parse of one 200-row page in Rust**, 100 times in each of the 8 processes: p50 0.23 to 0.24, p95 0.23 to 0.25, p99 and max 0.29 to 0.38. That is far under the Global Constraints' 4 ms.
- **A step in run order.** In 7 of the 8 series the time steps up by about 30 to 40 % at about the 7th timed run and stays there. For example, 96 px with reuse off and `cacheBuffer` 0 goes from 34 to 38 ms in runs 1 to 6 to 39 to 51 ms in runs 7 to 20 (all but run 9, at 39.2, between 45 and 51), and its synchronous choose time from 26 to 29 ms to 31 to 38 ms. The eighth series, 96 px with reuse on and `cacheBuffer` 0, rises only in its last two runs. The work is CPU-side, but the cause is unconfirmed: one candidate is Windows throttling a windowless background process. The p95 comes from the slow part, so it is not optimistic.
- **A second run.** The task review reran the chosen 96 px series offscreen and got p50 51.27 and p95 56.49 ms, with the same step. Its raw data was not kept.
- **With 200 tiles in view** (S0.3's 2240 × 1340 window, 96 px, reuse off, `cacheBuffer` 0), the same measure is: n 20, p50 130.21, p95 161.42, p99 161.42, max 161.42. The nearest-rank p95 is 155.9 and the untimed first run 185.4. Each timed run made 220 tiles (200 in view and a row at the edge) inside the span, and the first run 440. Choosing the source takes p50 86.8 ms of the 130.2 ms: mostly tile creation.

### S0.2 Scroll

Lateness is the 4 ms heartbeat's lateness, the figure `gui_stall_p99_ms` bounds. Its n is lower where the GUI thread is busy, since a late beat is one sample. "Watchdog" is the shim watchdog's `gui_stall` events during the scroll (a stall over 50 ms).

| Tile, `reuseItems`, `cacheBuffer` | lateness n / p50 / p95 / p99 / max | frame interval p50 / p99 / max | render p50 / p99 | sync p99 | watchdog | delegates made / reused |
|---|---|---|---|---|---|---|
| 96 px, on, 0 | 4,798 / 12.93 / 19.08 / 21.80 / 27.73 | 19.11 / 27.84 / 33.44 | 15.69 / 22.53 | 1.16 | 0 | 18 / 9,908 |
| 96 px, on, one screen | 3,761 / 14.86 / 31.08 / 35.27 / 46.57 | 25.91 / 41.04 / 50.60 | 20.30 / 34.18 | 2.58 | 50 | 86 / 9,772 |
| **96 px, off, 0** | 8,294 / 0.00 / 11.29 / **12.67** / 16.07 | 16.48 / 21.75 / 25.30 | 10.41 / 13.52 | 1.05 | 0 | 9,925 / 0 |
| 96 px, off, one screen | 5,761 / 9.61 / 18.03 / 20.60 / 28.50 | 19.97 / 26.76 / 34.37 | 12.95 / 18.61 | 2.18 | 0 | 9,858 / 0 |
| 256 px, on, 0 | 15,003 / 0.00 / 0.58 / 1.07 / 2.73 | 11.12 / 16.83 / 18.47 | 1.20 / 2.41 | 0.51 | 0 | 9 / 9,977 |
| 256 px, on, one screen | 14,995 / 0.00 / 1.09 / 1.72 / 6.54 | 11.85 / 16.93 / 18.96 | 1.61 / 2.97 | 0.74 | 0 | 19 / 9,956 |
| **256 px, off, 0** | 14,999 / 0.00 / 0.53 / **1.17** / 2.92 | 16.02 / 17.80 / 18.50 | 1.10 / 1.64 | 0.56 | 0 | 9,986 / 0 |
| 256 px, off, one screen | 15,001 / 0.00 / 1.03 / 1.86 / 5.60 | 7.08 / 13.56 / 16.59 | 0.52 / 1.63 | 0.56 | 0 | 9,975 / 0 |

- **Every run:** 60.0 s of scroll, 49 fetches (48 counted, plus page 2 fetched inside the reset, §3) and all 10,000 rows loaded. The page parse on a fetch, on the GUI thread, had a p99 of 0.39 to 0.71 ms over 50 parses.
- **Rate:** 167 assets a second at both sizes. That is 2,019 px/s at 96 px, near Qt's default flick cap (`maximumFlickVelocity`, 2,500 px/s per Qt's documentation), and 12,237 px/s at 256 px.
- **A known limit: four times the rate.** The task review ran the same program offscreen a second time at `--seconds 15`: 8,076 px/s, about 667 assets a second, 96 px, `cacheBuffer` 0. The lateness p99 was 25.98 ms with reuse off (max 33.89, render p50 13.77) and 50.21 ms with reuse on (max 57.74, render p50 28.01, 57 watchdog stalls). Both are over 16 ms, and reuse off is still the better of the two. A scroll-bar drag or a touchpad can reach that rate. The raw data of this run was not kept.
- **Idle:** in the 3 s before the scroll, the lateness p99 was 0.72 to 1.07 ms.
- **Working set:** 57 to 78 MiB before the scroll and 75 to 108 MiB after it.
- **The choice:** the pair whose worse p99 over the two sizes is lowest:

| `reuseItems`, `cacheBuffer` | worse p99 over 96 and 256 px |
|---|---|
| on, 0 | 21.80 |
| on, one screen | 35.27 |
| **off, 0** | **12.67** |
| off, one screen | 20.60 |

Chosen: `reuseItems: false`, `cacheBuffer: 0`.

### S0.3 Thumbnails

**200 in view.** Window 2240 × 1340 (20 columns × 10 rows of 96 px tiles), with the settings above. Each run showed model page 1 with a different thumbnail offset, so each run's 200 pictures were other files, read from disk once. Windows' file cache was warm; Qt's pixmap cache was cold. Every run showed all 200, and each made 220 tiles (a row at the edge). The picture time is a measurement; §4 sets no bar for it. All pictures were shown 63 to 88 ms after the first page (median about 75).

| Series | n | p50 | p95 | p99 | max | p95 nearest rank |
|---|---|---|---|---|---|---|
| choose → all 200 pictures shown | 20 | 206.57 | 231.71 | 231.71 | 231.71 | 229.5 |
| choose → first page shown (names and badges) | 20 | 130.21 | 161.42 | 161.42 | 161.42 | 155.9 |

**Memory** (working set / private bytes, MiB), scrolling the whole list in 60 s at the chosen settings. "Before" is the first page with its pictures shown, 1 s later.

| Tile | before | end of the scroll | last screen's pictures shown | 5 s later | after a garbage collection | peak working set |
|---|---|---|---|---|---|---|
| 256 px | 57.9 / 44.9 | 75.1 / 64.2 | 72.2 / 61.4 | 72.2 / 61.4 | 72.2 / 61.5 | 76.0 |
| 96 px | 70.5 / 57.3 | 85.8 / 74.8 | 85.8 / 74.8 | 85.8 / 74.8 | 85.8 / 74.8 | 86.5 |

During the 256 px memory run the heartbeat lateness was p99 1.35 and max 43.31; at 96 px it was p99 13.08 and max 19.41.

**Backend.** No backend setting was made. The window reports the graphics API `software`. The pixel at the first tile's picture centre is `#34f034`, the PNG's own centre colour, and the `Image` is `Ready`.

### S0.4 Keys

The window was active. Keys were sent with `QTest::keyClick`. In every row the other dock got nothing.

| Focus | Key | Panel root's handler got | Text field's text | Button clicks | Focus after |
|---|---|---|---|---|---|
| grid | P | P | | 0 | grid (its current tile) |
| grid | Space | Space | | 0 | grid (its current tile) |
| grid | 1 | 1 | | 0 | grid (its current tile) |
| panel root | P | P | | 0 | panel root |
| panel root | Space | Space | | 0 | panel root |
| panel root | 1 | 1 | | 0 | panel root |
| text field | P | nothing | `p` | 0 | text field |
| text field | Space | nothing | (a space) | 0 | text field |
| text field | 1 | nothing | `1` | 0 | text field |
| button | P | P | | 0 | button |
| button | Space | nothing | | 1 | button |
| button | 1 | 1 | | 0 | button |

### S0.5 Drag

**The drag.** Run on 2026-12-04 under the hands-off pop-up with `pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -NoBuild -Drag`, on the desktop's display: a 3440 × 1440 primary monitor at scale 1 (device pixel ratio 1). The spike's window was 914 × 434 px including its frame, at (113, 113), on top. Three drags, one per delay, each with one `QDrag::exec`. The driver held still for 2 × delay + 300 ms after the drag started (300, 400 and 1,300 ms), then finished the move and hovered 400 ms before the release. The checks before each press and the abort on a moved cursor were in force; neither triggered. The pop-up, the release and the cursor's return worked, and no process was left. Times are on the log bridge's clock (ms since the process started).

| Delay | `QDrag::exec` | result | longest late beat inside it | the three asks for the data (`retrieveData`): start, took | target entered, dropped | watchdog `gui_stall` |
|---|---|---|---|---|---|---|
| 0 ms | 1,339 ms (2,514.1 to 3,853.4) | copy | 32 ms | 2,532.4 (0.006 ms), 2,545.7 (0.005 ms), 3,852.1 (0.005 ms) | yes, yes | none |
| 50 ms | 1,494 ms (5,093.4 to 6,587.5) | copy | 117 ms | 5,109.2 (50.8 ms), 5,160.6 (50.5 ms), 6,536.1 (50.4 ms) | yes, yes | 114 ms (the two start asks), 51 ms (the drop's ask) |
| 500 ms | 2,858 ms (7,823.7 to 10,682.1) | copy | 1,015 ms | 7,839.9 (500.3 ms), 8,340.7 (500.7 ms), 10,180.3 (501.0 ms) | yes, yes | 1,004 ms (the two start asks), 486 ms (the drop's ask; see below) |

- **When Qt asks for the data.** Every ask came on the GUI thread, inside `QDrag::exec`:
  - twice as the drag starts, before the cursor reaches any target: the first ask 16 to 18 ms after `exec` begins, the second as soon as the first returns (13 ms later at 0 ms);
  - once at the drop, when the drop target read the URLs (`drop.urls` took 0.8, 51.0 and 501.4 ms).
  - Each ask blocked for the payload's full delay. Nothing was cached between asks, since the spike's payload makes the URL each time.
- **One stall at 500 ms, not three.** The two start asks run back to back (7,839.9 to 8,841.4 ms) with no beat of the watchdog's 20 ms timer between them, so the watchdog saw one 1,004 ms stall.
  - Its stack, taken while that stall passed 250 ms, runs from the spike's `retrieveData` through Qt Core, Qt's Windows platform plugin (`qwindows`), `combase` and `ole32` back to the shim's `exec`.
  - The drop's ask was logged as a 486 ms `gui_stall` 2 ms after `exec` returned. That was after the analysis had read the log, because the run ends at the last drop, so it is in the log but not in the JSON's per-delay figures or the printed line.
  - The watchdog writes at most one stack a minute (`kDumpEveryMs`), so the 486 ms stall has none.
- **The 0 ms drag.** 1,339 ms inside `QDrag::exec` with no watchdog stall. The GUI thread's longest late beat was 32 ms (2 % of the drag), so Qt's timers kept running inside OLE's drag loop.
- **The first run** (the same day, the same command) was incomplete: `drags run 2/3, drops received 1/3`, exit 1, safely ended.
  - `QDrag::exec` ran twice per drive. OLE takes the button release, so the tile still counted itself pressed, and the next move started a second, empty drag. That moved the run on a delay too early, so the 50 ms drag never ran.
  - At 500 ms nothing entered the drop target: the driver moved and released while the two start asks held the GUI thread for about 1 s.
  - The harness was fixed (one `exec` per drag, the hold after the start) and run again. Its figures agree with the valid run: the two start asks, 500.9 and 500.8 ms, a 1,006 ms stall with the same stack, and a 0 ms drag of 1,031 ms with no stall.
- **Two runs on the audit's harness** (the same day, the same command, the final harness of §3). The table above is still the earlier valid run's.
  - The first was incomplete: `drags run 1/3, drops received 0/3`, exit 1, safely ended. In the 0 ms drag, about 0.6 s after the press, the driver found the cursor more than 8 px from its last injected point and took the cancel path: `QDrag::exec` returned `ignore` after 563 ms, nothing was dropped, the button was released and no process was left. Why the cursor was off the path is not established: a hand on the mouse, or the 8 px check firing by itself.
  - The second, run straight after it, was valid: `drags run 3/3, drops received 3/3`, one `QDrag::exec` per drag, exit 0. Its figures agree with the table: `QDrag::exec` 1,341, 1,496 and 2,873 ms; longest late beats 30, 115 and 1,017 ms; no stall at 0 ms, stalls of 114 and 52 ms at 50 ms, and 1,008 ms (with a stack) at 500 ms; the asks took 50.2 to 50.8 ms and 500.1 to 500.6 ms.
  - Between them, these runs tried with real input the cancel after a moved cursor, the second check at the drop (passed three times) and the left-button check before each press (passed each time). The refusing side of those two checks, and a cancel while the GUI thread is held in a slow ask (§3's limits), were not tried.

The offscreen self-test has no drag: `retrieveData` is asked directly, on the GUI thread, once per delay.

| Delay | `retrieveData` took | GUI thread | heartbeat's late beat in it | watchdog `gui_stall` in it | `gui_stall_stack` |
|---|---|---|---|---|---|
| 0 ms | 0.004 ms | yes | none over 10 ms | none | 0 |
| 50 ms | 50.7 ms | yes | 49 ms | none (the watchdog logs above 50 ms late) | 0 |
| 500 ms | 500.0 ms | yes | 499 ms | 480 ms | 1 |

The payload is a `QVariantList` of one `QUrl`, offered for `text/uri-list`.

## 6. Verdict

- **S0.1 First page: under the stop line at the chosen settings in the 1280 × 800 window; two figures outside that setting and window cross it.**
  - At the chosen settings (`reuseItems` off, `cacheBuffer` 0), p95 is 50.62 ms at 96 px (56.49 ms in the task review's second run) and 10.32 ms at 256 px. The stop line is 70 ms; the app's share in P4c-R23 is 90 ms.
  - Two figures are over the 70 ms line: p95 87.05 ms at a setting not chosen (96 px, reuse off, `cacheBuffer` one screen, which made 154 tiles inside the span, §5), and p95 161.42 ms with 200 tiles in view (a 2240 × 1340 window, the chosen settings). The stop line has no "with every setting tried", and P4c-R23's measure fixes no window size, so the owner heard of both before Task 14 and decided how the budget is pinned (§7).
  - The cost grows with the number of tiles in view, about 0.83 ms a tile on this backend; with 200 in view most of the span is tile creation (choose p50 86.8 of 130.2 ms), which stays on the GUI thread on the desktop too.
  - The shipped watchdog would log a first page over about 55 ms as a `gui_stall`: the 12 stalls in the 96 px reuse-off, one-screen process are 1 setup stall plus 11 first pages (52 to 75 ms), out of 21 runs. The one stall of about 110 ms at about 0.7 s in every S0.1 process is the harness's own setup (it makes the canned pages and times the parse 100 times, synchronously), not a measured span.
  - The parse of one 200-row page has p95 0.25 ms. That is under 4 ms, so the parse stays on the GUI thread.
- **S0.2 Scroll: under the stop line, at 167 assets a second.**
  - With `reuseItems` off and `cacheBuffer` 0, p99 is 12.67 ms at 96 px and 1.17 ms at 256 px, under 16 ms. No watchdog stall.
  - The other three pairs are above 16 ms at 96 px: reuse on with `cacheBuffer` 0 at 21.80, reuse on with one screen at 35.27 (50 watchdog stalls), reuse off with one screen at 20.60.
  - The margin is thin (12.67 against 16 ms) and the spike's tile is lighter than the real one (§7).
  - The rate is 2,019 px/s at 96 px; Qt's default flick cap is 24 % above it and was not measured. At four times the rate (the second offscreen run in §5), both reuse settings are over 16 ms (25.98 and 50.21 ms).
- **S0.3 Thumbnails: measured; memory level after one pass; no backend setting.**
  - The picture time is a measurement with no bar: all 200 at p95 231.71 ms from choosing the page, 63 to 88 ms after the first page (median about 75).
  - Memory: the working set rose 14 to 15 MiB in one pass (14.3 MiB at 256 px, 15.3 MiB at 96 px, the model's 10,000 rows included) and stayed level for 5 s and a garbage collection. A second pass was not run, so whether the rise repeats is not shown.
  - The offscreen platform needs no backend setting for images: the software backend shows the PNG's pixels as they are.
- **S0.4 Keys: yes.**
  - A handler on the panel root inside a KDDW dock receives `P`, `Space` and `1` with the focus on the grid (its current tile) or on the panel root.
  - It receives none of them while the text field has the focus; the text field takes them as text.
  - A focused `LButton` takes `Space` (one click; the handler does not see it) and passes `P` and `1` on to the handler.
  - The other dock never sees the keys.
- **S0.5 Drag: the watchdog need not be paused for `QDrag::exec`; the asks for the data are what it logs.**
  - §4's bar is to record whether the watchdog must be paused. For the drag itself, no: a drag whose data is ready (0 ms) spent 1,339 ms in `QDrag::exec` with no stall and a longest late beat of 32 ms. The evidence is small (§7).
  - The asks for the data are what stall. Qt asks on the GUI thread, inside `exec`, twice as the drag starts and once at the drop, and each ask blocks for as long as the data takes.
  - At 50 ms an ask, the shipped watchdog logged stalls of 114 ms (the two start asks together) and 51 ms. At 500 ms it logged 1,004 ms with a stack and 486 ms. The spike's payload has no cache and waits on every ask, so these are what uncached asks cost, not what P4c-R19's cached route costs.
  - The self-test agrees: a direct 500 ms `retrieveData` is a 480 ms `gui_stall` with a stack, and 0 and 50 ms alone are not logged.

## 7. Decision

- **APP-135, APP-038 (S0.2): the panels' `GridView` uses `reuseItems: false` and `cacheBuffer: 0`.**
  - This is the only pair under `gui_stall_p99_ms` at both tile sizes.
  - The setting is the offscreen bench's, where `gui_stall_p99_ms` is gated. It is untested with the desktop's render thread.
  - Reuse's extra cost is per-frame rendering of the reused tiles on the software backend: render p50 15.69 against 10.41 ms at 96 px (28.01 against 13.77 ms at four times the rate). It is not delegate work, since the tile has no state to reset on reuse. With the desktop's threaded render loop that work leaves the GUI thread, and reuse's saving (fewer tiles made) might then win.
  - The cache buffer adds a screen of tiles to every frame's work.
  - **Limits.** The margin is thin: p99 12.67 against 16 ms at 96 px, with a tile lighter than Task 10's (no rating, label, marks, dimming or tooltip). Tasks 10 and 11 keep Qt's default `maximumFlickVelocity`, 2,500 px/s, which is 24 % above the rate tested (2,019 px/s) and was not measured; at four times the rate p99 is 25.98 ms.
  - The heartbeat's lateness reads a block as up to one period (4 ms) short, and the gate can pass while frames are dropped: at the chosen 96 px setting the frame interval's p99 is 21.75 ms against a lateness p99 of 12.67.
  - Task 14's `bench_gui_stalls` flick runs with the real tile at the kept velocity cap. If that crosses 16 ms, the cap is lowered or these settings are measured again.
  - Tasks 10 and 11 set these two values; a later change re-measures with this spike.
- **P4c-R23 (S0.1): the measure fits under the app's share in the 1280 × 800 window; the owner decided how it is pinned.**
  - In the 1280 × 800 offscreen window at the chosen settings, p95 is 50.62 ms at 96 px (56.49 ms in a second run).
  - Two figures are over the 70 ms stop line: p95 87.05 ms at a setting not chosen (96 px, reuse off, `cacheBuffer` one screen; 154 tiles made inside the span), and p95 161.42 ms with 200 tiles in view (a 2240 × 1340 window at the chosen settings; mostly tile creation, choose p50 86.8 of 130.2 ms, which stays on the GUI thread on the desktop too). The owner was asked how the first-page budget is pinned before Task 14.
  - **Decided by the owner on 2026-12-04:** `asset_browser_first_page_10000_ms` (90 ms) is gated at the 1280 × 800 offscreen screen with the smallest tiles (96 px), and the bench names the tiles in view (here 66 in view, 77 made). The bench also prints, ungated, the time with 200 tiles in view. A large maximised window is a known limit, at about 0.83 ms a tile.
  - Task 14 pins it with the grid filling the panel and 20 timed runs in one process after one untimed run, as here: the run-order step in §5 means fewer runs, or a process per run, would report a different p95.
  - The cost is about 0.83 ms a tile in view ((161.4 − 50.6) / (200 − 66)), so 90 ms is reached at roughly 110 tiles in view.
  - The spike's tile is lighter than the real one: Task 10's tile adds the rating and label under the picture, the marks, dimming and the tooltip. Task 14's own tile will cost more.
- **Global Constraints (S0.1): the JSON parse stays on the GUI thread.** A 200-row page parses in 0.25 ms at p95.
- **APP-038, P4c-R14 (S0.3): thumbnails are `Image { asynchronous: true; sourceSize }` on `file:` URLs, with no backend setting.**
- **P4c-R16, APP-143 (S0.4): `ScopeKeys` on the panel root works inside a KDDW dock as P4c-R16 says.**
  - A focused text field keeps its keys.
  - A focused `LButton` keeps `Space`. The panels treat `Space` on a focused button as the button's, not the panel's.
  - The other dock's result holds by construction: key events go up the focused item's parent chain, which never includes the other dock. A floating dock window and the shell's `Qt.ApplicationShortcut` items were not tested.
- **P4c-R19, APP-069 (S0.5), for Task 25: `QDrag::exec` alone needs no watchdog pause; when the export is made was the owner's choice, decided below.**
  - `QDrag::exec` alone raised no stall: a drag whose data was ready spent 1,339 ms in it with no stall, so the watchdog is not paused for it.
  - That rests on little: two 0 ms drags (1,339 ms in the valid run, 1,031 ms in the incomplete first run, longest late beats 31.9 and 30.4 ms, about 32 ms against the watchdog's 50 ms line), one valid run with one drag per delay, no drag image, and a scripted drag with a 400 ms hover over a target in the same process.
  - **Findings and options:**
    - (a) Qt asks the payload for its data at the start of the drag (twice here) and at the drop, on the GUI thread, inside `exec`.
    - (b) With P4c-R19 as ruled, the first ask makes the copy, or waits for a large file's background copy, at the start of every drag; later asks find the export in the cache. That was not measured: the spike's payload sleeps on every ask and has no cache, so the 114 and 51 ms stalls at 50 ms are what an uncached 50 ms ask costs, not what the planned route costs.
    - (c) Making the export before `exec` is an option; it changes P4c-R19.
    - The choice between (b) and (c) was the owner's.
  - **Decided by the owner on 2026-12-04:** a file up to 64 MiB is copied when Qt first asks, at the start of the drag, as P4c-R19 says (a slow copy is logged as a stall). For a file over 64 MiB the drag begins only once its background copy is done, so no ask waits for a copy.
    - This changes one sentence of P4c-R19: a large file's `retrieveData` no longer waits for the background copy, because the drag does not start before that copy is done. Task 25 corrects the spec text first.
    - The cached route's cost at the start of the drag is still unmeasured; Task 25 measures it with real files.
  - **Still unknown:**
    - A drop onto another program was not measured: the drop target here is in the same process (M7). When and how often another program (Explorer, a browser) asks, and whether its ask comes through OLE on the GUI thread the same way, are unknown.
    - How many asks other targets make is unknown.
    - Why Qt asks twice at the start is unknown. The stack shows the asks inside `ole32`'s drag through Qt's Windows plugin, but not whether they come from building the OLE data object or from the spike's own window being a drop target.

## 8. Follow-ups

- **S0.5's drag, to run again.**
  - The command is `pwsh -NoProfile -File spikes/browse-panels/run-spike.ps1 -NoBuild -Drag`, from the repository root with `QT_QPA_PLATFORM` unset. The script shows the hands-off pop-up itself (`tools/sandbox/hands-off.ps1`), needs about 12 seconds after a 10 s warning, and stops at 60 s at the latest.
  - It exits 0 when 3 drags ran, each with one `QDrag::exec`, and 3 drops were received; 1 otherwise (including a pop-up that did not show, when no input is sent, the program's refusal without the pop-up's state file, or a run stopped by the driver's checks); and 2 when `QT_QPA_PLATFORM` is set.
  - The analysis reads the log when the last drop ends, so the drop's own stall at the last delay appears only in the log.
  - Before the next run, the driver's cancel path is changed to wait for the queued cancel (§3, the limits of the harness as committed).
  - The spike's window (always on top, at 120, 120, 900 × 420) and the pop-up (always on top, top centre, 130 px high) can overlap on a screen narrower than about 2,000 px, and the window shown later then hides part of the pop-up. They did not overlap on the screen used.
- **For Task 25 (§7):**
  - measure a drop onto another program (Explorer at least): when and how often it asks, and on which thread;
  - measure the decided route with real files: the first ask's copy at the start of the drag for a file up to 64 MiB, the wait before the drag for a larger one, and that later asks find the export in the cache and stay near 0 ms;
  - confirm that `QDrag::exec` alone raises no stall with the real drag image, over more than one drag.
- **The software backend.**
  - Every figure here is offscreen, where Qt Quick renders on the GUI thread with the software backend. At 96 px most of a frame is that render (p50 10.41 ms of a 16.48 ms frame), so the 96 px stall figure is mostly the renderer.
  - On the desktop the threaded render loop and a GPU take that work off the GUI thread. The figures here are an upper bound for the same scene, not the desktop's.
  - Not tried here (no setting beyond the brief's): `QSG_RENDER_LOOP=threaded` offscreen.
- **Scroll speed.** The scroll keeps a constant rate of 167 assets a second so the whole list passes in 60 s: 2,019 px/s at 96 px, near Qt's default flick cap, and 12,237 px/s at 256 px. Fewer tiles are in view at 256 px (12 against 66), which is why that size's stalls are small. At four times the rate, 96 px is over 16 ms with either reuse setting (§5).
