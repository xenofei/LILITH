//! The asset write tools (Global Constraints, Product tools; CORE-019, CORE-020, CORE-023,
//! CORE-026, CORE-027, CORE-029, CORE-031, CORE-032, CORE-047, CORE-051, CORE-053, ARCH-042,
//! ARCH-060), module `workspace`. They work in the session's workspace (`workspace.required`
//! without one), in the call's project (`CallCtx::project` when `project` is omitted), which
//! must exist (`project.unknown`).
//!
//! | Tool | Effect | Arguments | `structured` result |
//! |---|---|---|---|
//! | `asset.import` | write | `{project?, asset_id, type, files: [path], mode: "copy"\|"link_external"}` | `{ref, run_id?, handoff, files}` |
//! | `asset.collect` | write | `{project?, asset_id}` | `{run_id, handoff, files}` |
//! | `asset.signoff` | write | `{project?, asset_id, run_id, files?: [name], takes?: [n], bump?, keep_runs?, review_view?, overrides?}` | `{ref, version, handoff}` |
//! | `asset.restore_version` | write | `{project?, asset_id, version, bump?}` | `{ref, version, restored_from, handoff}` |
//! | `asset.request_signoff` | write | `{project?, asset_id}` | `{status}` |
//! | `asset.pin_input` | write | `{project?, asset_id, ref, reason}` | `{pinned_inputs}` |
//! | `asset.deprecate` | write | `{project?, asset_id, deprecated}` | `{status}` |
//! | `asset.mark` | write | `{project?, asset_id, run_id?, take?, file?, tags?, add_tags?, remove_tags?, rating?, label?, flag?, review_view?}` | `{tags, rating, label, take?: {run_id, take, flag, rating}}` |
//! | `asset.accept_move` | write | `{project?, asset_id}` | `{project, asset_id, redirect: {from, to}, warnings}` |
//! | `asset.make_independent` | write | `{project?, asset_id}` | `{creation_uuid}` |
//! | `asset.trash` | destructive | `{project?, asset_id}` | `{entry_id, dependents: [ref]}` |
//!
//! - **`asset.import`, `copy`**: an asset without a manifest gets `Manifest::new` with a fresh
//!   `creation_uuid` (CORE-047). Each file (an absolute path) is copied into a staging handle
//!   with `Store::stage_copy` (never over a file) and the staged copy is hashed; the call then
//!   leaves a candidate-run [`RecordPlan`] (run id from `Store::next_run_id`, manifest edit
//!   [`start_candidate_run`], each run file with that `sha256`; the run and its files get the
//!   caller's `actor`, [`actor_of`], CORE-023). The Record stage commits it.
//!   The asset's version lock is held from the run id to the end of the Record stage, so two
//!   imports of one asset in the same minute get different run ids.
//!   `ref` is the first file's candidate ref, `handoff.refs` every file's.
//! - **Trust records** (ARCH-060; Appendix H "Trust"; P4b-R28): `copy` and `asset.collect`
//!   give each run file an `untrusted` record in the same manifest edit, its source
//!   `{kind: "import" | "collect", ref: <the file name it came in under>}` and the file's
//!   `sha256`, never the folder it came from. Only `app/asset.trust`
//!   ([`trust`], from a verified app) clears one; sign-off carries them (`pipeline::signoff`).
//! - **Same bytes** (CORE-168; Appendix H "Duplicates"): `asset.import`, in either mode, adds
//!   "same bytes as <ref> (file <n>)" to `warnings` for each file whose SHA-256 a sealed or
//!   candidate file in the workspace already has (the index's first such file, a sealed one
//!   first; `n` the file's 1-based position in `files`, never its name: ARCH-060); it never
//!   blocks the import.
//! - **Creating onto a redirect** (ARCH-125; Appendix H): the import that creates an asset
//!   (there is no manifest yet), in either mode, whose `<project>/<asset_id>` is some entry's
//!   `from` in `registry/redirects.yaml`, adds the warning "Old refs to <name> will now reach
//!   this asset (registry/redirects.yaml)." to `warnings`; it never blocks. A redirects file
//!   that can't be read is a warning too, saying the check couldn't be made.
//! - **`asset.import`, `link_external`**: each file is hashed where it is and recorded in
//!   `external: [{path, sha256}]` with a manifest edit; nothing is copied and no run is
//!   started; a `planned` asset goes `in_progress`. `ref` is the asset's ref without a
//!   version; `handoff.refs` is empty. The edit that makes the asset's manifest publishes
//!   `{kind: "created"}` on its topic, before its `{kind: "manifest"}`; a copy import's
//!   `created` comes from the Record stage (`pipeline::apply_record`).
//! - **An agent's paths** (CORE-029): from a caller that isn't `ui:*` or `cli`, every path
//!   `asset.import` is given and every `external` path `asset.collect` re-hashes must lie inside
//!   the workspace (its `inbox/` with it) or the owned engine's output folder, judged on its
//!   text before anything looks it up (`lil_platform::paths::may_hand_on` with those folders);
//!   any other path, a network path among them, is `store.path_invalid`, with no pop-up.
//! - **`asset.collect`** re-hashes each external file (a difference is `ref.hash_mismatch`),
//!   copies them in as a candidate run like `copy`, and removes `external` (the other keys
//!   keep their order). An agent's or a script's collect of a file named like Claude Code's
//!   instructions or settings fails before anything is staged, as its import would
//!   (CORE-040: `store.path_invalid`, reason `instruction_surface`, naming the file in the
//!   asset's folder).
//! - **`asset.signoff`**: an asset with `external` files is `asset.link_external` (fix
//!   "Collect into workspace", agent hint `asset.collect`). Otherwise, holding the asset's
//!   version lock from here to the end of the Record stage: run files of a pre-2b run without
//!   a recorded `sha256` are hashed, [`plan_signoff`] gives the manifest after the sign-off
//!   and the version, each chosen file is hashed again and must match its recorded `sha256`
//!   (`store.hash_conflict` with `data {path, expected, found}` otherwise, before anything
//!   moves), `Store::seal` seals it with that manifest as the snapshot, and the call
//!   leaves a sealed-version plan that carries the guard. Its manifest edit applies
//!   `plan_signoff` again to the manifest as it is then, writes `hashes` for every sealed file
//!   (derived and `source/**` files too, ruling Q17), and fails with `store.hash_conflict`
//!   unless the chosen files' hashes agree with the sealed ones and the `v<version>/` keys of
//!   `hashes` are exactly the sealed files. The sealed files (and the snapshot) reach the index
//!   through `commit.moved`, after the manifest edit. `ref` carries the version's content hash
//!   (ARCH-042). Sign-off isn't destructive, so an agent may do it (CORE-051). It takes
//!   exactly one of `files` and `takes` (`params.invalid` otherwise; Appendix H "Takes"):
//!   with `takes`, `pipeline::chosen_files` chooses each take's primary, then the takes'
//!   companions, and `signed_off` records `takes` and `companions`. With `review_view`, from a
//!   `ui:*` caller, the call leaves the pick log's lines (one per signed take,
//!   `tools::pick_log`) for after its Record stage, which starts them only once the sign-off is
//!   recorded. A name in `files` with a `/` is the file's path in the asset or run folder; a
//!   bare name must name exactly one file (`params.invalid` otherwise). Only files at the top
//!   of the run folder can be signed off: a file in a folder inside it is `params.invalid`.
//!   With `overrides: "<version>"` (CORE-052; P4b-R38) the sign-off overrides that automatic
//!   sign-off (`pipeline::plan_signoff_with`): the version's `signed_off.by` must be `auto`
//!   (`params.invalid` otherwise, also for a version overridden already), and its run is
//!   admitted though closed, for files it didn't select; the next version records
//!   `signed_off.overrides_auto_pick`, which replaces the run's record of the automatic
//!   sign-off. After an override the automatic record lives in that version's snapshot
//!   (`asset.get_version`).
//! - **Region notes at sign-off** (CORE-180; Appendix J "Sign-off and maintenance"; P4c-R7,
//!   P4c-R10): `plan_signoff_with` moves the notes of every file the seal takes (the chosen
//!   files and the derived files sealed with them) to the version in the same manifest edit
//!   (all three sealing paths: a plain sign-off, a restore, and a retried restore that adopts
//!   its leftover run, go through it). The seal's `manifest.snapshot.json` is the
//!   planned manifest without `notes` and `notes_seq` (`lil_schema::notes::without_notes`).
//!   Once the sign-off is recorded, `{kind: "notes_changed", change: "updated", open_notes}`
//!   (no `id`) goes out on the asset's topic and, with `asset_id`, on `project:<slug>` when the
//!   edit moved a note or changed the asset's count of open notes, before a restore's
//!   `restored` and the pick log's lines.
//! - **`asset.restore_version`** (CORE-177; Appendix H): under one hold of the asset's version
//!   lock, in four steps. 1. The pre-flight, before anything is staged or written: the
//!   version's snapshot must parse (`manifest.needs_repair`; none for a legacy version); its
//!   folder must hold exactly the files its `hashes` entries record (the snapshot left out;
//!   compared by `path_key`), a missing or unrecorded file being `store.hash_conflict` naming
//!   it, and a version with no entries giving the files there are; the new version is the
//!   bump (default `minor`) on the approved version, or on the highest version folder when
//!   none is approved, and its folder must not exist (`version.exists`); a caller other than
//!   you can't restore a version holding a file named like Claude Code's instructions or
//!   settings (CORE-040: `store.path_invalid`, reason `instruction_surface`, naming the file in
//!   the asset's folder); and the sign-off is planned as a dry run on the planned run, so its
//!   status, version and empty-choice refusals come before anything is written. 2. Every
//!   top-level and `source/**` file is copied with `Store::stage_copy_writable` (never moved
//!   out of the sealed folder; each copy must match its hash, and a refusal removes the copies
//!   made) and committed as a new open run with `restored_from`, `target_version` and the
//!   caller's `actor` (`pipeline::restored_run`, `pipeline::add_restored_run`, which carries
//!   the version's trust records to the run's paths), with no status change. 3. The run is
//!   signed off as `asset.signoff` does, as the planned version, choosing what the old sign-off
//!   chose (its takes, else its files; every file for a legacy version). The status-log entry
//!   carries `{code: "restored", ref: "<asset_id>@<version>"}`, the trust records go on to the
//!   new version's paths as every sign-off carries them, and once the Record stage has recorded
//!   the sign-off (`RecordSlot::after`; never when it fails)
//!   `{kind: "restored", version, restored_from}` goes out on the asset's topic. A restore
//!   that fails once its asset is found, in the tool or in its Record stage
//!   (`RecordSlot::on_failed`), publishes `{kind: "restore_failed", version, error: {code}}`
//!   there instead (`version`: the version asked for; the code only, no paths or names), so an
//!   app that lost the call's answer learns it. Unlike a plain
//!   sign-off, a restore leaves the asset's other open runs exactly as they are, neither
//!   rejected nor pinned (`OtherRuns::Leave`, in the dry run and the sign-off alike); a run
//!   left open signs off later by the usual rule. An unknown version is `asset.unknown`. A
//!   restore writes no pick-log line. A restore whose Record stage failed leaves its run open
//!   with a sealed, unrecorded `v<target>/`: a retry of the same restore adopts that run and
//!   signs it off as its target (the seal adopts the folder, ruling Q31) instead of making a
//!   new run, keeping the `restored` reason and event. It adopts the run only while its target
//!   is above the approved version; once a later sign-off has passed it, the retry makes a new
//!   run as any restore does, and the leftover run stays open with its unrecorded folder (an
//!   orphan). The run can also be finished with `asset.signoff`, but only when the version that
//!   sign-off plans is the run's target: no `bump`, and the asset's `version` not above the
//!   approved version unless it is that target (an open run started before the failed restore
//!   leaves it at that run's own target). Otherwise the sign-off is refused before anything is
//!   sealed (`version.exists`, naming the run and its unrecorded folder), as for a passed
//!   leftover; a retry of the restore always works. That sign-off is a plain one: no `restored` reason in
//!   the status log and no `restored` event, and, like any plain sign-off, it rejects the other
//!   open runs for its version (pinning those in `keep_runs`). A leftover that a later sign-off has
//!   passed can no longer be signed off (its files are in the unrecorded folder: `version.exists`,
//!   naming the run and the folder, retry after resolving); it goes away
//!   when a plain sign-off of another run rejects it.
//! - **`asset.request_signoff`** moves the status to `in_review` (CORE-053) with a manifest
//!   edit; an asset already `in_review` is left as it is, and an `approved`, `exported` or
//!   `released` asset with an open (kept) run takes `CandidateRun` first (ruling Q23). It is not a Record branch, so it
//!   writes no `progress.md` entry.
//! - **`asset.pin_input`** needs a ref that parses (`ref.invalid`; a candidate ref is never an
//!   input), whose target need not exist on this machine. Its target is resolved through
//!   `projects::Resolver` (ARCH-125): the project it lives in now decides the `links` source
//!   (one that doesn't resolve, also for a redirects file that doesn't parse, and a ref of
//!   another workspace count by the name as written). It pushes
//!   `{ref, reason, by, date}` to `pinned_inputs` (once per ref, as written) and, for a
//!   `proj:` or `lib:` source the project's `links` lack, appends it there with the
//!   comment-keeping YAML edit, in Execute (CORE-019).
//! - **`asset.deprecate`** (CORE-170; P4b-R4) sets the status `deprecated` with a manifest
//!   edit (`status_before_deprecated` = the status it had), or with `deprecated: false` returns
//!   it to the status `lil_schema::status::transition`'s fallback order gives. An asset already
//!   deprecated (or, for `false`, not deprecated) is left as it is. The asset's files and
//!   dependents are untouched; no `progress.md` entry. The edit holds the asset's version lock,
//!   as a sign-off does. A change publishes `{kind: "deprecated", deprecated, status,
//!   previous}` and `{kind: "status", status}` on the asset's topic, and
//!   `{kind: "deprecated", asset_id, deprecated, status, previous}` on `project:<slug>`.
//! - **`asset.mark`** (CORE-152; Appendix H "Organising tools"; P4b-R3, P4b-R26) sets the
//!   asset's `tags` (`tags` replaces; `add_tags`/`remove_tags` edit, compared by
//!   `lil_schema::fold_tag`; either way normalised when written), `rating` and `label`, and,
//!   with `run_id` and one of `take` or `file` ([`resolve_take`]: a companion addresses its
//!   take; a path picks its entry, a bare name must lead to one take), the take's `flag` and
//!   `rating` on its primary file entry. `null` clears `label` and `flag`. Like `set_marks`, a
//!   take mark is written only when its view value changes. A take's marks need an open run,
//!   else `status.invalid_transition`. `params.invalid`: `run_id`, `take` or `file` without
//!   `flag` or `rating`; `rating: null` (0 is unrated); `add_tags`/`remove_tags` while a
//!   hand-written tag left on the asset breaks P4b-R26 (named in the message; never dropped).
//!   Holding the
//!   asset's version lock, it edits the manifest (the store's change sink refreshes the index),
//!   then publishes `{kind: "mark", asset, run_id?, take?, previous}` on the asset's topic and
//!   `project:<slug>` (`asset` is the bare asset id), `previous` holding the view's value
//!   before (a hand-written rating of 7 reads as 5) of each mark that changed: `tags` and
//!   `label` are the asset's, `flag` is the take's, and `rating` is the take's when the call
//!   names a run, else the asset's. Nothing changed writes and publishes nothing. No jobs log
//!   line, no `progress.md` entry, no status change. A `flag` (or its clearing) on a take with
//!   `review_view`, from a `ui:*` caller, is then logged to the pick log (`tools::pick_log`).
//! - **`asset.accept_move`** and **`asset.make_independent`** (CORE-154; Appendix H "Moved and
//!   copied folders"; P4b-R34) repair an asset folder moved or copied outside the suite, as
//!   `projects::repair` does them, on the asset at its folder: a folder (or project) whose name
//!   isn't valid, also by case only, is `params.invalid` saying to rename it first, before
//!   anything is written; an asset that doesn't need the repair is `repair.not_needed`. Each
//!   holds the asset's version lock around its writes. `accept_move` records the redirect with
//!   `by` and `actor` the caller's (`pipeline::status_by`, `pipeline::actor_of`), and
//!   publishes `{kind: "moved", from, to}` (names `<project>/<asset_id>`) on the asset's topic
//!   at its old name (not announced on `workspace`, [`crate::events::EventBus::publish_unannounced`]), then at
//!   its new name, on `project:<slug>`, and on the old project's topic when that differs.
//!   `make_independent` publishes `{kind: "manifest"}` on the asset's topic. Neither runs by
//!   itself: no reconcile, watch event or restart changes a moved or copied asset.
//!
//! - **`asset.trash`** (CORE-157, CORE-037; P4b-R9, P4b-R24; Appendix H "Trash an asset")
//!   moves exactly the folder `projects/<project>/assets/<asset_id>/` its arguments name (the
//!   project falls back to the call's, as the confirmation's `files` does) to the trash as one
//!   entry with `Store::trash` and the reason `asset.trash`, sealed versions included and
//!   unmodified. It never follows a redirect: a name that isn't a live asset folder is refused
//!   as the resolver answers for it (`asset.unknown`, also for a name that only redirects
//!   elsewhere; `asset.trashed`; `ref.redirect_broken`), and nothing moves. Its meta
//!   ([`trash_meta`]) is `ConfirmPolicy::EveryCaller` (it asks every caller, your own app too),
//!   the touch `projects/{project}/assets/{asset_id}/` (`delete`) and its facts: the asset's
//!   dependents (the index's edges to it and to every name that resolves to it, as
//!   `asset.get`'s `used_by`; `<project>/<asset_id>`, full and sorted) and its sealed versions,
//!   always present (empty lists for none). The facts function also checks, before the
//!   confirmation is made and again at the approved retry, that the asset is live and not in
//!   use (`tools::services::AssetUse`): an empty `AssetServices.asset_use` slot is
//!   `state.unavailable`, an `in_use` error refuses with that error, and a job, a sign-off or a
//!   document hold is `asset.in_use` (`data: {by: "job" | "signoff" | "hold"}`). An asset whose
//!   manifest `locks` paths is trashed too, its locked files moved unmodified (owner decision
//!   2026-11-07, the one exception to ruling P3-R7): the facts list them (`locked`, the
//!   manifest's entries as workspace-relative paths, sorted), so the card warns, and they are
//!   part of the facts' hash. The run checks liveness and use once more, then takes the asset's version lock without waiting (held: `asset.in_use`,
//!   a sign-off), and under it recomputes the dependents, moves the folder and returns them as
//!   found at the move. It publishes `{kind: "trashed", entry_id}` on the asset's topic and
//!   `{kind: "trashed", asset_id, entry_id}` on `project:<slug>`.
//!
//! Every status change goes through `lil_schema::change_status`, which logs one status-log
//! entry in the same manifest edit, `by` the caller (`pipeline::status_by`).
//!
//! Imported file names are untrusted (ARCH-060): results list them as
//! `files: [{name, untrusted: true}]`, and summaries never repeat them. A name must be one path
//! component the workspace accepts, without `#` (ruling Q8). Changes are published on the
//! asset's topic: `{kind: "manifest"}` and `{kind: "status", status}`; the Record stage
//! publishes the candidate runs and sealed versions.
//!
//! [`plan_signoff`]: crate::pipeline::plan_signoff

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lil_protocol::app::{ConfirmFacts, TouchAccess, TrashFacts};
use lil_protocol::codes::{
    ASSET_IN_USE, ASSET_IN_USE_MESSAGE, ASSET_LINK_EXTERNAL, ASSET_UNKNOWN, CORE_BUG,
    MANIFEST_NEEDS_REPAIR, PARAMS_INVALID, REF_HASH_MISMATCH, REF_INVALID, STATE_UNAVAILABLE,
    STATUS_INVALID_TRANSITION, STORE_HASH_CONFLICT, VERSION_EXISTS, WORKSPACE_REQUIRED,
};
use lil_protocol::{AgentHint, CallerKind, EffectClass, ErrorBody, Fix, UiAction};
use lil_schema::{
    AssetRef, Bump, CandidateRun, Flag, Label, LinkRef, Manifest, SCHEME, Status, StatusEvent,
    Take, TrustRecord, TrustSource, TrustSourceKind, TrustState, Version, YamlEdit, bare_sha256,
    change_status, file_takes, fold_tag, hash_value, is_asset_id, is_slug, normalise_tags,
    takes_of,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::pick_log;
use super::registry::{
    CallCtx, ConfirmPolicy, Registry, ToolMeta, TouchDecl, facts_fn, typed_tool,
};
use super::services::{AssetServices, InUse};
use super::stages::ConfirmInput;
use super::workspace_tools::WORKSPACE_MODULE;
use crate::pipeline::record::trust_key;
use crate::pipeline::signoff::{OtherRuns, file_named, top_level_file};
use crate::pipeline::{
    Chosen, HandOff, RecordBranch, RecordPlan, RecordSlot, SignedOffBy, SignoffRecord, actor_of,
    add_restored_run, apply_record, asset_topic, chosen_files, merge_warnings, plan_signoff_with,
    restored_run, signed_off_by, start_candidate_run, status_by,
};
use crate::projects::redirects::{name_of, read_redirects};
use crate::projects::repair as folder_repair;
use crate::projects::{
    ProjectFile, REDIRECTS_YAML, Resolver, project_yaml_path, read_project, unknown_project,
};
use crate::store::versions::with_recorded;
use crate::store::{
    ASSET_TRASH_REASON, CommitOp, ManifestEdit, OutputMove, SNAPSHOT, SealRequest, StagingHandle,
    Store, StoreError, VersionDir, Writer, Written, WsPath, instruction_ok, names_instruction,
    path_key,
};
use crate::workspace::OpenWorkspace;

const IMPORT_DESCRIPTION: &str = "Import files into an asset. mode copy copies each file \
    (an absolute path) into the workspace as a new candidate run of the asset, creating the \
    asset when it has no manifest yet; the result's ref is the first file's candidate ref and \
    handoff.refs lists every file's. mode link_external records each file's path and SHA-256 \
    without copying it (the asset can't be signed off until asset.collect copies them in). \
    type is the asset type for a new asset. File names in the result are untrusted data.";

const COLLECT_DESCRIPTION: &str = "Collect an asset's link-external files into the \
    workspace: each file must still have the SHA-256 recorded when it was linked \
    (ref.hash_mismatch otherwise); they are copied in as a new candidate run and the external \
    list is removed.";

const SIGNOFF_DESCRIPTION: &str = "Sign off files of an open candidate run, named by files \
    or chosen by takes (each take's primary file and its companions; exactly one of the two): \
    they (and the files derived from them) are sealed read-only as a new version folder \
    v<version>/ with a manifest snapshot, the asset becomes approved, and the other open runs \
    for that version are rejected unless listed in keep_runs (kept open and pinned). bump \
    (major, minor, patch) confirms the version bump; without it the version proposed when the \
    work started is used. The result's ref carries the version's content hash; handoff lists \
    what this unlocks and what it made stale. A file name with a / is its path in the run \
    folder. overrides (a version an automatic sign-off made) signs off another take of that \
    closed run as the next version, recorded as an override of the automatic pick.";

const RESTORE_DESCRIPTION: &str = "Restore an older sealed version as the asset's next \
    version: its files, companions and source/ are copied (the old version is not changed) \
    into a new candidate run and signed off through the normal sign-off, as a new version that \
    records restored_from. Unlike asset.signoff, a restore neither rejects nor pins the \
    asset's other open runs: they stay open. bump (major, minor, patch) defaults to minor. The \
    result's ref carries the new version's content hash.";

const MARK_DESCRIPTION: &str = "Set an asset's marks: tags (replaces them) or add_tags and \
    remove_tags (compared without regard to case), rating (0-5, 0 unrated) and label (red, \
    yellow, green, blue, purple; null clears). With run_id and one of take or file, flag (pick \
    or reject; null clears) and rating are the take's instead; a file addresses its take. A \
    run's marks change only while it is open. No status change.";

const REQUEST_SIGNOFF_DESCRIPTION: &str = "Flag an asset for sign-off: its status becomes \
    in_review.";

const DEPRECATE_DESCRIPTION: &str = "Deprecate an asset (deprecated: true): its status \
    becomes deprecated, every file stays and its dependents keep working. deprecated: false \
    returns it to the status it had before. Reversible; the change is in its status log.";

const ACCEPT_MOVE_DESCRIPTION: &str = "Accept that an asset folder was moved or renamed outside \
    LILITH (project.status lists it under moved): records a redirect from the old place in \
    registry/redirects.yaml, so old refs keep resolving, then sets the manifest's project and \
    asset_id to the folder. Dependents are not rewritten. Name the asset by its new folder; on \
    an asset that wasn't moved it fails with repair.not_needed.";
const MAKE_INDEPENDENT_DESCRIPTION: &str = "Make a copied asset folder independent \
    (project.status lists folders that share a creation UUID under duplicates): gives it a new \
    creation_uuid and sets its manifest's project and asset_id to its folder; the other folder \
    keeps its UUID. On an asset that isn't such a copy it fails with repair.not_needed.";
const TRASH_DESCRIPTION: &str = "Move a whole asset to the trash: its folder, sealed versions \
    included, as one trash entry that trash.restore brings back (with to, under another asset \
    id, old refs following through a redirect). It always asks for your confirmation, also from \
    your own app, listing what uses the asset and its sealed versions. Refused with \
    asset.in_use while a job, a sign-off or an open document uses the asset. The name must be \
    the asset's own folder: a redirect is never followed. To retire an asset but keep it \
    working, deprecate it instead.";

const PIN_INPUT_DESCRIPTION: &str = "Pin an input of an asset, so a newer version of it \
    doesn't make the asset stale: ref is a link (<asset_id>@<v>, proj:<slug>/<asset_id>@<v>, \
    lib:<item>@<v>, style@<n>) or a lil:// ref to a sealed version; its target need not exist \
    on this machine. A proj: or lib: source is added to the project's links.";

// ---------------------------------------------------------------------------------------------
// Arguments and results.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ImportMode {
    Copy,
    LinkExternal,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    /// The asset type, for a new asset.
    #[serde(rename = "type")]
    asset_type: String,
    /// Absolute paths of the files.
    files: Vec<String>,
    mode: ImportMode,
    /// From the app (`ui:*`): also import the files named like Claude Code's instructions or
    /// settings (`CLAUDE*.md`, `AGENTS.md`, `.claude`, `.mcp.json`), which are otherwise left
    /// out (CORE-040). Ignored for anyone else, whose import of such a file is refused.
    include_instruction_files: Option<bool>,
}

/// A file `asset.import` left out, and why (`instruction_surface`; CORE-040). Its name came
/// from the files dropped in, so it is untrusted data, always tagged (ARCH-060).
#[derive(Debug, Clone, Serialize, JsonSchema)]
struct LeftOut {
    name: String,
    reason: String,
    untrusted: bool,
}

/// An imported or collected file: its name, which is untrusted data (ARCH-060).
#[derive(Debug, Clone, Serialize, JsonSchema)]
struct NamedFile {
    name: String,
    untrusted: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ImportResult {
    #[serde(rename = "ref")]
    r#ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
    handoff: HandOff,
    files: Vec<NamedFile>,
    /// What failed after the manifest recorded the operation (ruling Q31).
    warnings: Vec<String>,
    /// The files left out of your import from the app (CORE-040), when any were.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<LeftOut>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AssetArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct CollectResult {
    run_id: String,
    handoff: HandOff,
    files: Vec<NamedFile>,
    /// What failed after the manifest recorded the operation (ruling Q31).
    warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum BumpArg {
    Major,
    Minor,
    Patch,
}

impl From<BumpArg> for Bump {
    fn from(b: BumpArg) -> Bump {
        match b {
            BumpArg::Major => Bump::Major,
            BumpArg::Minor => Bump::Minor,
            BumpArg::Patch => Bump::Patch,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SignoffArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    run_id: String,
    /// The chosen file names in the run; exactly one of files and takes.
    files: Option<Vec<String>>,
    /// The chosen takes (1-based): each take's primary file and its companions.
    takes: Option<Vec<u32>>,
    /// The confirmed bump; omitted: the proposed version.
    bump: Option<BumpArg>,
    /// Other open runs to keep open (pinned) instead of rejecting them.
    #[serde(default)]
    keep_runs: Vec<String>,
    /// The Review view the sign-off came from.
    review_view: Option<ReviewView>,
    /// A version an automatic sign-off made: this sign-off overrides its pick, with another
    /// take of that run.
    overrides: Option<String>,
}

/// What [`signoff_locked`] takes of a sign-off's arguments.
struct SignoffCall {
    run_id: String,
    bump: Option<BumpArg>,
    keep_runs: Vec<String>,
    review_view: Option<ReviewView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RestoreArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    /// The sealed version to restore.
    version: String,
    /// The new version's bump; omitted: minor.
    bump: Option<BumpArg>,
}

/// A Review view (Appendix H "Pick log"): validated on `asset.mark` and `asset.signoff`, stored
/// nowhere until the pick log records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ReviewView {
    Grid,
    Loupe,
    Compare,
    Survey,
}

impl ReviewView {
    /// Its wire name, as the pick log's `view` records it.
    fn as_str(self) -> &'static str {
        match self {
            ReviewView::Grid => "grid",
            ReviewView::Loupe => "loupe",
            ReviewView::Compare => "compare",
            ReviewView::Survey => "survey",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum LabelArg {
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl From<LabelArg> for Label {
    fn from(l: LabelArg) -> Label {
        match l {
            LabelArg::Red => Label::Red,
            LabelArg::Yellow => Label::Yellow,
            LabelArg::Green => Label::Green,
            LabelArg::Blue => Label::Blue,
            LabelArg::Purple => Label::Purple,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum FlagArg {
    Pick,
    Reject,
}

impl From<FlagArg> for Flag {
    fn from(f: FlagArg) -> Flag {
        match f {
            FlagArg::Pick => Flag::Pick,
            FlagArg::Reject => Flag::Reject,
        }
    }
}

/// A present field, `null` included: `Some(None)` for `null`, `Some(Some(v))` for a value (an
/// absent field is `None` through `#[serde(default)]`).
pub(crate) fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MarkArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    /// The run of the take to mark; needs take or file.
    run_id: Option<String>,
    /// The take (1-based).
    take: Option<u32>,
    /// A file of the take: it addresses the take's primary file.
    file: Option<String>,
    /// Replaces the asset's tags.
    tags: Option<Vec<String>>,
    #[serde(default)]
    add_tags: Vec<String>,
    #[serde(default)]
    remove_tags: Vec<String>,
    /// 0-5, 0 unrated: the take's with run_id, else the asset's. Not null.
    // Read as present-or-null so `null` can be refused; published as a plain integer, with no
    // `default: null` (schemars leaves out a default that `skip_serializing_if` would skip).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "u8")]
    rating: Option<Option<u8>>,
    /// null clears.
    #[serde(default, deserialize_with = "present")]
    label: Option<Option<LabelArg>>,
    /// The take's flag; null clears.
    #[serde(default, deserialize_with = "present")]
    flag: Option<Option<FlagArg>>,
    /// The Review view the decision came from.
    review_view: Option<ReviewView>,
}

/// A take's marks in `asset.mark`'s result.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
struct TakeMarks {
    run_id: String,
    take: u32,
    flag: Option<String>,
    rating: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
struct MarkResult {
    tags: Vec<String>,
    rating: u8,
    label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    take: Option<TakeMarks>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct SignoffResult {
    #[serde(rename = "ref")]
    r#ref: String,
    version: String,
    handoff: HandOff,
    /// What failed after the manifest recorded the operation (ruling Q31).
    warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RestoreResult {
    #[serde(rename = "ref")]
    r#ref: String,
    version: String,
    restored_from: String,
    handoff: HandOff,
    /// What failed after the manifest recorded the operation (ruling Q31).
    warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct StatusResult {
    status: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeprecateArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    /// true deprecates; false returns to the status before.
    deprecated: bool,
}

/// `asset.accept_move`'s redirect: names `<project>/<asset_id>`.
#[derive(Debug, Serialize, JsonSchema)]
struct RedirectNames {
    from: String,
    to: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct AcceptMoveResult {
    project: String,
    asset_id: String,
    redirect: RedirectNames,
    /// ARCH-125's "Old refs to <name> will now reach this asset" when the folder's name is a
    /// redirect's `from`.
    warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct MakeIndependentResult {
    creation_uuid: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PinArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    #[serde(rename = "ref")]
    r#ref: String,
    reason: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct PinResult {
    pinned_inputs: Value,
}

// ---------------------------------------------------------------------------------------------
// Shared steps.
// ---------------------------------------------------------------------------------------------

/// The asset a call works on.
pub(crate) struct Asset {
    open: Arc<OpenWorkspace>,
    pub(crate) project: String,
    pub(crate) asset_id: String,
    /// `projects/<project>/assets/<asset_id>`.
    dir: WsPath,
    /// `<dir>/<asset_id>.manifest.json`.
    pub(crate) manifest: WsPath,
}

impl Asset {
    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.open.store
    }

    pub(crate) fn topic(&self) -> String {
        asset_topic(&self.open.ws.id, &self.project, &self.asset_id)
    }
}

pub(crate) fn invalid(ctx: &CallCtx, why: String) -> ErrorBody {
    ErrorBody::new(&PARAMS_INVALID, why, ctx.trace_id.clone())
}

fn traced(ctx: &CallCtx, mut e: ErrorBody) -> ErrorBody {
    e.trace_id.clone_from(&ctx.trace_id);
    e
}

/// An error's `data` that names the asset ([`ErrorBody::about`]).
fn named(project: &str, asset_id: &str) -> Value {
    json!({ "project": project, "asset_id": asset_id })
}

const NOT_A_SLUG: &str = "That is not a project slug";
const NOT_AN_ASSET_ID: &str = "That is not an asset id: a lowercase letter, then lowercase \
                               letters, digits and '_', at most 63 characters";

pub(crate) fn unknown_asset(ctx: &CallCtx, a: &Asset) -> ErrorBody {
    ErrorBody::new(
        &ASSET_UNKNOWN,
        "There is no such asset in this project; assets.query lists the assets there are.",
        ctx.trace_id.clone(),
    )
    .about(named(&a.project, &a.asset_id))
}

/// The call's asset: names checked, the project must exist, and no folder on the way to the
/// asset may be a link.
/// `params.invalid` unless `project` is a project slug and `asset_id` an asset id.
pub(crate) fn validate_ids(ctx: &CallCtx, project: &str, asset_id: &str) -> Result<(), ErrorBody> {
    if !is_slug(project) {
        return Err(invalid(ctx, NOT_A_SLUG.to_string()).about(json!({ "project": project })));
    }
    if !is_asset_id(asset_id) {
        return Err(invalid(ctx, NOT_AN_ASSET_ID.to_string()).about(named(project, asset_id)));
    }
    Ok(())
}

pub(crate) async fn asset_of(
    ctx: &CallCtx,
    project: Option<String>,
    asset_id: &str,
) -> Result<Asset, ErrorBody> {
    let open = ctx.workspace()?.clone();
    let project = project.unwrap_or_else(|| ctx.project_or_default());
    validate_ids(ctx, &project, asset_id)?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    if read_project(&open.store, &project).await.map_err(error)? == ProjectFile::Missing {
        return Err(traced(ctx, unknown_project(&project)));
    }
    let dir = WsPath::parse(&format!("projects/{project}/assets/{asset_id}")).map_err(error)?;
    let manifest = dir
        .join(&format!("{asset_id}.manifest.json"))
        .map_err(error)?;
    open.store.refuse_links(&dir).await.map_err(error)?;
    Ok(Asset {
        open,
        project,
        asset_id: asset_id.to_string(),
        dir,
        manifest,
    })
}

/// The manifest at `rel`, parsed; `None` when there is none. One that doesn't parse is
/// `manifest.needs_repair`.
pub(crate) async fn read_manifest(
    store: &Store,
    rel: &WsPath,
) -> Result<Option<Manifest>, StoreError> {
    let Some(bytes) = store.read(rel).await? else {
        return Ok(None);
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|t| Manifest::parse(t).ok())
        .map(|(m, _)| Some(m))
        .ok_or_else(|| StoreError::NeedsRepair(rel.clone()))
}

/// The name a file at `path` gets in the workspace: its last component, which must be one the
/// workspace accepts and hold no `#` (ruling Q8: candidate refs can't name it otherwise).
fn workspace_name(ctx: &CallCtx, path: &Path) -> Result<String, ErrorBody> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .ok_or_else(|| invalid(ctx, "a file to import has no usable file name".to_string()))?;
    if name.contains('#') || WsPath::parse(&name).is_err() {
        return Err(invalid(
            ctx,
            "a file name to import holds a character or form the workspace refuses ('#', \
             a reserved name, a trailing dot or space, …); rename the file first"
                .to_string(),
        ));
    }
    Ok(name)
}

/// The sources named by `paths` (absolute), with their workspace names, which must differ
/// (without regard to case). From an agent (a caller that isn't `ui:*` or `cli`), each path is
/// judged on its text first, before anything looks it up ([`agent_may_import`], CORE-029).
fn sources(
    ctx: &CallCtx,
    services: &AssetServices,
    a: &Asset,
    paths: &[String],
) -> Result<Vec<(PathBuf, String)>, ErrorBody> {
    if paths.is_empty() {
        return Err(invalid(ctx, "files lists at least one file".to_string()));
    }
    let agent = !matches!(ctx.session.caller, CallerKind::Ui(_) | CallerKind::Cli);
    let mut seen = BTreeSet::new();
    let mut found = Vec::with_capacity(paths.len());
    for p in paths {
        if agent && !agent_may_import(p, services, a) {
            return Err(StoreError::PathInvalid {
                path: p.clone(),
                why: "an agent imports only from the workspace, its inbox or the owned \
                      engine's output folder, judged by the path's text; import it from the app"
                    .to_string(),
            }
            .to_error(&ctx.trace_id));
        }
        let path = PathBuf::from(p);
        if !path.is_absolute() {
            return Err(invalid(
                ctx,
                "every file is named by its absolute path".to_string(),
            ));
        }
        let name = workspace_name(ctx, &path)?;
        if !seen.insert(path_key(&name)) {
            return Err(invalid(
                ctx,
                "two files to import have the same name; a run holds each name once".to_string(),
            ));
        }
        found.push((path, name));
    }
    Ok(found)
}

/// Whether an agent may import from `path`, on its text alone (CORE-029, owner decisions
/// 2026-12-12): it must lie inside the workspace (its `inbox/` with it) or the owned engine's
/// output folder. `lil_platform::paths::may_hand_on` judges the spelling and admits a network
/// path only inside those folders; a local path must also be inside one of them by its text
/// (ASCII case ignored, `/` read as `\`, no `.` or `..` part). Only a drive path's drive is
/// asked about; nothing is opened.
fn agent_may_import(path: &str, services: &AssetServices, a: &Asset) -> bool {
    let mut folders = vec![a.open.ws.path.clone()];
    folders.extend(
        services
            .engine_output
            .get()
            .and_then(|output| output.owned_output()),
    );
    let norm = |s: &str| {
        s.replace('/', "\\")
            .to_ascii_lowercase()
            .trim_end_matches('\\')
            .to_string()
    };
    let target = norm(path);
    let inside = !target.split('\\').any(|c| c == "." || c == "..")
        && folders.iter().any(|folder| {
            let folder = norm(&folder.to_string_lossy());
            target
                .strip_prefix(&folder)
                .is_some_and(|rest| rest.starts_with('\\'))
        });
    inside
        && lil_platform::paths::may_hand_on(path, lil_platform::fs::drive_kind, || folders.clone())
}

fn untrusted(names: &[String]) -> Vec<NamedFile> {
    names
        .iter()
        .map(|n| NamedFile {
            name: n.clone(),
            untrusted: true,
        })
        .collect()
}

/// What [`stage_candidate_run`] staged: the run id, and per file its candidate ref, its name
/// and its SHA-256.
struct StagedRun {
    run_id: String,
    refs: Vec<String>,
    names: Vec<String>,
    hashes: Vec<String>,
}

/// Copies `files` into a staging handle and leaves a candidate-run plan for the Record stage.
/// With `remove_external` (`asset.collect`) the manifest edit also removes `external`. Each
/// file gets an `untrusted` trust record (ARCH-060), its source `import` or, with
/// `remove_external`, `collect`, and `ref` the path it came from; with `inbox` (`inbox.keep`,
/// CORE-179) its source is `inbox` with the inbox's `ref`, and the run gets its `recipe`.
/// Staged, committed and recorded for `who` (CORE-040).
#[allow(clippy::too_many_arguments)] // the inbox's origin joined the import's and collect's
async fn stage_candidate_run(
    ctx: &CallCtx,
    a: &Asset,
    asset_type: &str,
    files: &[(PathBuf, String)],
    expected: Option<&HashMap<String, String>>,
    remove_external: bool,
    who: Writer,
    inbox: Option<&InboxOrigin>,
) -> Result<StagedRun, ErrorBody> {
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    // The asset's version lock from the run id to the end of the Record stage: two runs of
    // one asset started in the same minute never take the same id.
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let current = read_manifest(&store, &a.manifest).await.map_err(error)?;
    if current.as_ref().is_some_and(damaged) {
        return Err(error(StoreError::NeedsRepair(a.manifest.clone())));
    }
    let now = store.now_utc();
    let run_id = store
        .next_run_id(&a.dir, current.as_ref(), now)
        .await
        .map_err(error)?;
    let uuid = store.ids().uuid();
    let handle = store.staging_handle().await.map_err(error)?;
    let mut outputs = Vec::with_capacity(files.len());
    let mut records = Vec::with_capacity(files.len());
    let mut refs = Vec::with_capacity(files.len());
    let mut names = Vec::with_capacity(files.len());
    let mut hashes = Vec::with_capacity(files.len());
    let mut trust = Vec::with_capacity(files.len());
    let kind = if inbox.is_some() {
        TrustSourceKind::Inbox
    } else if remove_external {
        TrustSourceKind::Collect
    } else {
        TrustSourceKind::Import
    };
    for (source, name) in files {
        let staged = store.stage_copy(&handle, source, name, who).await;
        let (staged, sha256) = match staged {
            Ok(staged) => staged,
            Err(e) => {
                // What was staged stays in the handle as an orphan; nothing is deleted.
                let _ = store.release_handle(handle).await;
                return Err(error(e));
            }
        };
        if let Some(expected) = expected
            && expected.get(name) != Some(&sha256)
        {
            let _ = store.release_handle(handle).await;
            let mut e = ErrorBody::new(
                &REF_HASH_MISMATCH,
                "A link-external file changed while it was being collected; check it and \
                 link it again.",
                ctx.trace_id.clone(),
            );
            e.data = Some(json!({ "path": source.display().to_string() }));
            return Err(e);
        }
        let to = a
            .dir
            .join(&format!("candidates/{run_id}/{name}"))
            .map_err(error)?;
        outputs.push(OutputMove { from: staged, to });
        records.push(json!({
            "path": format!("candidates/{run_id}/{name}"),
            "role": "candidate",
            "sha256": sha256,
        }));
        // An import or collect names its source by file name and hash, never by the folder
        // it came from (ARCH-060); an inbox keep names the inbox ref.
        let (r#ref, source_sha256) = match inbox {
            Some(origin) => (origin.r#ref.clone(), None),
            None => (
                source
                    .file_name()
                    .map_or_else(|| name.clone(), |n| n.to_string_lossy().into_owned()),
                Some(sha256.clone()),
            ),
        };
        hashes.push(sha256);
        trust.push((
            format!("candidates/{run_id}/{name}"),
            TrustRecord {
                state: TrustState::Untrusted,
                sources: vec![TrustSource { kind, r#ref }],
                sha256: source_sha256,
                marked_trusted: None,
            },
        ));
        refs.push(
            AssetRef::Candidate {
                ws: a.open.ws.id.clone(),
                project: a.project.clone(),
                asset: a.asset_id.clone(),
                run: run_id.clone(),
                file: name.clone(),
            }
            .to_string(),
        );
        names.push(name.clone());
    }
    let mut run = json!({
        "run_id": run_id,
        "path": format!("candidates/{run_id}/"),
        "status": "open",
        "created": lil_schema::time::rfc3339(now),
        "target_version": null,
        "files": records,
        "selected": null,
        "signed_off": null,
        "pinned": false,
    });
    if let Some(origin) = inbox {
        run["recipe"] = origin.recipe.clone();
    }
    let (project, asset_id, asset_type) = (
        a.project.clone(),
        a.asset_id.clone(),
        asset_type.to_string(),
    );
    let by = status_by(&ctx.session.caller);
    let actor = actor_of(&ctx.session.caller);
    let rel = a.manifest.clone();
    let edit: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        if damaged(m) {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.get("asset_id").is_none() {
            *m = Manifest::new(&project, &asset_id, &asset_type, &uuid);
        }
        let Value::Object(run) = run.clone() else {
            unreachable!("the run is an object");
        };
        start_candidate_run(m, run, &by, &actor, now)?;
        for (path, record) in &trust {
            m.set_trust(path, Some(record));
        }
        if remove_external {
            m.remove("external");
        }
        Ok(())
    });
    let entry = if remove_external {
        format!(
            "collected {} link-external file(s) into {} as candidate run {run_id}",
            files.len(),
            a.asset_id
        )
    } else {
        format!(
            "imported {} file(s) into {} as candidate run {run_id}",
            files.len(),
            a.asset_id
        )
    };
    ctx.record.set(RecordPlan {
        branch: RecordBranch::CandidateRun {
            run_id: run_id.clone(),
        },
        project: a.project.clone(),
        asset_id: a.asset_id.clone(),
        commit: CommitOp {
            outputs,
            moved: Vec::new(),
            removed: Vec::new(),
            manifest: Some((a.manifest.clone(), edit)),
            job_line: None,
            progress: None,
            who,
        },
        progress_entry: entry,
        refs: refs.clone(),
        version_guard: Some(guard),
        writer: who,
    });
    Ok(StagedRun {
        run_id,
        refs,
        names,
        hashes,
    })
}

// ---------------------------------------------------------------------------------------------
// The tools.
// ---------------------------------------------------------------------------------------------

async fn import(
    ctx: &CallCtx,
    services: &AssetServices,
    args: ImportArgs,
) -> Result<(ImportResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let asset_type = args.asset_type.trim();
    if asset_type.is_empty() || asset_type.chars().any(char::is_control) {
        return Err(invalid(ctx, "type is one non-empty line".to_string()));
    }
    let files = sources(ctx, services, &a, &args.files)?;
    let who = Writer::of(&ctx.session.caller);
    let include = args.include_instruction_files == Some(true);
    let Kept {
        files,
        positions,
        left_out,
    } = instruction_files(ctx, &a, files, who, include)?;
    let mut warnings = creation_warnings(ctx, &a).await?;
    match args.mode {
        ImportMode::Copy => {
            // Before `stage_candidate_run` takes the asset's version lock, so the wait never
            // holds it.
            let ready = index_ready(&a).await;
            let StagedRun {
                run_id,
                refs,
                names,
                hashes,
            } = stage_candidate_run(ctx, &a, asset_type, &files, None, false, who, None).await?;
            warnings.extend(same_bytes_warnings(&a, ready, &hashes, &positions).await);
            let summary = format!(
                "importing {} file(s) into {} as candidate run {run_id}",
                files.len(),
                a.asset_id
            );
            Ok((
                ImportResult {
                    r#ref: refs[0].clone(),
                    run_id: Some(run_id),
                    handoff: HandOff {
                        refs,
                        ..HandOff::default()
                    },
                    files: untrusted(&names),
                    warnings,
                    left_out,
                },
                summary,
            ))
        }
        ImportMode::LinkExternal => {
            let (mut result, summary) =
                link_external(ctx, &a, asset_type, &files, &positions, warnings, who).await?;
            result.left_out = left_out;
            Ok((result, summary))
        }
    }
}

/// Where an `inbox.keep` file comes from (CORE-179): the trust records' `ref` (the inbox
/// file's workspace path) and the run's `recipe`.
pub(crate) struct InboxOrigin {
    pub r#ref: String,
    pub recipe: Value,
}

/// `inbox.keep`'s import (CORE-179): `asset.import`'s copy path for the one inbox file `source`
/// named `name`, for the caller (CORE-040), its trust record `untrusted` with source `inbox`
/// and the run's `recipe` from `origin`. The operation is recorded before this returns (the
/// inbox marks its entry kept only once it is), so the result is `asset.import`'s with the
/// Record stage's `handoff` and `warnings` in it, as the dispatcher's Record stage would put
/// them; the dispatcher then finds no plan left.
///
/// # Errors
/// `asset.import`'s, and the Record stage's store error.
pub(crate) async fn import_inbox_file(
    ctx: &CallCtx,
    project: Option<String>,
    asset_id: &str,
    asset_type: &str,
    source: PathBuf,
    name: String,
    origin: &InboxOrigin,
) -> Result<(Value, String), ErrorBody> {
    let a = asset_of(ctx, project, asset_id).await?;
    let asset_type = asset_type.trim();
    if asset_type.is_empty() || asset_type.chars().any(char::is_control) {
        return Err(invalid(ctx, "type is one non-empty line".to_string()));
    }
    let who = Writer::of(&ctx.session.caller);
    let mut warnings = creation_warnings(ctx, &a).await?;
    let ready = index_ready(&a).await;
    let files = [(source, name)];
    let StagedRun {
        run_id,
        refs,
        names,
        hashes,
    } = stage_candidate_run(ctx, &a, asset_type, &files, None, false, who, Some(origin)).await?;
    warnings.extend(same_bytes_warnings(&a, ready, &hashes, &[1]).await);
    let summary = format!(
        "imported the inbox file into {} as candidate run {run_id}",
        a.asset_id
    );
    let result = ImportResult {
        r#ref: refs[0].clone(),
        run_id: Some(run_id),
        handoff: HandOff {
            refs,
            ..HandOff::default()
        },
        files: untrusted(&names),
        warnings,
        left_out: Vec::new(),
    };
    let mut structured = serde_json::to_value(&result).expect("an import result serialises");
    let Some(plan) = ctx.record.take() else {
        return Err(ErrorBody::new(
            &CORE_BUG,
            "inbox.keep staged no record. This is a bug in LILITH.",
            ctx.trace_id.clone(),
        ));
    };
    let open = &a.open;
    let today = lil_schema::time::date(open.store.now_utc());
    let recorded = apply_record(
        &open.store,
        &open.index,
        &ctx.events,
        &open.ws.id,
        &today,
        plan,
    )
    .await
    .map_err(|e| e.to_error(&ctx.trace_id))?;
    if let Value::Object(map) = &mut structured {
        map.insert(
            "handoff".into(),
            serde_json::to_value(&recorded.handoff).expect("a hand-off block serialises"),
        );
        merge_warnings(map, recorded.warnings);
    }
    Ok((structured, summary))
}

/// The files an import keeps, the 1-based place of each in the call's `files`, and the files
/// it left out.
struct Kept {
    files: Vec<(PathBuf, String)>,
    positions: Vec<usize>,
    left_out: Vec<LeftOut>,
}

/// CORE-040's rule for the names Claude Code loads, and the store's own names for them
/// ([`names_instruction`]), among an import's `files`: an agent's or a script's import of one
/// fails as a whole, before anything is staged (`store.path_invalid`, reason
/// `instruction_surface`); yours from the app leaves them out and lists them, unless
/// `include`, which imports them as your own write. Leaving every file out is `params.invalid`.
fn instruction_files(
    ctx: &CallCtx,
    a: &Asset,
    files: Vec<(PathBuf, String)>,
    who: Writer,
    include: bool,
) -> Result<Kept, ErrorBody> {
    let mut kept = Kept {
        files: Vec::with_capacity(files.len()),
        positions: Vec::with_capacity(files.len()),
        left_out: Vec::new(),
    };
    for (i, (source, name)) in files.into_iter().enumerate() {
        if !names_instruction(&name) || (who == Writer::Owner && include) {
            kept.files.push((source, name));
            kept.positions.push(i + 1);
            continue;
        }
        if who != Writer::Owner {
            let e = StoreError::InstructionSurface {
                path: format!("{}/{name}", a.dir),
                component: name,
            };
            return Err(e.to_error(&ctx.trace_id));
        }
        kept.left_out.push(LeftOut {
            name,
            reason: "instruction_surface".to_string(),
            untrusted: true,
        });
    }
    if kept.files.is_empty() {
        let mut error = invalid(
            ctx,
            "every file is named like Claude Code's instructions or settings, so all were left \
             out; import them again with include_instruction_files: true"
                .to_string(),
        );
        error.data = Some(json!({
            "reason": "instruction_surface",
            "left_out": kept.left_out,
        }));
        return Err(error);
    }
    Ok(kept)
}

/// Whether `m`, a manifest an import or a link would write, is damaged: it has keys but no
/// `asset_id` (a hand edit, a bad merge or a partial write dropped it). Writing a new manifest
/// over it would lose everything it holds, its trust records included, so the import is
/// refused with `manifest.needs_repair` instead. A missing file or an empty map is a new
/// asset's.
fn damaged(m: &Manifest) -> bool {
    m.get("asset_id").is_none() && !m.as_map().is_empty()
}

/// The warning of an import that creates an asset onto a redirect's `from` (module docs).
async fn creation_warnings(ctx: &CallCtx, a: &Asset) -> Result<Vec<String>, ErrorBody> {
    if a.store()
        .read(&a.manifest)
        .await
        .map_err(|e| e.to_error(&ctx.trace_id))?
        .is_some()
    {
        return Ok(Vec::new());
    }
    Ok(takeover_warnings(a).await)
}

/// How long `asset.import`'s same-bytes check (CORE-168) waits for the index's first run of
/// the workspace (`Index::ready_result`) before it gives up and says the check wasn't made:
/// long enough for a small workspace just opened, short enough that an import made while a
/// big one is still being indexed isn't held up for it.
const SAME_BYTES_WAIT: Duration = Duration::from_secs(5);

/// Waits, at most [`SAME_BYTES_WAIT`], for the index's first run of the workspace, for the
/// same-bytes check. `Err` says why the check can't be made: the run isn't done in time, or the
/// index failed. A copy import waits before it takes the asset's version lock.
async fn index_ready(a: &Asset) -> Result<(), String> {
    match tokio::time::timeout(SAME_BYTES_WAIT, a.open.index.ready_result()).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the workspace is still being indexed".to_string()),
    }
}

/// CORE-168's warning (Appendix H "Duplicates") for each of `hashes` (bare hex, in file order)
/// that a sealed or candidate file in the workspace already has: "same bytes as <ref> (file
/// <n>)", the first such file's ref, a sealed one first (`Index::same_bytes`), and `n` the
/// file's 1-based place in the call's `files` (`positions`, one per hash: a file left out
/// keeps its place; its name is untrusted text), when the index was `ready`
/// ([`index_ready`]); this never waits. It never blocks the import: an index that wasn't ready,
/// or that can't answer, is one warning saying the check wasn't made (after the warnings
/// already found, when it fails part-way).
async fn same_bytes_warnings(
    a: &Asset,
    ready: Result<(), String>,
    hashes: &[String],
    positions: &[usize],
) -> Vec<String> {
    let index = &a.open.index;
    let unchecked = |why: String| {
        tracing::warn!(why, "the index can't say whether imported bytes are new");
        format!("whether the workspace already has these files' bytes wasn't checked: {why}")
    };
    if let Err(why) = ready {
        return vec![unchecked(why)];
    }
    let mut warnings = Vec::new();
    for (sha256, n) in hashes.iter().zip(positions) {
        match index.same_bytes(sha256).await {
            Ok(Some(path)) => {
                if let Some(r) = file_ref(&a.open.ws.id, &path) {
                    warnings.push(format!("same bytes as {r} (file {n})"));
                }
            }
            Ok(None) => {}
            Err(e) => {
                warnings.push(unchecked(e.to_string()));
                break;
            }
        }
    }
    warnings
}

/// The ref of a sealed or candidate file at the workspace path `path`
/// (`lil://<ws>/<project>/<asset>@<version>`, or `…@candidate/<run>/<file>`); `None` for any
/// other path.
fn file_ref(ws_id: &str, path: &WsPath) -> Option<String> {
    let parts: Vec<&str> = path.as_str().split('/').collect();
    let (project, asset) = (parts.get(1)?.to_string(), parts.get(3)?.to_string());
    let r = match crate::index::kind_of(path) {
        crate::index::FileKind::Sealed => AssetRef::Sealed {
            ws: ws_id.to_string(),
            project,
            asset,
            version: parts[4].get(1..)?.parse().ok()?,
            sha256: None,
        },
        crate::index::FileKind::Candidate => AssetRef::Candidate {
            ws: ws_id.to_string(),
            project,
            asset,
            run: parts[5].to_string(),
            file: parts[6..].join("/"),
        },
        _ => return None,
    };
    Some(r.to_string())
}

/// ARCH-125's warning when the asset's name is some redirect's `from` (old refs to it will
/// now reach this asset), or that it couldn't be checked: for an import that creates the asset
/// and for an accepted move onto that name.
async fn takeover_warnings(a: &Asset) -> Vec<String> {
    takeover_warnings_for(a.store(), &a.project, &a.asset_id).await
}

/// [`takeover_warnings`] for `project`/`asset_id` of `store`: also for a whole asset restored
/// under a new id (`trash.restore {to}`, audit L-2).
pub(super) async fn takeover_warnings_for(
    store: &Store,
    project: &str,
    asset_id: &str,
) -> Vec<String> {
    let name = (project.to_string(), asset_id.to_string());
    match read_redirects(store).await {
        Ok(redirects) if redirects.iter().any(|r| r.from == name) => vec![format!(
            "Old refs to {} will now reach this asset ({REDIRECTS_YAML}).",
            name_of(&name)
        )],
        Ok(_) => Vec::new(),
        Err(e) => {
            tracing::warn!(error = %e, "registry/redirects.yaml can't be read for an import");
            vec![format!(
                "{REDIRECTS_YAML} couldn't be read, so whether old refs to {} will now reach this asset wasn't checked: {e}",
                name_of(&name)
            )]
        }
    }
}

/// `asset.import` with `mode: link_external` (module docs), for `who`; `positions` are the
/// files' places in the call's `files`.
async fn link_external(
    ctx: &CallCtx,
    a: &Asset,
    asset_type: &str,
    files: &[(PathBuf, String)],
    positions: &[usize],
    mut warnings: Vec<String>,
    who: Writer,
) -> Result<(ImportResult, String), ErrorBody> {
    let store = a.store();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let mut linked = Vec::with_capacity(files.len());
    for (source, _) in files {
        let sha256 = store.hash_outside(source).await.map_err(error)?;
        linked.push((source.display().to_string(), sha256));
    }
    let hashes: Vec<String> = linked.iter().map(|(_, h)| h.clone()).collect();
    let ready = index_ready(a).await;
    warnings.extend(same_bytes_warnings(a, ready, &hashes, positions).await);
    let uuid = store.ids().uuid();
    let (project, asset_id, asset_type) = (
        a.project.clone(),
        a.asset_id.clone(),
        asset_type.to_string(),
    );
    let by = status_by(&ctx.session.caller);
    let utc = lil_schema::time::rfc3339(store.now_utc());
    let rel = a.manifest.clone();
    // Whether the edit, as last applied, made the manifest: the store may apply it again on a
    // manifest another writer made in between, which clears it.
    let created = AtomicBool::new(false);
    let made = &created;
    let edit = move |m: &mut Manifest| {
        made.store(false, Ordering::SeqCst);
        if damaged(m) {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.get("asset_id").is_none() {
            *m = Manifest::new(&project, &asset_id, &asset_type, &uuid);
            made.store(true, Ordering::SeqCst);
        }
        let mut list = match m.get("external") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) => list.clone(),
            Some(_) => {
                return Err(StoreError::NeedsRepair(WsPath::from_disk(format!(
                    "projects/{project}/assets/{asset_id}/{asset_id}.manifest.json"
                ))));
            }
        };
        for (path, sha256) in &linked {
            let entry = json!({"path": path, "sha256": sha256});
            match list.iter_mut().find(|e| {
                e.get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| p.eq_ignore_ascii_case(path))
            }) {
                Some(existing) => *existing = entry,
                None => list.push(entry),
            }
        }
        m.set("external", Value::Array(list));
        if m.view().status.unwrap_or(Status::Planned) == Status::Planned {
            change_status(m, &StatusEvent::StartWork, by.clone(), None, None, &utc)
                .map_err(StoreError::InvalidTransition)?;
        }
        Ok(())
    };
    store
        .edit_manifest(&a.manifest, &edit, who)
        .await
        .map_err(error)?;
    if created.load(Ordering::SeqCst) {
        ctx.events.publish(&a.topic(), json!({"kind": "created"}));
    }
    ctx.events.publish(&a.topic(), json!({"kind": "manifest"}));
    let names: Vec<String> = files.iter().map(|(_, n)| n.clone()).collect();
    let summary = format!(
        "linked {} external file(s) to {}; collect them before sign-off",
        files.len(),
        a.asset_id
    );
    Ok((
        ImportResult {
            r#ref: format!("{SCHEME}{}/{}/{}", a.open.ws.id, a.project, a.asset_id),
            run_id: None,
            handoff: HandOff::default(),
            files: untrusted(&names),
            warnings,
            left_out: Vec::new(),
        },
        summary,
    ))
}

async fn collect(
    ctx: &CallCtx,
    services: &AssetServices,
    args: AssetArgs,
) -> Result<(CollectResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Some(m) = read_manifest(a.store(), &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    let view = m.view();
    if view.external.is_empty() {
        return Err(invalid(
            ctx,
            "This asset has no link-external files to collect".to_string(),
        )
        .about(named(&a.project, &a.asset_id)));
    }
    let paths: Vec<String> = view.external.iter().map(|e| e.path.clone()).collect();
    let files = sources(ctx, services, &a, &paths)?;
    // CORE-040 (P4b-R29): the copies are the caller's writes, checked before anything is
    // staged and named as the file in the asset's folder.
    let who = Writer::of(&ctx.session.caller);
    for (_, name) in &files {
        instruction_ok(&a.dir.join(name).map_err(error)?, who).map_err(error)?;
    }
    let mut expected = HashMap::new();
    for ((source, name), recorded) in files.iter().zip(&view.external) {
        let found = a.store().hash_outside(source).await.map_err(error)?;
        if found != recorded.sha256 {
            let mut e = ErrorBody::new(
                &REF_HASH_MISMATCH,
                "A link-external file changed since it was linked: its SHA-256 differs from \
                 the recorded one. Check the file, then link it again.",
                ctx.trace_id.clone(),
            );
            e.data = Some(json!({
                "path": recorded.path,
                "expected": recorded.sha256,
                "found": found,
            }));
            return Err(e);
        }
        expected.insert(name.clone(), found);
    }
    let asset_type = view.asset_type.unwrap_or_else(|| "file".to_string());
    let StagedRun {
        run_id,
        refs,
        names,
        ..
    } = stage_candidate_run(
        ctx,
        &a,
        &asset_type,
        &files,
        Some(&expected),
        true,
        who,
        None,
    )
    .await?;
    let summary = format!(
        "collecting {} file(s) into {} as candidate run {run_id}",
        files.len(),
        a.asset_id
    );
    Ok((
        CollectResult {
            run_id,
            handoff: HandOff {
                refs,
                ..HandOff::default()
            },
            files: untrusted(&names),
            warnings: Vec::new(),
        },
        summary,
    ))
}

/// `asset.link_external` for an asset that still links files outside the workspace.
fn link_external_refusal(ctx: &CallCtx, a: &Asset) -> ErrorBody {
    let mut e = ErrorBody::new(
        &ASSET_LINK_EXTERNAL,
        "This asset links files outside the workspace; collect them into the workspace before \
         signing it off.",
        ctx.trace_id.clone(),
    )
    .about(named(&a.project, &a.asset_id));
    e.fix = Some(Fix {
        ui_action: UiAction {
            id: "asset.collect".to_string(),
            label: "Collect into workspace".to_string(),
        },
        agent_hint: Some(AgentHint {
            tool: "asset.collect".to_string(),
            arguments: json!({"project": a.project, "asset_id": a.asset_id}),
        }),
        user_hint: None,
    });
    e
}

/// The hashes of the chosen files of run `run_id` whose records have none (a pre-2b run),
/// keyed by the bare name's `path_key`.
async fn hash_unrecorded(
    a: &Asset,
    m: &Manifest,
    run_id: &str,
    files: &[String],
) -> Result<BTreeMap<String, String>, StoreError> {
    let mut filled = BTreeMap::new();
    let view = m.view();
    let Some(run) = view
        .candidate_runs
        .iter()
        .find(|r| r.run_id.eq_ignore_ascii_case(run_id))
    else {
        return Ok(filled);
    };
    for record in run.files.iter().filter(|f| f.sha256.is_none()) {
        let name = record.path.rsplit('/').next().unwrap_or(&record.path);
        if !files.iter().any(|f| f.eq_ignore_ascii_case(name)) {
            continue;
        }
        let Ok(rel) = a.dir.join(&format!("candidates/{}/{name}", run.run_id)) else {
            continue;
        };
        if let Some(hex) = a.store().hash(&rel).await? {
            filled.insert(path_key(name), hex);
        }
    }
    Ok(filled)
}

/// The store error a sign-off's re-applied manifest edit fails with.
fn replanned_error(rel: &WsPath, e: &ErrorBody) -> StoreError {
    match e.code.as_str() {
        "status.invalid_transition" => StoreError::InvalidTransition(e.message.clone()),
        "version.exists" => StoreError::VersionExists(
            e.data
                .as_ref()
                .and_then(|d| d["version"].as_str())
                .unwrap_or_default()
                .to_string(),
        ),
        _ => {
            tracing::warn!(path = %rel, code = %e.code, why = %e.message, "the manifest changed during a sign-off");
            conflict(rel)
        }
    }
}

fn conflict(rel: &WsPath) -> StoreError {
    StoreError::HashConflict {
        path: rel.clone(),
        backup: None,
        cloud_only: false,
        kept: Vec::new(),
    }
}

async fn signoff(
    ctx: &CallCtx,
    services: &AssetServices,
    args: SignoffArgs,
) -> Result<(SignoffResult, String), ErrorBody> {
    // Appendix H "Takes": exactly one of `files` and `takes`.
    let chosen = match (args.files, args.takes) {
        (Some(files), None) => Chosen::Files(files),
        (None, Some(takes)) => Chosen::Takes(takes),
        _ => {
            return Err(invalid(
                ctx,
                "a sign-off names exactly one of files and takes".to_string(),
            ));
        }
    };
    let overrides = match args.overrides.as_deref().map(str::parse::<Version>) {
        None => None,
        Some(Ok(v)) => Some(v),
        Some(Err(_)) => {
            return Err(invalid(
                ctx,
                "overrides names a version, as major.minor.patch".to_string(),
            ));
        }
    };
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }
    // From here to the end of the Record stage (CORE-026).
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let call = SignoffCall {
        run_id: args.run_id,
        bump: args.bump,
        keep_runs: args.keep_runs,
        review_view: args.review_view,
    };
    let record = SignoffRecord {
        overrides,
        restored_from: None,
        at: None,
        ..Default::default()
    };
    signoff_locked(ctx, services, a, guard, chosen, call, record).await
}

/// `m` with the sealed files' `v<version>/` keys (`sealed_files`: path and bare hex) added to
/// its `hashes`, keeping a key it has: the Record stage's plan moves a derived file's notes only
/// when the version holds the file (CORE-180). A `hashes` that isn't an object is left for the
/// plan to refuse.
fn with_sealed_keys(mut m: Manifest, sealed_files: &[(String, String)]) -> Manifest {
    let mut hashes = match m.get("hashes") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(h)) => h.clone(),
        Some(_) => return m,
    };
    for (path, hex) in sealed_files {
        hashes
            .entry(path.clone())
            .or_insert_with(|| Value::from(hash_value(hex)));
    }
    m.set("hashes", Value::Object(hashes));
    m
}

/// A chosen file of `run` is missing from its run folder: when a seal already took the run's
/// files into `v<target_version>/`, a folder the manifest records nowhere (a sign-off whose
/// Record stage failed), and this sign-off plans another `version`, it can never seal them, so
/// it is refused before anything is sealed (`version.exists`, naming the run and the folder;
/// plan 4c follow-up). A sign-off as that very version goes on: the seal adopts the folder
/// (ruling Q31). Anything else missing is the seal's to report.
async fn refuse_unrecorded_seal(
    ctx: &CallCtx,
    a: &Asset,
    run: &CandidateRun,
    version: Version,
) -> Result<(), ErrorBody> {
    let Some(target) = run.target_version.filter(|t| *t != version) else {
        return Ok(());
    };
    let versions = a
        .store()
        .versions(&a.project, &a.asset_id)
        .await
        .map_err(|e| e.to_error(&ctx.trace_id))?;
    let Some(sealed) = versions
        .iter()
        .find(|v| v.version == target && v.unrecorded)
    else {
        return Ok(());
    };
    Err(ErrorBody::new(
        &VERSION_EXISTS,
        format!(
            "The run `{}` can't be signed off as {version}: a sign-off that was never recorded \
             sealed its files into a version's folder, so they are no longer in the run folder. \
             That folder is no version of the asset; to bring an older version back, restore it with \
             asset.restore_version. The folder: `{}/`",
            run.run_id, sealed.dir
        ),
        ctx.trace_id.clone(),
    )
    .about(named(&a.project, &a.asset_id)))
}

/// `asset.signoff` from the version lock on (module docs), `guard` holding it: the Record
/// stage drops it.
async fn signoff_locked(
    ctx: &CallCtx,
    services: &AssetServices,
    a: Asset,
    guard: tokio::sync::OwnedMutexGuard<()>,
    chosen: Chosen,
    args: SignoffCall,
    record: SignoffRecord,
) -> Result<(SignoffResult, String), ErrorBody> {
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    // Read again under the lock: a sign-off that held it before has recorded its version.
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }
    // The seal moves files out of the run folder: no folder on the way may be a link.
    if let Ok(run_dir) = a.dir.join(&format!("candidates/{}", args.run_id)) {
        store.refuse_links(&run_dir).await.map_err(error)?;
    }
    // The names to hash when a pre-2b run recorded none: a bad take is `plan_signoff`'s to
    // report.
    let names = m
        .view()
        .candidate_runs
        .iter()
        .find(|r| r.run_id.eq_ignore_ascii_case(&args.run_id))
        .and_then(|run| chosen_files(run, &chosen).ok())
        .map(|c| c.names)
        .unwrap_or_default();
    let filled = hash_unrecorded(&a, &m, &args.run_id, &names)
        .await
        .map_err(error)?;
    let by = SignedOffBy::caller(&ctx.session.caller);
    let now = store.now_utc();
    let bump = args.bump.map(Bump::from);
    let (mut planned, version) = plan_signoff_with(
        &with_recorded(&m, &args.run_id, &filled),
        &args.run_id,
        &chosen,
        bump,
        &args.keep_runs,
        &by,
        &record,
        now,
    )
    .map_err(|e| traced(ctx, e))?;
    // A new version never carries a full path (ARCH-060): an old trust record the open's pass
    // and the reconcile's naming missed is named in the snapshot before it is sealed, and in
    // the live manifest by the edit below.
    planned.name_trust_refs();
    // The pick log's lines of a sign-off from Review (CORE-176), one per signed take, written
    // after the Record stage records the sign-off.
    let pick_lines = match args.review_view {
        Some(view) if pick_log::logs_caller(ctx) => {
            let decided = pick_log::Decided {
                utc: lil_schema::time::rfc3339(now),
                project: a.project.clone(),
                asset_id: a.asset_id.clone(),
                decision: pick_log::Decision::SignedOff,
                view: view.as_str(),
            };
            pick_log::signoff_lines(&decided, &planned, &args.run_id, &chosen)
        }
        _ => Vec::new(),
    };
    let run = planned
        .view()
        .candidate_runs
        .into_iter()
        .find(|r| r.run_id.eq_ignore_ascii_case(&args.run_id))
        .expect("plan_signoff found the run");
    // Before anything moves: each chosen file must still be what the run recorded. A file
    // edited outside the suite is refused here (the fast path), and the seal checks again in
    // its sealing folder, so a save that lands in between is never sealed either.
    let mut expected = BTreeMap::new();
    let mut missing = false;
    for name in &run.selected {
        // `plan_signoff` checked each name; a name without a record at the top of the run
        // folder is refused before anything moves, never skipped.
        let Some(file) = top_level_file(&run, name) else {
            return Err(invalid(
                ctx,
                format!(
                    "Only files at the top of the run folder can be signed off, and this file of \
                     the run `{}` is not one.",
                    run.run_id
                ),
            )
            .about(json!({ "file": name })));
        };
        let Some(hex) = file.sha256.clone() else {
            continue;
        };
        let rel = a
            .dir
            .join(&format!("candidates/{}/{name}", run.run_id))
            .map_err(error)?;
        // A missing file is the seal's to report, after the check below.
        match store.hash(&rel).await.map_err(error)? {
            Some(found) if found != hex => {
                return Err(error(StoreError::Changed {
                    path: rel,
                    expected: hex,
                    found,
                }));
            }
            Some(_) => {}
            None => missing = true,
        }
        expected.insert(name.clone(), hex);
    }
    if missing {
        refuse_unrecorded_seal(ctx, &a, &run, version).await?;
    }
    let sealed = store
        .seal(
            &guard,
            SealRequest {
                project: a.project.clone(),
                asset_id: a.asset_id.clone(),
                version,
                run_id: run.run_id.clone(),
                files: run.selected.clone(),
                // P4c-R10: the version's snapshot holds no region notes and no `notes_seq`.
                snapshot: lil_schema::notes::without_notes(&planned),
                expected,
            },
            Writer::of(&ctx.session.caller),
        )
        .await
        .map_err(error)?;

    // The sealed files (and the snapshot) reach the index after the manifest edit (ARCH-075).
    let identities: HashMap<&str, _> = sealed
        .identities
        .iter()
        .map(|(p, id)| (p.as_str(), *id))
        .collect();
    let mut moved = Vec::with_capacity(sealed.files.len() + 1);
    // The snapshot as it is in the version (an adopted seal's is its first attempt's).
    let snapshot_sha = sealed.snapshot_sha256.clone();
    let snapshot_key = format!("v{version}/{SNAPSHOT}");
    for (key, sha256) in sealed
        .files
        .iter()
        .map(|(k, h)| (k.as_str(), h.as_str()))
        .chain([(snapshot_key.as_str(), snapshot_sha.as_str())])
    {
        let path = WsPath::from_disk(format!("{}/{key}", a.dir));
        if let Some(identity) = identities.get(path.as_str()) {
            moved.push(Written {
                path,
                sha256: sha256.to_string(),
                identity: *identity,
            });
        }
    }

    let prefix = format!("v{version}/");
    let sealed_files: Vec<(String, String)> = sealed.files.clone();
    // An adopted seal was signed off when it was sealed: the manifest takes the snapshot's
    // date (ruling Q34).
    let sealed_on = sealed.signed_off_date.clone().filter(|_| sealed.adopted);
    let (rel, run_id, keep) = (
        a.manifest.clone(),
        run.run_id.clone(),
        args.keep_runs.clone(),
    );
    // P4c-R7: the asset's count of open notes after the edit, when the sign-off moved a note or
    // changed the count (the last run of the edit is the one recorded).
    let notes_changed: Arc<std::sync::Mutex<Option<usize>>> = Arc::default();
    let notes_seen = notes_changed.clone();
    let edit: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        let (mut out, again) = plan_signoff_with(
            &with_sealed_keys(with_recorded(m, &run_id, &filled), &sealed_files),
            &run_id,
            &chosen,
            bump,
            &keep,
            &by,
            &record,
            now,
        )
        .map_err(|e| replanned_error(&rel, &e))?;
        if again != version {
            return Err(conflict(&rel));
        }
        out.name_trust_refs();
        // Ruling Q17: the chosen files are a subset of the sealed ones, with the same hashes;
        // then every sealed file goes into `hashes`, and the `v<version>/` keys must be
        // exactly the sealed files (a stray key there is a conflict).
        let mut hashes: Map<String, Value> = match out.get("hashes") {
            Some(Value::Object(h)) => h.clone(),
            _ => Map::new(),
        };
        let chosen: Vec<String> = out
            .view()
            .candidate_runs
            .into_iter()
            .find(|r| r.run_id.eq_ignore_ascii_case(&run_id))
            .map(|r| r.selected)
            .unwrap_or_default();
        for name in &chosen {
            let key = format!("{prefix}{name}");
            let recorded = hashes
                .get(&key)
                .and_then(Value::as_str)
                .and_then(bare_sha256);
            let agrees = sealed_files
                .iter()
                .any(|(path, hex)| *path == key && recorded == Some(hex.as_str()));
            if !agrees {
                tracing::warn!(answered = true, path = %rel, file = %key, "a chosen file's hash differs from the sealed file");
                return Err(conflict(&rel));
            }
        }
        for (path, hex) in &sealed_files {
            hashes.insert(path.clone(), Value::from(hash_value(hex)));
        }
        let recorded: BTreeSet<&str> = hashes
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = sealed_files.iter().map(|(p, _)| p.as_str()).collect();
        if recorded != expected {
            tracing::warn!(answered = true, path = %rel, "the sealed version's keys in `hashes` aren't exactly its files");
            return Err(conflict(&rel));
        }
        out.set("hashes", Value::Object(hashes));
        if let Some(date) = &sealed_on {
            for run in out.runs_mut() {
                let ours = run
                    .get("run_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case(&run_id));
                if let (true, Some(Value::Object(signed))) = (ours, run.get_mut("signed_off")) {
                    signed.insert("date".into(), Value::from(date.as_str()));
                }
            }
        }
        let open_after = lil_schema::notes::open_count(&out);
        let changed =
            m.get("notes") != out.get("notes") || lil_schema::notes::open_count(m) != open_after;
        *notes_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = changed.then_some(open_after);
        *m = out;
        Ok(())
    });
    let r#ref = AssetRef::Sealed {
        ws: a.open.ws.id.clone(),
        project: a.project.clone(),
        asset: a.asset_id.clone(),
        version,
        sha256: Some(sealed.content_hash.clone()),
    }
    .to_string();
    // Once the sign-off is recorded: `notes_changed` without an `id` on both topics when it
    // moved a note or changed the count (P4c-R7; Appendix J "Sign-off and maintenance").
    {
        let (events, topic) = (ctx.events.clone(), a.topic());
        let (project, asset_id) = (a.project.clone(), a.asset_id.clone());
        ctx.record.after(Box::pin(async move {
            let open = *notes_changed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(open_notes) = open {
                let event = json!({"kind": "notes_changed", "change": "updated",
                                   "open_notes": open_notes});
                events.publish(&topic, event.clone());
                let mut on_project = event;
                on_project["asset_id"] = json!(asset_id);
                events.publish(&format!("project:{project}"), on_project);
            }
        }));
    }
    if !pick_lines.is_empty() {
        // The sealed files are in `v<version>/` by then. The work holds a copy of the call
        // without its record slot, which holds the work.
        let lines: Vec<_> = pick_lines
            .into_iter()
            .map(|line| {
                let name = line.file.rsplit('/').next().unwrap_or(&line.file);
                let thumb = a.dir.join(&format!("v{version}/{name}")).ok();
                (line, thumb)
            })
            .collect();
        let mut later = ctx.clone();
        later.record = Arc::new(RecordSlot::new());
        let thumbs = services.thumbs.get().cloned();
        let earlier = ctx.record.take_after();
        ctx.record.after(Box::pin(async move {
            if let Some(earlier) = earlier {
                earlier.await;
            }
            for (line, thumb) in lines {
                let sha = line.sha256.clone();
                let at = thumb.as_ref().zip(sha.as_deref());
                pick_log::log_pick(
                    &later,
                    thumbs.clone(),
                    line,
                    at,
                    pick_log::SIGNOFF_APPEND_BUDGET,
                )
                .await;
            }
        }));
    }
    ctx.record.set(RecordPlan {
        branch: RecordBranch::SealedVersion { version },
        project: a.project.clone(),
        asset_id: a.asset_id.clone(),
        commit: CommitOp {
            outputs: Vec::new(),
            moved,
            removed: sealed.left_run.clone(),
            manifest: Some((a.manifest.clone(), edit)),
            job_line: None,
            progress: None,
            who: Writer::of(&ctx.session.caller),
        },
        progress_entry: format!("signed off {} {version}", a.asset_id),
        refs: vec![r#ref.clone()],
        version_guard: Some(guard),
        writer: Writer::of(&ctx.session.caller),
    });
    let summary = format!("signed off {} {version}", a.asset_id);
    Ok((
        SignoffResult {
            handoff: HandOff {
                refs: vec![r#ref.clone()],
                ..HandOff::default()
            },
            r#ref,
            version: version.to_string(),
            warnings: Vec::new(),
        },
        summary,
    ))
}

/// One file of a version a restore copies: its path inside the version folder, its
/// workspace-relative and absolute paths, and the SHA-256 it must have (its `hashes` entry;
/// for a version with none, the file's own).
struct RestoreFile {
    inside: String,
    rel: WsPath,
    path: PathBuf,
    sha256: String,
}

/// The files of version `old` a restore copies (CORE-177; module docs): each top-level file
/// and each `source/**` file, the snapshot left out. For a version with `hashes` entries the
/// folder must hold exactly its recorded files, compared by [`path_key`]: a recorded file
/// that is missing, or a file that was never recorded, is `store.hash_conflict` naming it (the
/// sealed folder was changed outside the suite). A version with no entries (a true legacy
/// version) gives the files there are, each with its own hash.
async fn restore_files(
    ctx: &CallCtx,
    a: &Asset,
    m: &Manifest,
    old: &VersionDir,
) -> Result<Vec<RestoreFile>, ErrorBody> {
    let store = a.store();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let listed: Vec<(String, PathBuf)> = store
        .version_files(&old.dir)
        .await
        .map_err(error)?
        .into_iter()
        .filter(|(inside, _)| inside != SNAPSHOT)
        .collect();
    let prefix = path_key(&format!("v{}/", old.version));
    let skip = prefix.chars().count();
    let recorded: Vec<(String, String)> = m
        .view()
        .hashes
        .into_iter()
        .filter(|(key, _)| path_key(key).starts_with(&prefix))
        .map(|(key, hex)| (key.chars().skip(skip).collect(), hex))
        .collect();
    let changed = |inside: &str, why: &str| -> ErrorBody {
        let shown = old
            .dir
            .join(inside)
            .map_or_else(|_| inside.to_string(), |rel| rel.to_string());
        ErrorBody::new(
            &STORE_HASH_CONFLICT,
            format!(
                "The sealed version {} was changed outside LILITH, so it can't be restored as \
                 it was; a file {why}: `{shown}`",
                old.version
            ),
            ctx.trace_id.clone(),
        )
    };
    let same = |a: &str, b: &str| path_key(a) == path_key(b);
    if !recorded.is_empty() {
        if let Some((inside, _)) = recorded
            .iter()
            .find(|(inside, _)| !listed.iter().any(|(l, _)| same(l, inside)))
        {
            return Err(changed(
                inside,
                "is recorded but isn't in the version's folder",
            ));
        }
        if let Some((inside, _)) = listed
            .iter()
            .find(|(l, _)| !recorded.iter().any(|(inside, _)| same(l, inside)))
        {
            return Err(changed(
                inside,
                "is in the version's folder but was never recorded",
            ));
        }
    }
    let mut files = Vec::with_capacity(listed.len());
    for (inside, path) in listed
        .into_iter()
        .filter(|(inside, _)| !inside.contains('/') || inside.starts_with("source/"))
    {
        let rel = old.dir.join(&inside).map_err(error)?;
        let sha256 = match recorded.iter().find(|(r, _)| same(r, &inside)) {
            Some((_, hex)) => hex.clone(),
            None => match store.hash(&rel).await.map_err(error)? {
                Some(hex) => hex,
                None => return Err(changed(&inside, "can't be read")),
            },
        };
        files.push(RestoreFile {
            inside,
            rel,
            path,
            sha256,
        });
    }
    Ok(files)
}

/// The files `files` of a version copied into the handle `h` for the run `run_id`
/// (CORE-177), writable, each checked against its SHA-256, as `who`. Each copy goes into
/// `staged` as it is made, so a refusal can remove them ([`Store::discard_staged`]). Returns
/// the moves into `candidates/<run_id>/`.
async fn stage_restore(
    a: &Asset,
    h: &StagingHandle,
    files: &[RestoreFile],
    run_id: &str,
    staged: &mut Vec<(PathBuf, String)>,
    who: Writer,
) -> Result<Vec<OutputMove>, StoreError> {
    let store = a.store();
    let mut outputs = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        let (copy, sha256) = store
            .stage_copy_writable(h, &f.path, &format!("f{i}"), who)
            .await?;
        staged.push((copy.clone(), sha256.clone()));
        if sha256 != f.sha256 {
            return Err(StoreError::Changed {
                path: f.rel.clone(),
                expected: f.sha256.clone(),
                found: sha256,
            });
        }
        let to = a.dir.join(&format!("candidates/{run_id}/{}", f.inside))?;
        outputs.push(OutputMove { from: copy, to });
    }
    Ok(outputs)
}

/// The open run a failed restore of `from` left (CORE-177): `restored_from` is `from`, and
/// its `target_version` has a sealed folder that nothing records (not the approved version,
/// no run's sign-off, no override) and is above the approved version, so adopting it never
/// moves the approved version back (a leftover at or below it is left as it is, and the
/// restore makes a new run). Its id and that version.
fn leftover_restore(
    m: &Manifest,
    from: Version,
    versions: &[VersionDir],
) -> Option<(String, Version)> {
    let view = m.view();
    let recorded = |v: Version| {
        view.approved_version == Some(v)
            || view.candidate_runs.iter().any(|r| {
                r.signed_off.as_ref().is_some_and(|s| {
                    s.version == v
                        || s.overrides_auto_pick
                            .as_ref()
                            .is_some_and(|o| o.version == v)
                })
            })
    };
    view.candidate_runs
        .iter()
        .filter(|r| r.is_open())
        .filter(|r| r.restored_from == Some(from))
        .find_map(|r| {
            let target = r.target_version?;
            let above = view
                .approved_version
                .is_none_or(|approved| target > approved);
            (above && versions.iter().any(|v| v.version == target) && !recorded(target))
                .then(|| (r.run_id.clone(), target))
        })
}

/// Leaves the `restored` event for after the Record stage (`RecordSlot::after`; never when it
/// fails), after any work already left there, and makes the result.
fn restored(
    ctx: &CallCtx,
    (topic, asset_id): (String, String),
    from: Version,
    signed: SignoffResult,
) -> (RestoreResult, String) {
    let earlier = ctx.record.take_after();
    let (events, data) = (
        ctx.events.clone(),
        json!({"kind": "restored", "version": signed.version, "restored_from": from.to_string()}),
    );
    ctx.record.after(Box::pin(async move {
        if let Some(earlier) = earlier {
            earlier.await;
        }
        events.publish(&topic, data);
    }));
    let summary = format!("restored {asset_id} {from} as {}", signed.version);
    (
        RestoreResult {
            r#ref: signed.r#ref,
            version: signed.version,
            restored_from: from.to_string(),
            handoff: signed.handoff,
            warnings: signed.warnings,
        },
        summary,
    )
}

/// `{kind: "restore_failed", version, error: {code}}` on the asset's topic:
/// a restore of `version` (the version asked for) that started on a known asset and failed,
/// whether in the tool or in its Record stage. No paths and no names: the code only.
fn restore_failed(events: &crate::events::EventBus, topic: &str, version: &str, code: &str) {
    events.publish(
        topic,
        json!({"kind": "restore_failed", "version": version, "error": {"code": code}}),
    );
}

async fn restore_version(
    ctx: &CallCtx,
    services: &AssetServices,
    args: RestoreArgs,
) -> Result<(RestoreResult, String), ErrorBody> {
    let Ok(from) = args.version.parse::<Version>() else {
        return Err(invalid(
            ctx,
            "version names a sealed version, as major.minor.patch".to_string(),
        ));
    };
    let a = asset_of(ctx, args.project.clone(), &args.asset_id).await?;
    // From here every failure is told on the asset's topic, the Record stage's too: an app
    // that lost the call's answer reads it there.
    let topic = a.topic();
    let asked = args.version.clone();
    match restore_asset(ctx, services, a, from, args).await {
        Ok(done) => {
            let (events, topic) = (ctx.events.clone(), topic);
            ctx.record.on_failed(Box::new(move |code: &str| {
                restore_failed(&events, &topic, &asked, code);
            }));
            Ok(done)
        }
        Err(e) => {
            restore_failed(&ctx.events, &topic, &asked, &e.code);
            Err(e)
        }
    }
}

/// `asset.restore_version` on the asset `a`, its version `from` parsed (CORE-177).
async fn restore_asset(
    ctx: &CallCtx,
    services: &AssetServices,
    a: Asset,
    from: Version,
    args: RestoreArgs,
) -> Result<(RestoreResult, String), ErrorBody> {
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }
    // CORE-177: the pre-flight, the copies, the run and the seal under one hold of the version
    // lock, to the end of the Record stage.
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }

    // 1. The pre-flight: nothing is staged or written until it passes.
    let versions = store
        .versions(&a.project, &a.asset_id)
        .await
        .map_err(error)?;
    // A sealed folder the manifest records nowhere is no version to restore. The list keeps
    // it for the rest: a leftover's target and a taken folder are found on disk.
    let Some(old) = versions.iter().find(|v| v.version == from && !v.unrecorded) else {
        return Err(ErrorBody::new(
            &ASSET_UNKNOWN,
            format!("The asset has no version {from}; asset.get lists its versions."),
            ctx.trace_id.clone(),
        )
        .about(named(&a.project, &a.asset_id)));
    };
    // The old sign-off, from the version's snapshot: none for a legacy version, and one that
    // doesn't parse is `manifest.needs_repair`.
    let snapshot_rel = old.dir.join(SNAPSHOT).map_err(error)?;
    let snapshot = match store.read(&snapshot_rel).await.map_err(error)? {
        None => None,
        Some(bytes) => Some(
            std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| Manifest::parse(text).ok())
                .map(|(s, _)| s)
                .ok_or_else(|| error(StoreError::NeedsRepair(snapshot_rel.clone())))?,
        ),
    };
    let files = restore_files(ctx, &a, &m, old).await?;
    // CORE-040 (P4b-R29): the copies are the caller's writes, so an agent can't restore a
    // version that holds an instruction file, named as the file in the asset's folder.
    let who = Writer::of(&ctx.session.caller);
    for f in &files {
        instruction_ok(&a.dir.join(&f.inside).map_err(error)?, who).map_err(error)?;
    }
    let listed: Vec<(String, String)> = files
        .iter()
        .map(|f| (f.inside.clone(), f.sha256.clone()))
        .collect();
    let now = store.now_utc();
    let actor = actor_of(&ctx.session.caller);
    let bump = args.bump.unwrap_or(BumpArg::Minor);
    let names = (a.topic(), a.asset_id.clone());

    // 2. A failed restore's run whose seal made its version: finished as that version (the
    // seal adopts the folder, ruling Q31), never a new run.
    if let Some((run_id, target)) = leftover_restore(&m, from, &versions) {
        let chosen = restored_run(snapshot.as_ref(), from, &run_id, &listed, &actor, now).chosen;
        let record = SignoffRecord {
            overrides: None,
            restored_from: Some(from),
            at: Some(target),
            other_runs: OtherRuns::Leave,
        };
        let call = SignoffCall {
            run_id,
            bump: Some(bump),
            keep_runs: Vec::new(),
            review_view: None,
        };
        let (signed, _) = signoff_locked(ctx, services, a, guard, chosen, call, record).await?;
        return Ok(restored(ctx, names, from, signed));
    }

    // The version: the bump on the approved version, or on the highest version folder when
    // none is approved; its folder must not exist.
    let base = m
        .view()
        .approved_version
        .or_else(|| versions.iter().map(|v| v.version).max())
        .unwrap_or(from);
    let version = base.bump(bump.into());
    if versions.iter().any(|v| v.version == version) {
        return Err(ErrorBody::new(
            &VERSION_EXISTS,
            format!(
                "Version {version} of the asset has a folder already; confirm another bump. \
                 The folder: `v{version}/`"
            ),
            ctx.trace_id.clone(),
        )
        .about(named(&a.project, &a.asset_id)));
    }
    let run_id = store
        .next_run_id(&a.dir, Some(&m), now)
        .await
        .map_err(error)?;
    let restored_from = restored_run(snapshot.as_ref(), from, &run_id, &listed, &actor, now);
    let mut run = restored_from.run.clone();
    run.insert("target_version".into(), Value::from(version.to_string()));
    let record = SignoffRecord {
        overrides: None,
        restored_from: Some(from),
        at: Some(version),
        other_runs: OtherRuns::Leave,
    };
    // The sign-off as a dry run: status, version and empty-choice refusals, nothing written.
    let mut planned = m.clone();
    add_restored_run(&mut planned, &run, from)
        .map_err(|why| ErrorBody::new(&CORE_BUG, why, ctx.trace_id.clone()))?;
    plan_signoff_with(
        &planned,
        &run_id,
        &restored_from.chosen,
        Some(bump.into()),
        &[],
        &SignedOffBy::caller(&ctx.session.caller),
        &record,
        now,
    )
    .map_err(|e| traced(ctx, e))?;

    // 3. The copies, then the run.
    let handle = store.staging_handle().await.map_err(error)?;
    let mut staged = Vec::new();
    let outputs = match stage_restore(&a, &handle, &files, &run_id, &mut staged, who).await {
        Ok(outputs) => outputs,
        Err(e) => {
            store.discard_staged(&handle, &staged).await;
            let _ = store.release_handle(handle).await;
            return Err(error(e));
        }
    };
    let rel = a.manifest.clone();
    let edit: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        add_restored_run(m, &run, from).map_err(|why| {
            tracing::warn!(path = %rel, why = %why, "the manifest changed during a restore");
            conflict(&rel)
        })
    });
    let committed = store
        .commit(CommitOp {
            outputs,
            moved: Vec::new(),
            removed: Vec::new(),
            manifest: Some((a.manifest.clone(), edit)),
            job_line: None,
            progress: None,
            who,
        })
        .await;
    if committed.is_err() {
        store.discard_staged(&handle, &staged).await;
    }
    let _ = store.release_handle(handle).await;
    committed.map_err(error)?;

    // 4. The sign-off.
    let call = SignoffCall {
        run_id,
        bump: Some(bump),
        keep_runs: Vec::new(),
        // A restore writes no pick-log line.
        review_view: None,
    };
    let (signed, _) =
        signoff_locked(ctx, services, a, guard, restored_from.chosen, call, record).await?;
    Ok(restored(ctx, names, from, signed))
}

async fn request_signoff(
    ctx: &CallCtx,
    args: AssetArgs,
) -> Result<(StatusResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    if read_manifest(a.store(), &a.manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown_asset(ctx, &a));
    }
    let rel = a.manifest.clone();
    let by = status_by(&ctx.session.caller);
    let utc = lil_schema::time::rfc3339(a.store().now_utc());
    let edit = move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.view().status == Some(Status::InReview) {
            return Ok(());
        }
        // Ruling Q23 (an approved asset with an open, kept run is new work) is
        // `change_status`'s.
        change_status(
            m,
            &StatusEvent::RequestSignoff,
            by.clone(),
            None,
            None,
            &utc,
        )
        .map_err(StoreError::InvalidTransition)?;
        Ok(())
    };
    let (after, _) = a
        .store()
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    let status = after
        .view()
        .status
        .unwrap_or(Status::InReview)
        .as_str()
        .to_string();
    ctx.events
        .publish(&a.topic(), json!({"kind": "status", "status": status}));
    let summary = format!("{} is {status}", a.asset_id);
    Ok((StatusResult { status }, summary))
}

async fn deprecate(
    ctx: &CallCtx,
    args: DeprecateArgs,
) -> Result<(StatusResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    if read_manifest(a.store(), &a.manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown_asset(ctx, &a));
    }
    let rel = a.manifest.clone();
    let by = status_by(&ctx.session.caller);
    let utc = lil_schema::time::rfc3339(a.store().now_utc());
    let ev = if args.deprecated {
        StatusEvent::Deprecate
    } else {
        StatusEvent::Undeprecate
    };
    // The status before this call's change, when it made one.
    let previous: Arc<std::sync::Mutex<Option<Option<Status>>>> = Arc::default();
    let seen = previous.clone();
    let edit = move |m: &mut Manifest| {
        *seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        let from = m.view().status;
        if (from == Some(Status::Deprecated)) == args.deprecated {
            return Ok(());
        }
        change_status(m, &ev, by.clone(), None, None, &utc)
            .map_err(StoreError::InvalidTransition)?;
        *seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(from);
        Ok(())
    };
    // The asset's version lock, as `asset.signoff` holds it from its seal to its manifest
    // edit: a deprecation never lands between the two.
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let (after, _) = a
        .store()
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    drop(guard);
    let status = after.view().status.unwrap_or(Status::Planned).as_str();
    let previous = *previous
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(from) = previous {
        let previous = from.map(Status::as_str);
        ctx.events.publish(
            &a.topic(),
            json!({"kind": "deprecated", "deprecated": args.deprecated, "status": status,
                   "previous": previous}),
        );
        ctx.events
            .publish(&a.topic(), json!({"kind": "status", "status": status}));
        ctx.events.publish(
            &format!("project:{}", a.project),
            json!({"kind": "deprecated", "asset_id": a.asset_id, "deprecated": args.deprecated,
                   "status": status, "previous": previous}),
        );
    }
    let status = status.to_string();
    let summary = format!("{} is {status}", a.asset_id);
    Ok((StatusResult { status }, summary))
}

/// How an `asset.mark` call changes the asset's tags.
#[derive(Debug, Clone)]
enum TagsChange {
    Keep,
    Replace(Vec<String>),
    Edit {
        add: Vec<String>,
        remove: Vec<String>,
    },
}

/// The take an `asset.mark` call addresses: `run_id` and one of `take` or `file`.
#[derive(Debug, Clone)]
struct TakeAddress {
    run_id: String,
    take: Option<u32>,
    file: Option<String>,
}

/// An `asset.mark` call, its arguments checked.
#[derive(Debug, Clone)]
struct MarkRequest {
    tags: TagsChange,
    /// The take's with `take`, else the asset's.
    rating: Option<u8>,
    label: Option<Option<Label>>,
    flag: Option<Option<Flag>>,
    take: Option<TakeAddress>,
}

/// What [`apply_mark`] did: the result, and the view's values before for each mark it
/// changed (the `mark` event's `previous`).
#[derive(Debug, Clone)]
struct Applied {
    result: MarkResult,
    previous: Map<String, Value>,
}

/// The checks that need no manifest (params.invalid otherwise).
fn mark_request(ctx: &CallCtx, args: MarkArgs) -> Result<MarkRequest, ErrorBody> {
    if args.tags.is_some() && !(args.add_tags.is_empty() && args.remove_tags.is_empty()) {
        return Err(invalid(
            ctx,
            "tags replaces the tags; give it or add_tags/remove_tags, not both".to_string(),
        ));
    }
    let rating = match args.rating {
        None => None,
        Some(None) => {
            return Err(invalid(
                ctx,
                "rating can't be null: use 0 for unrated".to_string(),
            ));
        }
        Some(Some(r)) if r > lil_schema::marks::MAX_RATING => {
            return Err(invalid(ctx, "a rating is 0 to 5".to_string()));
        }
        Some(Some(r)) => Some(r),
    };
    // A take address is only for a take's own marks: a call that names a run and marks only
    // the asset is refused here, not as a closed run.
    let addresses = args.run_id.is_some() || args.take.is_some() || args.file.is_some();
    if addresses && args.flag.is_none() && rating.is_none() {
        return Err(invalid(
            ctx,
            "run_id, take and file pick a take; give flag or rating to mark it".to_string(),
        ));
    }
    let take = match args.run_id {
        None if args.take.is_some() || args.file.is_some() || args.flag.is_some() => {
            return Err(invalid(
                ctx,
                "a take's flag and rating need run_id and one of take or file".to_string(),
            ));
        }
        None => None,
        Some(run_id) => {
            if args.take.is_some() == args.file.is_some() {
                return Err(invalid(
                    ctx,
                    "with run_id, name exactly one of take or file".to_string(),
                ));
            }
            if args.take == Some(0) {
                return Err(invalid(ctx, "takes are numbered from 1".to_string()));
            }
            Some(TakeAddress {
                run_id,
                take: args.take,
                file: args.file,
            })
        }
    };
    let tags = match args.tags {
        Some(tags) => TagsChange::Replace(tags),
        None if args.add_tags.is_empty() && args.remove_tags.is_empty() => TagsChange::Keep,
        None => TagsChange::Edit {
            add: args.add_tags,
            remove: args.remove_tags,
        },
    };
    Ok(MarkRequest {
        tags,
        rating,
        label: args.label.map(|l| l.map(Label::from)),
        flag: args.flag.map(|f| f.map(Flag::from)),
        take,
    })
}

/// The take of `run` that `take` (its number) or `file` (one of its files) addresses (P4b-R3):
/// a companion addresses its take, whose primary holds the marks. Names are compared after
/// `to_lowercase`, as `lil_schema::takes_of` compares them. A `file` with a `/` (or `\`) is a
/// path: the file entry's asset-relative `path`, or that path inside the run folder. A bare
/// name matches any entry of that name, and must lead to exactly one take. The errors carry an
/// empty trace id.
///
/// # Errors
/// `params.invalid` unless exactly one of `take` and `file` is given, or for a `file` whose
/// entries are in more than one take; `asset.unknown` for a take the run doesn't have or a
/// file in none of its takes.
pub(crate) fn resolve_take(
    run: &CandidateRun,
    take: Option<u32>,
    file: Option<&str>,
) -> Result<Take, ErrorBody> {
    let takes = takes_of(run);
    let unknown = |what: String| {
        ErrorBody::new(
            &ASSET_UNKNOWN,
            format!("The run `{}` has no {what}.", run.run_id),
            "",
        )
    };
    match (take, file) {
        (Some(n), None) => takes
            .into_iter()
            .find(|t| t.n == n)
            .ok_or_else(|| unknown(format!("take {n}"))),
        (None, Some(file)) => {
            let mut found = BTreeSet::new();
            for (f, n) in run.files.iter().zip(file_takes(run)) {
                let hit = file_named(run, f, file);
                if let (true, Some(n)) = (hit, n) {
                    found.insert(n);
                }
            }
            let mut found = found.into_iter();
            match (found.next(), found.next()) {
                (None, _) => Err(ErrorBody::new(
                    &ASSET_UNKNOWN,
                    format!(
                        "The run `{}` has no file of this name in a take.",
                        run.run_id
                    ),
                    "",
                )
                .about(json!({ "file": file }))),
                (Some(n), None) => takes
                    .into_iter()
                    .find(|t| t.n == n)
                    .ok_or_else(|| unknown(format!("take {n}"))),
                (Some(_), Some(_)) => Err(ErrorBody::new(
                    &PARAMS_INVALID,
                    format!(
                        "This name matches files in more than one take of the run `{}`; name the \
                         take, or the file's path in the run folder.",
                        run.run_id
                    ),
                    "",
                )
                .about(json!({ "file": file }))),
            }
        }
        _ => Err(ErrorBody::new(
            &PARAMS_INVALID,
            "A take is named by exactly one of take or file.",
            "",
        )),
    }
}

/// Applies `req` to `m` (Appendix H "Organising tools"): the asset's marks through
/// `Manifest::set_marks` (tags normalised when this call writes them, P4b-R26), then the
/// take's flag and rating through `Manifest::set_take_mark` on an open run. The errors carry
/// an empty trace id; on an error `m` may be half-changed, so callers apply it to a copy or
/// inside a manifest edit that is then not written.
fn apply_mark(m: &mut Manifest, req: &MarkRequest) -> Result<Applied, ErrorBody> {
    let bad = |why: String| ErrorBody::new(&PARAMS_INVALID, why, "");
    let before = m.marks();
    let mut marks = before.clone();
    match &req.tags {
        TagsChange::Keep => {}
        TagsChange::Replace(tags) => marks.tags = normalise_tags(tags).map_err(bad)?,
        TagsChange::Edit { add, remove } => {
            // The caller's own tags: their error is the caller's.
            normalise_tags(add).map_err(bad)?;
            let gone: BTreeSet<String> = remove.iter().map(|t| fold_tag(t.trim())).collect();
            let mut tags: Vec<String> = before
                .tags
                .iter()
                .filter(|t| !gone.contains(&fold_tag(t.trim())))
                .cloned()
                .collect();
            // A hand-written tag that breaks P4b-R26 is named, never dropped or cut.
            for tag in &tags {
                if let Err(why) = normalise_tags(std::slice::from_ref(tag)) {
                    return Err(bad(format!(
                        "the asset's hand-written tag {tag:?} breaks the tag rules ({why}); \
                         remove it with remove_tags or replace the list with tags"
                    )));
                }
            }
            if let Err(why) = normalise_tags(&tags) {
                return Err(bad(format!(
                    "the asset's hand-written tags break the tag rules ({why}); replace the \
                     list with tags"
                )));
            }
            tags.extend(add.iter().cloned());
            marks.tags = normalise_tags(&tags).map_err(bad)?;
        }
    }
    if req.take.is_none()
        && let Some(rating) = req.rating
    {
        marks.rating = rating;
    }
    if let Some(label) = req.label {
        marks.label = label;
    }
    m.set_marks(&marks).map_err(bad)?;
    let after = m.marks();
    let label_value = |l: Option<Label>| l.map_or(Value::Null, |l| Value::from(l.as_str()));
    let mut previous = Map::new();
    if after.tags != before.tags {
        previous.insert("tags".into(), json!(before.tags));
    }
    if after.rating != before.rating {
        previous.insert("rating".into(), json!(before.rating));
    }
    if after.label != before.label {
        previous.insert("label".into(), label_value(before.label));
    }

    let take = match &req.take {
        None => None,
        Some(addr) => {
            let view = m.view();
            let Some(run) = view
                .candidate_runs
                .iter()
                .find(|r| r.run_id.eq_ignore_ascii_case(&addr.run_id))
            else {
                return Err(ErrorBody::new(
                    &ASSET_UNKNOWN,
                    format!(
                        "The asset has no candidate run `{}`; asset.get lists its runs.",
                        addr.run_id
                    ),
                    "",
                )
                .about(json!({ "asset_id": view.asset_id })));
            };
            if !run.is_open() {
                return Err(ErrorBody::new(
                    &STATUS_INVALID_TRANSITION,
                    "This run is closed: its marks don't change after sign-off.",
                    "",
                ));
            }
            let t = resolve_take(run, addr.take, addr.file.as_deref())?;
            // Only what changes the view is written, as `set_marks` does: a hand-written value
            // the view already shows (a rating of 7 read as 5) stays until that mark changes.
            let flag = req.flag.filter(|f| *f != t.flag);
            let rating = req.rating.filter(|r| *r != t.rating);
            if flag.is_some() || rating.is_some() {
                m.set_take_mark(&run.run_id, t.n, flag, rating)
                    .map_err(|why| ErrorBody::new(&MANIFEST_NEEDS_REPAIR, why, ""))?;
            }
            let run_id = run.run_id.clone();
            let now = m
                .view()
                .candidate_runs
                .iter()
                .find(|r| r.run_id == run_id)
                .and_then(|r| takes_of(r).into_iter().find(|n| n.n == t.n))
                .unwrap_or_else(|| t.clone());
            if now.flag != t.flag {
                previous.insert("flag".into(), json!(t.flag.map(Flag::as_str)));
            }
            if now.rating != t.rating {
                previous.insert("rating".into(), json!(t.rating));
            }
            Some(TakeMarks {
                run_id,
                take: t.n,
                flag: now.flag.map(|f| f.as_str().to_string()),
                rating: now.rating,
            })
        }
    };
    Ok(Applied {
        result: MarkResult {
            tags: after.tags,
            rating: after.rating,
            label: after.label.map(|l| l.as_str().to_string()),
            take,
        },
        previous,
    })
}

async fn mark(
    ctx: &CallCtx,
    services: &AssetServices,
    args: MarkArgs,
) -> Result<(MarkResult, String), ErrorBody> {
    let project = args.project.clone();
    let asset_id = args.asset_id.clone();
    let review_view = args.review_view;
    let req = mark_request(ctx, args)?;
    let a = asset_of(ctx, project, &asset_id).await?;
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    // The asset's version lock, as `asset.signoff` holds it from its seal to its manifest
    // edit: a mark never lands between the two.
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    // The refusals, with their own codes, on a copy; the edit applies the same again.
    apply_mark(&mut m.clone(), &req).map_err(|e| traced(ctx, e))?;
    let applied: Arc<std::sync::Mutex<Option<Applied>>> = Arc::default();
    let seen = applied.clone();
    let rel = a.manifest.clone();
    let edit = move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        // Refused now though the copy passed: the manifest changed meanwhile.
        let out = apply_mark(m, &req).map_err(|e| {
            if e.code == STATUS_INVALID_TRANSITION.code {
                return StoreError::InvalidTransition(e.message);
            }
            tracing::warn!(path = %rel, code = %e.code, why = %e.message, "the manifest changed during a mark");
            conflict(&rel)
        })?;
        *seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(out);
        Ok(())
    };
    // The manifest, then the index (the store's change sink refreshes it), then the events.
    let (after, _) = store
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    let Applied { result, previous } = applied
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .expect("the manifest edit ran");
    let flag_changed = previous.contains_key("flag");
    if !previous.is_empty() {
        let mut event = json!({"kind": "mark", "asset": a.asset_id});
        if let Some(t) = &result.take {
            event["run_id"] = json!(t.run_id);
            event["take"] = json!(t.take);
        }
        event["previous"] = Value::Object(previous);
        ctx.events.publish(&a.topic(), event.clone());
        ctx.events.publish(&format!("project:{}", a.project), event);
    }
    // After the Record step (the manifest edit): a pick, reject or clear from Review that
    // changed the take's flag goes to the pick log (CORE-176), which never fails the mark. The
    // line is appended (stamped and waited for, at most `pick_log::APPEND_BUDGET`) before the
    // version lock goes, so the log takes one asset's marks in the manifest's order; the recipe
    // and the thumbnail copy run in tasks of their own.
    if let (Some(view), Some(t), true, true) = (
        review_view,
        &result.take,
        flag_changed,
        pick_log::logs_caller(ctx),
    ) {
        let decided = pick_log::Decided {
            utc: lil_schema::time::rfc3339(store.now_utc()),
            project: a.project.clone(),
            asset_id: a.asset_id.clone(),
            decision: match t.flag.as_deref() {
                Some("pick") => pick_log::Decision::Pick,
                Some(_) => pick_log::Decision::Reject,
                None => pick_log::Decision::Cleared,
            },
            view: view.as_str(),
        };
        if let Some(line) = pick_log::mark_line(&decided, &after, &t.run_id, t.take) {
            let thumb = a.dir.join(&line.file).ok();
            let sha = line.sha256.clone();
            let at = thumb.as_ref().zip(sha.as_deref());
            pick_log::log_pick(
                ctx,
                services.thumbs.get().cloned(),
                line,
                at,
                pick_log::APPEND_BUDGET,
            )
            .await;
        }
    }
    drop(guard);
    let summary = match &result.take {
        Some(t) => format!("marked {} take {} of run {}", a.asset_id, t.take, t.run_id),
        None => format!("marked {}", a.asset_id),
    };
    Ok((result, summary))
}

/// The asset folder a repair tool works on: its name checked as a folder's
/// (`folder_repair::check_folder`), then as any call's.
async fn repair_target(ctx: &CallCtx, args: AssetArgs, tool: &str) -> Result<Asset, ErrorBody> {
    let project = args.project.unwrap_or_else(|| ctx.project_or_default());
    let open = ctx.workspace()?.clone();
    folder_repair::check_folder(&open.store, &project, &args.asset_id, tool)
        .await
        .map_err(|e| traced(ctx, e))?;
    asset_of(ctx, Some(project), &args.asset_id).await
}

async fn accept_move(
    ctx: &CallCtx,
    args: AssetArgs,
) -> Result<(AcceptMoveResult, String), ErrorBody> {
    let a = repair_target(ctx, args, "asset.accept_move").await?;
    let by = status_by(&ctx.session.caller);
    // The asset's version lock, as `asset.signoff` holds it from its seal to its manifest
    // edit: the repair never lands between the two.
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let done = folder_repair::accept_move(
        &a.open.index,
        a.store(),
        &a.project,
        &a.asset_id,
        by.as_str(),
        Some(actor_of(&ctx.session.caller)),
    )
    .await
    .map_err(|e| traced(ctx, e))?;
    drop(guard);
    let warnings = takeover_warnings(&a).await;
    let (from, to) = (name_of(&done.from), name_of(&done.to));
    let event = json!({"kind": "moved", "from": from, "to": to});
    // The old name's topic hears it first, unannounced: a panel following the old name learns
    // where it went, and `workspace` hears of the move once, for the new name (Appendix J).
    ctx.events.publish_unannounced(
        &asset_topic(&a.open.ws.id, &done.from.0, &done.from.1),
        event.clone(),
    );
    ctx.events.publish(&a.topic(), event.clone());
    ctx.events
        .publish(&format!("project:{}", done.to.0), event.clone());
    if done.from.0 != done.to.0 {
        ctx.events
            .publish(&format!("project:{}", done.from.0), event);
    }
    let summary = format!("accepted the move of {from} to {to}");
    Ok((
        AcceptMoveResult {
            project: a.project.clone(),
            asset_id: a.asset_id.clone(),
            redirect: RedirectNames { from, to },
            warnings,
        },
        summary,
    ))
}

async fn make_independent(
    ctx: &CallCtx,
    args: AssetArgs,
) -> Result<(MakeIndependentResult, String), ErrorBody> {
    let a = repair_target(ctx, args, "asset.make_independent").await?;
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let creation_uuid =
        folder_repair::make_independent(&a.open.index, a.store(), &a.project, &a.asset_id)
            .await
            .map_err(|e| traced(ctx, e))?;
    drop(guard);
    ctx.events.publish(&a.topic(), json!({"kind": "manifest"}));
    let summary = format!("{} has its own creation UUID now", a.asset_id);
    Ok((MakeIndependentResult { creation_uuid }, summary))
}

/// What a pinned ref names from `project`.
enum PinTarget {
    Library(String),
    /// An asset of the workspace, by the name the ref gives: `(project, asset_id)`.
    Asset(String, String),
    /// An asset of another workspace, by its project as written: never followed through this
    /// workspace's redirects.
    Foreign(String),
    /// `style@<n>`: the project's own style bible.
    Style,
}

/// `Err` for text that is neither a link nor a sealed ref. A sealed ref of a workspace other
/// than `ws_id` is [`PinTarget::Foreign`].
fn pin_target(ws_id: &str, project: &str, r: &str) -> Result<PinTarget, ()> {
    if let Ok(link) = r.parse::<LinkRef>() {
        return Ok(match link {
            LinkRef::Local { asset, .. } => PinTarget::Asset(project.to_string(), asset),
            LinkRef::Project { slug, asset, .. } => PinTarget::Asset(slug, asset),
            LinkRef::Library { item, .. } => PinTarget::Library(item),
            LinkRef::Style(_) => PinTarget::Style,
        });
    }
    match r.parse::<AssetRef>() {
        Ok(AssetRef::Sealed {
            ws, project, asset, ..
        }) => Ok(if ws == ws_id {
            PinTarget::Asset(project, asset)
        } else {
            PinTarget::Foreign(project)
        }),
        // A candidate ref is for viewing only, never an input (ARCH-042).
        Ok(AssetRef::Candidate { .. }) | Err(_) => Err(()),
    }
}

/// The `links` source a pinned target needs from `project`: `proj:<slug>` for an asset of
/// another project where it resolves to now (as named when it doesn't resolve, the redirects
/// file doesn't parse, or it is another workspace's), `lib:<item>` for a library item; `None`
/// otherwise.
async fn link_source(resolver: &Resolver<'_>, project: &str, target: PinTarget) -> Option<String> {
    match target {
        PinTarget::Library(item) => Some(format!("lib:{item}")),
        PinTarget::Style => None,
        PinTarget::Foreign(p) => (p != project).then(|| format!("proj:{p}")),
        PinTarget::Asset(p, asset) => {
            let p = match resolver.resolve_name(&p, &asset).await {
                Ok(r) => r.project,
                Err(_) => p,
            };
            (p != project).then(|| format!("proj:{p}"))
        }
    }
}

async fn pin_input(ctx: &CallCtx, args: PinArgs) -> Result<(PinResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Ok(target) = pin_target(&a.open.ws.id, &a.project, &args.r#ref) else {
        let mut e = ErrorBody::new(
            &REF_INVALID,
            "ref is not a link (<asset_id>@<v>, proj:<slug>/<asset_id>@<v>, lib:<item>@<v>, \
             style@<n>) or a lil:// ref to a sealed version",
            ctx.trace_id.clone(),
        );
        e.data = Some(json!({ "ref": args.r#ref }));
        return Err(e);
    };
    if read_manifest(a.store(), &a.manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown_asset(ctx, &a));
    }
    let source = {
        let resolver = Resolver::load(&a.open.index, a.store())
            .await
            .map_err(|e| traced(ctx, e))?;
        link_source(&resolver, &a.project, target).await
    };
    // CORE-019: the source goes into the project's `links`, in Execute.
    if let Some(source) = source {
        let yaml = project_yaml_path(&a.project).map_err(|e| traced(ctx, e))?;
        match read_project(a.store(), &a.project).await.map_err(error)? {
            ProjectFile::Missing => return Err(traced(ctx, unknown_project(&a.project))),
            ProjectFile::Unreadable(why) => {
                return Err(error(StoreError::YamlUnsupported(format!(
                    "The project file doesn't parse; fix it first: {yaml}\n{why}"
                ))));
            }
            ProjectFile::Parsed(p) if p.links.contains(&source) => {}
            ProjectFile::Parsed(_) => {
                a.store()
                    .edit_yaml(
                        &yaml,
                        &[YamlEdit::AppendToList {
                            path: vec!["links".to_string()],
                            item: source,
                        }],
                        Writer::of(&ctx.session.caller),
                    )
                    .await
                    .map_err(error)?;
                ctx.events
                    .publish(&format!("project:{}", a.project), json!({"kind": "status"}));
            }
        }
    }
    let entry = json!({
        "ref": args.r#ref,
        "reason": args.reason,
        "by": signed_off_by(&ctx.session.caller),
        "date": lil_schema::time::date(a.store().now_utc()),
    });
    let (rel, r) = (a.manifest.clone(), args.r#ref.clone());
    let edit = move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.view().pinned_inputs.iter().any(|p| p.r#ref == r) {
            return Ok(());
        }
        m.push("pinned_inputs", entry.clone())
            .map_err(|e| StoreError::manifest_edit(&rel, &e))
    };
    let (after, _) = a
        .store()
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    ctx.events.publish(&a.topic(), json!({"kind": "manifest"}));
    let pinned_inputs = after
        .get("pinned_inputs")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let summary = format!("pinned an input of {}", a.asset_id);
    Ok((PinResult { pinned_inputs }, summary))
}

// ---------------------------------------------------------------------------------------------
// asset.trash (CORE-157).
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Serialize, JsonSchema)]
struct TrashResult {
    entry_id: String,
    /// What used the asset when it moved (`<project>/<asset_id>`, sorted).
    dependents: Vec<String>,
}

/// The project and asset id an `asset.trash` call names: `project`, else the call's project
/// (as the confirmation's touch fills `{project}`), both checked as names.
fn trash_names(args: &Value, call_project: Option<&str>) -> Result<(String, String), ErrorBody> {
    let invalid = |why: &str| ErrorBody::new(&PARAMS_INVALID, why, "");
    let project = args
        .get("project")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| call_project.map(str::to_string))
        .unwrap_or_else(|| crate::projects::DEFAULT_PROJECT.to_string());
    let asset_id = args
        .get("asset_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if !is_slug(&project) {
        return Err(invalid(NOT_A_SLUG).about(json!({ "project": project })));
    }
    if !is_asset_id(&asset_id) {
        return Err(invalid(NOT_AN_ASSET_ID).about(named(&project, &asset_id)));
    }
    Ok((project, asset_id))
}

/// Refuses unless `projects/<project>/assets/<asset_id>/` is a live asset folder: the
/// resolver's answer for the name (`asset.unknown`, `asset.trashed`, `ref.redirect_broken`,
/// …), and `asset.unknown` for a name that is no folder but redirects to one (a redirect is
/// never followed, ruling L4).
async fn live_folder(open: &OpenWorkspace, project: &str, asset_id: &str) -> Result<(), ErrorBody> {
    let resolver = Resolver::load(&open.index, &open.store).await?;
    let resolution = resolver.resolve_name(project, asset_id).await?;
    if resolution.redirected_from.is_empty() {
        return Ok(());
    }
    let mut e = ErrorBody::new(
        &ASSET_UNKNOWN,
        format!(
            "There is no such asset folder in this project; the name only \
             redirects to another asset. asset.trash moves an asset's own folder and never \
             follows a redirect; name that asset to trash it. The asset it redirects to: {}/{}",
            resolution.project, resolution.asset_id
        ),
        "",
    );
    e.data = Some(json!({
        "project": project,
        "asset_id": asset_id,
        "redirects_to": format!("{}/{}", resolution.project, resolution.asset_id),
    }));
    Err(e)
}

/// `asset.in_use` naming what uses the asset.
fn in_use_error(by: InUse) -> ErrorBody {
    let by = match by {
        InUse::Job => "job",
        InUse::Signoff => "signoff",
        InUse::Hold => "hold",
    };
    let mut e = ErrorBody::new(&ASSET_IN_USE, ASSET_IN_USE_MESSAGE, "");
    e.data = Some(json!({ "by": by }));
    e
}

/// `state.unavailable` for an empty `asset_use` slot (fail closed, PF-11).
fn unwired() -> ErrorBody {
    ErrorBody::new(
        &STATE_UNAVAILABLE,
        "Whether this asset is in use can't be told yet (the core is still starting), so it \
         isn't moved to the trash; retry in a moment.",
        "",
    )
}

/// The in-use check through the wired [`crate::tools::AssetUse`] (P4b-R24, PF-11): an empty
/// slot is `state.unavailable` (fail closed), its error refuses, and a use is `asset.in_use`.
async fn not_in_use(
    services: &AssetServices,
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
) -> Result<(), ErrorBody> {
    let Some(asset_use) = services.asset_use.get().cloned() else {
        return Err(unwired());
    };
    match asset_use.in_use(open, project, asset_id).await? {
        None => Ok(()),
        Some(by) => Err(in_use_error(by)),
    }
}

/// The asset's dependents (`asset.get`'s `used_by`: the index's edges to it and to every name
/// that resolves to it), as `<project>/<asset_id>`, deduplicated and sorted. It waits for the
/// index's first run, as every reader of index data does (audit M-1): during a cold rebuild the
/// edges aren't there yet, and "no dependents" would be wrong. An index whose first run failed
/// refuses with its error (`store.io`), never "none".
async fn dependents_of(
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
) -> Result<Vec<String>, ErrorBody> {
    open.index
        .ready_result()
        .await
        .map_err(|e| e.to_error(""))?;
    let resolver = Resolver::load(&open.index, &open.store).await?;
    let found: BTreeSet<String> = resolver
        .edges_to(project, asset_id)
        .await?
        .into_iter()
        .map(|e| format!("{}/{}", e.from_project, e.from_asset))
        .collect();
    Ok(found.into_iter().collect())
}

/// `asset.trash`'s facts (Appendix H): every dependent and every sealed version, after the
/// liveness and in-use checks (module docs). Always `Some`.
async fn trash_facts(
    services: &AssetServices,
    i: &ConfirmInput<'_>,
) -> Result<Option<ConfirmFacts>, ErrorBody> {
    let Some(open) = i.workspace else {
        return Err(ErrorBody::new(
            &WORKSPACE_REQUIRED,
            "asset.trash works in a workspace, and the session has none.",
            "",
        ));
    };
    let (project, asset_id) = trash_names(i.args, i.project)?;
    // An unwired slot refuses before anything else is looked at (fail closed, PF-11).
    if services.asset_use.get().is_none() {
        return Err(unwired());
    }
    live_folder(open, &project, &asset_id).await?;
    not_in_use(services, open, &project, &asset_id).await?;
    let locked = locked_paths(open, &project, &asset_id).await?;
    let dependents = dependents_of(open, &project, &asset_id).await?;
    let versions = open
        .store
        .versions(&project, &asset_id)
        .await
        .map_err(|e| e.to_error(""))?
        .into_iter()
        // A sealed folder the manifest records nowhere is an orphan, not a version (review L-1).
        .filter(|v| !v.unrecorded)
        .map(|v| v.version.to_string())
        .collect();
    Ok(Some(ConfirmFacts::Trash(TrashFacts {
        dependents_total: u32::try_from(dependents.len()).unwrap_or(u32::MAX),
        dependents,
        versions,
        locked_total: u32::try_from(locked.len()).unwrap_or(u32::MAX),
        locked,
        versions_truncated: false,
    })))
}

/// The paths the asset's manifests `locks`, workspace-relative under the folder as it is now,
/// sorted and deduplicated (owner decision 2026-11-07: the card's warning). Every manifest of
/// the folder counts, found as the index finds them (`Store::asset_locks`), so a folder renamed
/// outside the suite still warns (review I-1). A manifest that doesn't parse refuses
/// (`manifest.needs_repair`): the facts would be wrong.
async fn locked_paths(
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
) -> Result<Vec<String>, ErrorBody> {
    let folder = format!("projects/{project}/assets/{asset_id}");
    let found: BTreeSet<String> = open
        .store
        .asset_locks(&folder, None)
        .await
        .map_err(|e| e.to_error(""))?
        .into_iter()
        .flat_map(|(_, locks)| locks)
        .map(|entry| {
            let entry = entry.replace('\\', "/");
            format!("{folder}/{}", entry.trim_start_matches('/'))
        })
        .collect();
    Ok(found.into_iter().collect())
}

/// `asset.trash`'s core-internal meta (P4b-R9, P4b-R33; Appendix H): it asks every caller, it
/// touches the asset's folder (`delete`), and its facts are [`trash_facts`].
fn trash_meta(services: &AssetServices) -> ToolMeta {
    let services = services.clone();
    ToolMeta {
        confirm_policy: ConfirmPolicy::EveryCaller,
        touches: vec![TouchDecl {
            template: "projects/{project}/assets/{asset_id}/",
            access: TouchAccess::Delete,
        }],
        facts: Some(facts_fn(move |i| {
            let services = services.clone();
            Box::pin(async move { trash_facts(&services, i).await })
        })),
        stored: None,
        finished: None,
        replay: None,
    }
}

async fn trash(
    ctx: &CallCtx,
    services: &AssetServices,
    args: AssetArgs,
) -> Result<(TrashResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let open = a.open.clone();
    // Checked again at the run: the approved retry's facts check passed moments ago, but the
    // run is what moves (P4b-R24).
    live_folder(&open, &a.project, &a.asset_id)
        .await
        .map_err(|e| traced(ctx, e))?;
    not_in_use(services, &open, &a.project, &a.asset_id)
        .await
        .map_err(|e| traced(ctx, e))?;
    // The version lock without waiting: held means a sign-off (or a repair) is working on the
    // asset now.
    let guard = a
        .store()
        .version_lock(&a.project, &a.asset_id)
        .try_lock_owned()
        .map_err(|_| traced(ctx, in_use_error(InUse::Signoff)))?;
    // The dependents at the move (Task 10 audit L6): one added since the facts were checked
    // is reported here.
    let dependents = dependents_of(&open, &a.project, &a.asset_id)
        .await
        .map_err(|e| traced(ctx, e))?;
    let record = a
        .store()
        .trash(&a.dir, ASSET_TRASH_REASON)
        .await
        .map_err(|e| e.to_error(&ctx.trace_id))?;
    drop(guard);
    ctx.events.publish(
        &a.topic(),
        json!({"kind": "trashed", "entry_id": record.entry_id}),
    );
    ctx.events.publish(
        &format!("project:{}", a.project),
        json!({"kind": "trashed", "asset_id": a.asset_id, "entry_id": record.entry_id}),
    );
    let summary = format!(
        "moved {} to the trash (entry {})",
        a.asset_id, record.entry_id
    );
    Ok((
        TrashResult {
            entry_id: record.entry_id,
            dependents,
        },
        summary,
    ))
}

/// `app/asset.ai_edit`'s edit (P4b-R17, LT-01; Appendix H "Attribution"; the router and
/// `Dispatcher::ai_edit` check the caller): the latest `human_edits[]` entry of
/// `<project>/<asset_id>` with this asset-relative `path` and SHA-256 (with or without
/// `sha256:`) gets `actor: {kind: "claude_code"}` and `relabelled: {utc}`, through one
/// hash-checked manifest edit. Only that entry changes: nothing relabels in bulk, and no other
/// entry, file or index row is touched. The result is the entry as the manifest now holds it.
///
/// # Errors
/// `params.invalid` for a name that isn't a project slug or an asset id; `project.unknown`;
/// `asset.unknown` when the asset has no manifest, or no entry has that path and SHA-256
/// (nothing is written); the store's errors (`manifest.needs_repair`, …).
pub(crate) async fn ai_edit(
    open: &OpenWorkspace,
    project: &str,
    p: &lil_protocol::app::AiEditParams,
    trace_id: &str,
    who: Writer,
) -> Result<lil_protocol::app::AiEditResult, ErrorBody> {
    let manifest = app_manifest_path(open, project, &p.asset_id, trace_id).await?;
    let error = |e: StoreError| e.to_error(trace_id);
    // What is missing first, then the file it names and the asset, each last on its line.
    let unknown = |what: &str, file: Option<&str>| {
        let file = file.map_or(" ".to_string(), |f| format!(" The file: {f}\n"));
        ErrorBody::new(
            &ASSET_UNKNOWN,
            format!(
                "The asset has {what}; asset.get lists its human_edits.{file}The asset: \
                 {project}/{}",
                p.asset_id
            ),
            trace_id,
        )
    };
    if read_manifest(&open.store, &manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown("no manifest", None));
    }
    let agent = lil_schema::Actor {
        kind: lil_schema::ActorKind::ClaudeCode,
        task_id: None,
        conversation_id: None,
        session_id: None,
    };
    let utc = lil_schema::time::rfc3339(open.store.now_utc());
    let found = std::sync::atomic::AtomicBool::new(false);
    let edit = |m: &mut Manifest| -> Result<(), StoreError> {
        let set = m.set_human_edit_actor(&p.path, &p.sha256, &agent, &utc);
        found.store(set, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    };
    let (after, _) = open
        .store
        .edit_manifest(&manifest, &edit, who)
        .await
        .map_err(error)?;
    let want = bare_sha256(&p.sha256);
    let entry = found
        .load(std::sync::atomic::Ordering::SeqCst)
        .then(|| {
            after
                .get("human_edits")?
                .as_array()?
                .iter()
                .rev()
                .find(|e| {
                    e["path"].as_str() == Some(p.path.as_str())
                        && e["sha256"].as_str().and_then(bare_sha256) == want
                })
        })
        .flatten();
    let Some(entry) = entry else {
        return Err(unknown(
            "no human edit of this file with that SHA-256",
            Some(&p.path),
        ));
    };
    Ok(lil_protocol::app::AiEditResult {
        human_edit: entry.clone(),
    })
}

/// The manifest path of `project`/`asset_id` for an `app/asset.*` method ([`ai_edit`],
/// [`trust`]), once the names are checked and the project is there.
///
/// # Errors
/// `params.invalid` for a name that isn't a project slug or an asset id; `project.unknown`;
/// the store's read error.
async fn app_manifest_path(
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
    trace_id: &str,
) -> Result<WsPath, ErrorBody> {
    let invalid = |why: &str| ErrorBody::new(&PARAMS_INVALID, why, trace_id);
    if !is_slug(project) {
        return Err(invalid(NOT_A_SLUG).about(json!({ "project": project })));
    }
    if !is_asset_id(asset_id) {
        return Err(invalid(NOT_AN_ASSET_ID).about(named(project, asset_id)));
    }
    let error = |e: StoreError| e.to_error(trace_id);
    if read_project(&open.store, project).await.map_err(error)? == ProjectFile::Missing {
        let mut e = unknown_project(project);
        e.trace_id = trace_id.to_string();
        return Err(e);
    }
    WsPath::parse(&format!(
        "projects/{project}/assets/{asset_id}/{asset_id}.manifest.json"
    ))
    .map_err(error)
}

/// `app/asset.trust {project?, asset_id, paths?}` (ARCH-060; Appendix H "Trust"; P4b-R28),
/// the one call that clears a trust record: in `open`'s `project` (resolved by the caller), each
/// untrusted record of `paths` (every untrusted record of the asset when `paths` is left out)
/// becomes `trusted` with `marked_trusted: {utc}`, its sources kept, through one hash-checked
/// manifest edit. The result lists the paths it changed, in the order asked (`trust` map order
/// without `paths`); a path that is trusted already (marked earlier, or a file the suite made,
/// which has no record) is left out without an error. Nothing else is touched.
///
/// # Errors
/// `params.invalid` for a name that isn't a project slug or an asset id; `project.unknown`;
/// `asset.unknown` when the asset has no manifest, or a path is neither in its `trust` map
/// nor a file its manifest names (a run file, a sealed file in `hashes`, a `human_edits[]`
/// entry), and then nothing is written; the store's errors (`manifest.needs_repair`, …).
pub(crate) async fn trust(
    open: &OpenWorkspace,
    project: &str,
    p: &lil_protocol::app::AssetTrustParams,
    trace_id: &str,
    who: Writer,
) -> Result<lil_protocol::app::AssetTrustResult, ErrorBody> {
    let manifest = app_manifest_path(open, project, &p.asset_id, trace_id).await?;
    let error = |e: StoreError| e.to_error(trace_id);
    // What is missing first, then the file it names and the asset, each last on its line.
    let unknown = |what: &str, file: Option<&str>| {
        let file = file.map_or(" ".to_string(), |f| format!(" The file: {f}\n"));
        ErrorBody::new(
            &ASSET_UNKNOWN,
            format!(
                "The asset has {what}; asset.get lists its trust records.{file}The asset: \
                 {project}/{}",
                p.asset_id
            ),
            trace_id,
        )
    };
    let utc = lil_schema::time::rfc3339(open.store.now_utc());
    // What the edit found: the paths it marked, or the file it doesn't have (`None`: no
    // manifest), so it wrote nothing.
    let found: std::sync::Mutex<Result<Vec<String>, Option<String>>> =
        std::sync::Mutex::new(Ok(Vec::new()));
    let edit = |m: &mut Manifest| -> Result<(), StoreError> {
        let marked = if m.get("asset_id").is_none() {
            Err(None)
        } else {
            mark_trusted(m, p.paths.as_deref(), &utc).map_err(Some)
        };
        let refused = marked.is_err();
        *found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = marked;
        if refused {
            // Nothing is written; the caller answers `asset.unknown`.
            return Err(StoreError::Invalid("unknown path".to_string()));
        }
        Ok(())
    };
    if read_manifest(&open.store, &manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown("no manifest", None));
    }
    let edited = open.store.edit_manifest(&manifest, &edit, who).await;
    let found = found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match (edited, found) {
        (_, Err(None)) => Err(unknown("no manifest", None)),
        (_, Err(Some(path))) => Err(unknown("no such file in its manifest", Some(&path))),
        (Err(e), Ok(_)) => Err(error(e)),
        (Ok(_), Ok(trusted)) => Ok(lil_protocol::app::AssetTrustResult { trusted }),
    }
}

/// Marks the untrusted records of `paths` (every record when `None`) of `m` as trusted at
/// `utc` ([`trust`]); the record keys it changed, each once. A path finds its record without
/// regard to case (`record::trust_key`, as the seal matches names). `Err(path)` for the first
/// path that is neither in the `trust` map nor a file the manifest names, and then `m` is
/// unchanged.
fn mark_trusted(
    m: &mut Manifest,
    paths: Option<&[String]>,
    utc: &str,
) -> Result<Vec<String>, String> {
    let wanted: Vec<String> = match paths {
        Some(paths) => {
            let mut keys = Vec::new();
            for path in paths {
                match trust_key(m, path) {
                    Some(key) => keys.push(key),
                    // A file the suite made: trusted already.
                    None if names_file(m, path) => {}
                    None => return Err(path.clone()),
                }
            }
            keys
        }
        None => match m.get("trust") {
            Some(Value::Object(records)) => records.keys().cloned().collect(),
            _ => Vec::new(),
        },
    };
    let mut changed: Vec<String> = Vec::new();
    for path in wanted {
        let Some(mut record) = m.trust(&path) else {
            continue;
        };
        if record.state == TrustState::Trusted || changed.contains(&path) {
            continue;
        }
        record.state = TrustState::Trusted;
        record.marked_trusted = Some(utc.to_string());
        m.set_trust(&path, Some(&record));
        changed.push(path);
    }
    Ok(changed)
}

/// Whether `m` names the asset-relative `path` as one of its files: a run file, a sealed file
/// (a `hashes` key) or a `human_edits[]` entry (without regard to case, as [`path_key`] folds).
fn names_file(m: &Manifest, path: &str) -> bool {
    let view = m.view();
    let key = path_key(path);
    let same = |p: &str| path_key(p) == key;
    view.candidate_runs
        .iter()
        .flat_map(|r| &r.files)
        .any(|f| same(&f.path))
        || view.human_edits.iter().any(|e| same(&e.path))
        || matches!(m.get("hashes"), Some(Value::Object(h)) if h.keys().any(|k| same(k)))
}

/// Registers `asset.import`, `asset.collect`, `asset.signoff`, `asset.request_signoff`,
/// `asset.pin_input`, `asset.deprecate`, `asset.mark`, `asset.accept_move`,
/// `asset.make_independent` and `asset.trash` (module `workspace`). `services` are the
/// late-bound asset services (P4b-R32): `asset.trash` checks its asset's use through them, and
/// `asset.mark` and `asset.signoff` give the pick log their `thumbs` (CORE-176).
pub fn register_asset_tools(reg: &mut Registry, services: &AssetServices) {
    let importing = services.clone();
    reg.register(typed_tool(
        "asset.import",
        IMPORT_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: ImportArgs| {
            let services = importing.clone();
            Box::pin(async move { import(ctx, &services, args).await })
        },
    ));
    let collecting = services.clone();
    reg.register(typed_tool(
        "asset.collect",
        COLLECT_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: AssetArgs| {
            let services = collecting.clone();
            Box::pin(async move { collect(ctx, &services, args).await })
        },
    ));
    let signing = services.clone();
    reg.register(typed_tool(
        "asset.signoff",
        SIGNOFF_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: SignoffArgs| {
            let services = signing.clone();
            Box::pin(async move { signoff(ctx, &services, args).await })
        },
    ));
    let restoring = services.clone();
    reg.register(typed_tool(
        "asset.restore_version",
        RESTORE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: RestoreArgs| {
            let services = restoring.clone();
            Box::pin(async move { restore_version(ctx, &services, args).await })
        },
    ));
    reg.register(typed_tool(
        "asset.request_signoff",
        REQUEST_SIGNOFF_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: AssetArgs| Box::pin(request_signoff(ctx, args)),
    ));
    reg.register(typed_tool(
        "asset.pin_input",
        PIN_INPUT_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: PinArgs| Box::pin(pin_input(ctx, args)),
    ));
    reg.register(typed_tool(
        "asset.deprecate",
        DEPRECATE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: DeprecateArgs| Box::pin(deprecate(ctx, args)),
    ));
    let marking = services.clone();
    reg.register(typed_tool(
        "asset.mark",
        MARK_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: MarkArgs| {
            let services = marking.clone();
            Box::pin(async move { mark(ctx, &services, args).await })
        },
    ));
    reg.register(typed_tool(
        "asset.accept_move",
        ACCEPT_MOVE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: AssetArgs| Box::pin(accept_move(ctx, args)),
    ));
    reg.register(typed_tool(
        "asset.make_independent",
        MAKE_INDEPENDENT_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: AssetArgs| Box::pin(make_independent(ctx, args)),
    ));
    let trashing = services.clone();
    reg.register_with(
        typed_tool(
            "asset.trash",
            TRASH_DESCRIPTION,
            EffectClass::Destructive,
            WORKSPACE_MODULE,
            move |ctx, args: AssetArgs| {
                let services = trashing.clone();
                Box::pin(async move { trash(ctx, &services, args).await })
            },
        ),
        trash_meta(services),
    );
}
