---
status: accepted
date: 2026-10-12
governs: ARCH-001, ARCH-002, ARCH-003, ARCH-004, ARCH-006, ARCH-009, ARCH-024, ARCH-025
---
# 0009 Architecture A: one core service, with Qt apps and agents as its clients

## Context
The suite is a family of apps that share one workspace, and AI agents (the built-in assistant, Claude Code) and scripts must be able to do anything the apps can. Generation runs through long-lived engines and a job queue that outlive any one window, and every external call is metered against caps. Something has to own that state, so that two apps, an agent and a script never disagree about a workspace. This record was written after the design review of 2026-12; the decision dates from the first design (§0.2).

## Alternatives considered (agent summary)
- **Each app holds its own logic and writes the workspace itself.** Rejected: several writers would race on the same files, the queue and the meter, and an agent could act only through an open app.
- **A local web server with a browser or web-view UI.** Rejected: it needs a network port on the machine, which the core doesn't open (ARCH-006), and the canvas engine was researched and designed for Qt Quick's GPU path (§5.3, `research-canvas-engine.md`).
- **A shared library loaded into every app, coordinated by file locks.** Rejected: engines, jobs and confirmations need one owner that keeps running while no app is open.
- **A headless Rust core service per user over a local named pipe, with Qt 6 / QML apps (cxx-qt), `lil` and `lil-mcp` as its clients.** Chosen.

## Decision
ARCH-001, with the Architecture row of §0.2. The rules above are the binding text.

## Consequences
- Every client speaks one pipe protocol (Appendix D), checks that the pipe's server is a trusted core before it says anything (ARCH-027), and is told apart from the others by the core (ARCH-045, decision 0012).
- The core is the only suite writer of workspace files (ARCH-002), and anything an app can do an agent can do through the same tools (ARCH-003); that is why agent calls that delete, install or run scripts ask for a confirmation.
- The open document stays in the app's process for speed and saves through the core (ARCH-009, §3.5).
- The core exposes no network port (ARCH-006), so nothing on the network reaches the suite's tools.
- If it turns out wrong, the protocol and every client change with it: this is the hardest of the suite's decisions to reverse.
