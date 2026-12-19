---
status: accepted
date: 2026-10-12
governs: CORE-026, ARCH-073, ARCH-074, ARCH-078, ARCH-085, ARCH-086, OPS-008, OPS-009, OPS-018, OPS-037
---
# 0010 The workspace is a local git and Git LFS repository, with sealed version folders

## Context
A workspace holds large binary assets beside small text files: manifests, recipes, logs and notes. You and Claude Code edit those files with your own tools, and every output must be traceable and restorable. The suite's first design made files the source of truth, with databases only as caches or local state (§0.2). This record was written after the design review of 2026-12; the decision dates from the first design.

## Alternatives considered (agent summary)
- **A database as the store, with files exported from it.** Rejected: outside tools and Claude Code couldn't work on the files directly, and one damaged database would put every asset at risk.
- **Plain folders with no version control.** Rejected: the small text files would have no history and no record of what changed together.
- **Git without LFS.** Rejected: large binaries would bloat every clone and every history operation.
- **A hosted git service for workspaces.** Rejected (owner decision 2026-12-12): hosted LFS costs money and limits file and repository size (§7.1), and a workspace's content is personal.
- **Versions as commits or tags only.** Rejected: an engine, an exporter or another tool would need a checkout to read an older version; a folder per version keeps every signed-off version readable as plain files, side by side.
- **A local git repository with Git LFS, in which each sign-off seals the chosen files into a read-only `v<semver>/` folder.** Chosen.

## Decision
CORE-026 for sealing, §1.5 for how writes and outside writers work, and §7.1 to §7.3 for the repository and the large-file store. The rules above are the binding text.

## Consequences
- Outside writers are tolerated, detected and reconciled rather than locked out (ARCH-073); every core write checks the file's hash first and never overwrites an outside edit (ARCH-074, ARCH-078).
- Git and git-lfs are required at a version floor (OPS-006), and without an LFS server there are no LFS locks (ARCH-085).
- On NTFS every checked-out LFS file is stored twice, once in `.git/lfs/objects` (OPS-033).
- A workspace lives on one PC (owner decision 2026-12-18); its copies off this PC are a drive store and encrypted backups (§7.4), never a git host.
- If it turns out wrong, every existing workspace needs a migration of its history and version folders.
