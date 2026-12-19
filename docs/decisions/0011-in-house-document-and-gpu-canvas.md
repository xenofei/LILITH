---
status: accepted
date: 2026-10-12
governs: APP-083, IMG-023, IMG-024, IMG-025, IMG-026, IMG-028, IMG-029, IMG-030, IMG-036
---
# 0011 An in-house document format and GPU canvas

## Context
The Image studio is an AI canvas: besides ordinary raster layers it has layers enabled for generation, control layers, inpaint masks, proposals from runs, and `doc.*` tools that let agents work on an open document (§5). The suite wraps strong, maintained projects and builds in-house otherwise (§0.2); decision 0004 covers engines such as ComfyUI, not the editor. This record was written after the design review of 2026-12; the decision dates from the first design.

## Alternatives considered (agent summary)
- **Wrap an existing editor such as Krita or GIMP through its plugin interface.** Rejected: the AI layer kinds, proposals and agent document tools don't fit their document models, and the editor would bring its own UI, file format and release cycle into the suite's shell.
- **Embed a web canvas such as Invoke's.** Rejected: it brings its own server and back end beside the core's store and tools, in a web view.
- **PSD or OpenRaster as the native format.** Rejected as native: they are whole-file formats, so a brush stroke would rewrite the file, and they have no content addressing for snapshots and de-duplication (IMG-024, IMG-026).
- **A CPU-only canvas.** Rejected: every brush dab and slider change would cost layer-times-tile CPU work and an upload (`research-canvas-engine.md` §2.3).
- **The suite's own document (a folder with `doc.json` and content-addressed chunks of tiles) and a GPU compositor on Qt's QRhi, with a Rust CPU compositor as the reference.** Chosen.

## Decision
§3.5 for the document, §5.2 for the layer model and §5.3 for the canvas engine. The rules above are the binding text.

## Consequences
- The suite owns its brush, selection, undo and colour-management code (§5.3), and the canvas's quality is the suite's own work.
- GPU and CPU output match within ±1/255 per channel, not bit for bit, so golden tests carry that tolerance (IMG-036).
- Direct3D 11's limits shape the shaders (IMG-030), and the canvas shares the GPU's memory with ComfyUI (IMG-040).
- The format leaves room for later colour modes and element formats without a change of format (IMG-023).
- If it turns out wrong, documents need a converter to whatever replaces the format.
