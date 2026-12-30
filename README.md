# LILITH

LILITH (Latent Image & Likeness Instrumentality Toolchain Hub) is a desktop creative suite at personal-hobby scale: a family of AI-enabled apps, starting with an Image studio, that share one workspace of projects and assets. It is Windows-first.

- **Rust core.** A headless core service (`lil-core`, one per user) owns all state and drives the engines (ComfyUI first). Apps, the `lil` command line and AI agents are all clients of the same tool surface.
- **Qt apps.** The apps are Qt 6 / QML, bound to Rust with cxx-qt.
- **AI where it helps.** Hosted and local models go through one tool surface, with usage and cost tracking and optional spending caps. Claude Code is the default assistant engine, run as the user's own unmodified CLI with their own sign-in. The suite adds no content filter of its own; each provider's and model's own policies and licences apply, and you are responsible for what you make with them.

## Status

Early. The M0 spikes are done, and the finished plans of the [roadmap](docs/superpowers/plans/2026-10-12-roadmap.md) (1 to 4c, 4e, the Diagnostics foundation, local backups and the Fixes) have built the core, the `lil` command line, the MCP server, the Image app's shell with its shared panels, Point and note, diagnostics that are kept across restarts, and encrypted backups to a second drive. The first pictures come next, before the canvas; the roadmap's "Order of work" says what the first usable build waits for.

The shell's panels:

- **Home:** the workspace and its projects, recent assets (loose files come with plan 5), assets by status, open jobs, and what finished while you were away.
- **Asset browser:** the assets of a project, a collection, a saved search, every project or the Inbox, as a grid of tiles with filters, marks and culling keys.
- **Inspector:** the selected asset's details, versions, region notes and links, and its actions.
- **Review:** a round's takes in a grid, Loupe, Compare and Survey, with region notes and sign-off.
- **Libraries:** the library resources of the workspace and your own, by kind and scope.
- **Jobs:** queued, running and finished jobs, with filters and batches.
- **Confirmations:** the agent calls waiting for your yes or no.
- **Hardware:** the GPU, its memory and the engines' load, alerts and energy.
- **Usage & spend:** metered use, costs and spending caps.
- **Diagnostics:** the core's state, its event log and diagnostics bundles.
- **Settings**.
- **Backups:** encrypted backups to a second drive, and restoring from them.

## Point and note

Point and note is for working on LILITH itself. In any LILITH app window, press Ctrl+Shift+N (or the Point and note button in the top bar), point at the part that should change and click it, then write what you want in the note box. Shift+click adds more parts to the same note, and Esc stops pointing. "Save for later" keeps the note as a draft; "Send" sends it.

- A **small** note runs Claude Code only when you send it, on a branch of its own, and comes back in the Point and note panel as a before and after. Its change is landed only after you press "Approve"; you can also "Reject" it, "Reply" to it or "Make it big".
- A **big** note goes to the queue of the Claude Code session that plans and reviews work on the suite.

Notes stay on this PC, one folder per note under `%LOCALAPPDATA%\LILITH\dev-notes\` (`LILITH-dev` for a dev build), and never go into the repository. Turning off "Show Point and note" in Settings hides the button; Ctrl+Shift+N still works.

## Build and test

Requirements: Windows 11 and the Rust toolchain pinned in `rust-toolchain.toml` (rustup installs it). The crates in this workspace don't need Qt; the throwaway programs under `spikes/` do (see `spikes/README.md`).

```powershell
cargo build --workspace
cargo nextest run --workspace        # needs cargo-nextest; or: cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo deny check                     # needs cargo-deny
cargo run -q -p lil-cli -- dev spec-report
```

Dev builds carry only the debug information that a stack trace needs: names, files and lines of the workspace's own crates. To step through code in a debugger, build the program with all of it, into a folder of its own (PowerShell 7):

```powershell
cargo build -p lil-core --config 'profile.dev.debug=true' --config 'profile.dev.package."*".debug=true' --target-dir target/debugging
```

## Build and run the app

The Image app (`lil-image`) also needs Visual Studio or its Build Tools with the MSVC 14.44 x64 toolset, CMake 3.24 or later, Ninja, and Qt 6.12.1 with Qt WebEngine 6.140.1 for MSVC 2022 x64, in `C:\Qt\6.12.1\msvc2022_64` or the folder `LIL_QT_DIR` names. Run every CMake and CTest command through `tools/dev-shell.ps1`: it finds Visual Studio with vswhere, pins the MSVC 14.44 toolset (and stops if `cl` isn't 19.44) and puts the Qt folder first on `PATH`.

```powershell
pwsh -NoProfile -File tools/dev-shell.ps1 cmake --preset dev
pwsh -NoProfile -File tools/dev-shell.ps1 cmake --build --preset dev   # the app, the tests and the deploy folder
pwsh -NoProfile -File tools/dev-shell.ps1 ctest --preset qml           # the Qt Quick tests, offscreen
```

The `dev` build preset also builds the `deploy` target: `build\dev\deploy` holds `lil-image.exe` with the Qt files it needs, the core (`lil-core.exe`), `lil.exe` and `lil-mcp.exe`, and runs without Qt or Visual Studio on `PATH`. Start `build\dev\deploy\lil-image.exe`; it starts the core when none is running. The first CMake build takes a while (about 25 minutes).

Notifications need a Start-menu shortcut and a link handler. The app offers to set them up on its first start; after that, use **Set up** in the Settings panel, or run `lil doctor`, which offers the same.

## Merging into main

Changes reach `main` only through pull requests merged with `lil dev merge <PR>`, which checks CI, the protected-file approvals and the pinned head commit first. The merge guard is described in the spec (§6.2); the maintainer's guide, with the one-time setup and everyday use, is [docs/dev/merge-guard.md](docs/dev/merge-guard.md).

Before working in a clone that pushes:

1. Store the agent token with `cargo run -q -p lil-cli -- dev agent-token set` (at a terminal; it is kept in Windows Credential Manager).
2. Run `cargo run -q -p lil-cli -- dev install-hooks`. It points git at the repository's hooks and sets the repository's git credential helper to the agent-token helper (`lil dev git-credential`), so git in this clone authenticates to GitHub only with that token.
3. Create the private denylist `%USERPROFILE%\.lilith\privacy-denylist.txt`, one entry per line. The `pre-push` hook runs `lil dev privacy-scan` on every pushed ref and refuses every push until this file exists.

Run `lil` from the checkout it was built in (`cargo run` there): a `lil` built in one checkout refuses to work on another.

## Documentation

- **Design spec:** [docs/superpowers/specs/2026-10-12-lilith-design.md](docs/superpowers/specs/2026-10-12-lilith-design.md). Every requirement has a stable rule ID.
- **Plans:** [docs/superpowers/plans/](docs/superpowers/plans/), starting with the [roadmap](docs/superpowers/plans/2026-10-12-roadmap.md).
- **M0 spike results:** [docs/spikes/README.md](docs/spikes/README.md).
- **Research notes** behind the spec, dated with their sources: [docs/research/](docs/research/).

## Licence

Copyright (C) 2026 the LILITH contributors.

This program is free software: you can redistribute it and/or modify it under the terms of the GNU Affero General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version.

This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU Affero General Public License for more details.

Releases published before the relicensing commit were published under GPL-3.0-or-later, and those copies stay under that licence; from that commit onward, the code is AGPL-3.0-or-later.

The full licence text is in [LICENSE](LICENSE). Third-party material in this repository is listed in [NOTICE](NOTICE).
