//! Putting an orphan back (CORE-038; PDF-R19; Appendix M "Orphans"): an orphan whose every
//! file matches, by SHA-256, a file one open run of an asset recorded, and whose every such
//! file is missing from its place, goes back where it belongs.
//!
//! [`Store::put_back_orphan`] works on one orphan that [`Store::orphans`] lists:
//! - an orphan in a sealed `v<semver>/` folder is refused: sealed folders are never changed
//!   (CORE-026). So is one in the legacy workspace data folder, where nothing is moved (R4);
//! - every file under it (links and OS metadata files are left out and stay where they are) is
//!   hashed; a cloud-only file is never read, and refuses;
//! - the open runs it may belong to are its own asset's, or, for an orphan outside any asset
//!   (a staging leftover), every asset's. A run matches when each file of the orphan pairs with
//!   a different file the run recorded with the same `sha256` (one of the same name first),
//!   whose place under the asset's `candidates/` is free. A file without a recorded hash, a
//!   file whose hash no run recorded (a human edit), or a place that is taken (nothing is
//!   overwritten) makes the run not match. Exactly one run must match: none, or more than one,
//!   and nothing moves, so a partial match stays listed;
//! - under the asset's version lock and after the git gate, each file moves with `move_new`
//!   (never over a file), the folders it needs are made, and the orphan's folders it leaves
//!   empty are removed. A move that fails, or a file that can't be read or changed once moved,
//!   takes every move back;
//! - nothing moves through a link: every path of the moves is checked with
//!   [`Store::refuse_links`] before the first one, and again before a rollback or an undo.
//!
//! [`PutBack`] records every move, so [`Store::undo_put_backs`] restores the exact earlier
//! state, all or nothing: every file of every put-back is checked first ([`Store::check_undo`]:
//! it still holds its hash and its old place is free, or it is back already), and one that
//! fails refuses the whole undo with nothing moved. Then each file moves back, the emptied
//! folders are made again and the folders the put-back made go once empty. Nothing is ever
//! deleted: only empty folders are removed. An undo that stopped part-way (a file call that
//! failed) can run again: a file already back is skipped.
//!
//! Recovery ([`Store::recover`]) puts back every listed orphan that matches so, and returns what
//! it did in [`RecoveryReport::put_back`](super::RecoveryReport::put_back). Every call to the
//! workspace waits for it, so it reads the open runs once, hashes only an orphan that could
//! match (a run still misses as many files as it holds, and the file read last is one of them),
//! and never waits for git: while git works, the put-backs are left for the next open. An orphan
//! whose last put-back you undid, whoever made it, isn't put back again
//! ([`Store::with_undone_put_backs`]); it stays listed. Nor is any orphan when a put-back can't
//! be recorded as a fix run you can undo. When the record of what you undid was lost
//! ([`Store::with_undone_known_since`]), it puts back only an orphan made since: each of its
//! files was both created and last changed after that. A move keeps both times and a copy the
//! second, so an old file moved or copied since counts as old and stays listed for the button.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lil_platform::names::LEGACY_WORKSPACE_DIR;
use lil_schema::{Manifest, ManifestView};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::fsops;
use super::git_gate::GIT_WAIT;
use super::order::{asset_manifests, list};
use super::paths::{Writer, WsPath, path_key, writable};
use super::trash::in_version_folder;
use super::versions::files_under;
use super::write::{ChangeKind, Seen, Store, StoreEvent, blocking};

/// One file a put-back moved, workspace-relative with `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Moved {
    pub from: String,
    pub to: String,
    pub sha256: String,
}

/// What one put-back did (module docs), all paths workspace-relative with `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PutBack {
    /// The orphan, as [`Store::orphans`] lists it.
    pub orphan: String,
    /// The asset folder and the open run its files went back to.
    pub asset: String,
    pub run: String,
    pub moved: Vec<Moved>,
    /// The folders it made for the files, the outermost first.
    #[serde(default)]
    pub made: Vec<String>,
    /// The orphan's folders it left empty and removed, the innermost first.
    #[serde(default)]
    pub emptied: Vec<String>,
}

impl PutBack {
    /// Whether `other` put back the same orphan: the same path, holding the same files.
    pub fn same_orphan(&self, other: &PutBack) -> bool {
        self.of(
            &other.orphan,
            other.moved.iter().map(|m| (&*m.from, &*m.sha256)),
        )
    }

    /// Whether it put back the orphan `orphan` holding exactly `files`, each a workspace path
    /// and its hash.
    fn of<'a>(&self, orphan: &str, files: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
        let of = |(from, sha256): (&str, &str)| (path_key(from), sha256.to_string());
        path_key(&self.orphan) == path_key(orphan)
            && self
                .moved
                .iter()
                .map(|m| of((&m.from, &m.sha256)))
                .collect::<HashSet<_>>()
                == files.map(of).collect()
    }
}

/// A file of the orphan: its path below the orphan (its name for a one-file orphan), its
/// workspace path and its hash.
struct Found {
    name: String,
    rel: WsPath,
    sha256: String,
}

/// An open run, with its asset folder.
type OpenRun = (String, lil_schema::CandidateRun);

/// What recovery compares every orphan with, read once.
struct AtRecovery {
    /// The open runs that still miss a recorded file.
    runs: Vec<OpenRun>,
    /// Of each of `runs`, the recorded hashes of the files that aren't in their place.
    missing: Vec<Vec<String>>,
}

impl AtRecovery {
    /// The missing files' hashes of each run `orphan` may belong to (module docs).
    fn wanted(&self, orphan: &WsPath) -> Vec<&[String]> {
        let own = asset_of(orphan.as_str()).map(|(asset, ..)| path_key(&asset));
        self.runs
            .iter()
            .zip(&self.missing)
            .filter(|((asset, _), _)| own.as_ref().is_none_or(|own| *own == path_key(asset)))
            .map(|(_, missing)| missing.as_slice())
            .collect()
    }
}

/// The moves of one matching run.
struct Matched {
    asset: String,
    run: String,
    moves: Vec<(WsPath, WsPath, String)>,
}

/// `projects/<p>/assets/<a>` of a path in an asset folder, and its project and asset id.
fn asset_of(rel: &str) -> Option<(String, String, String)> {
    let parts: Vec<&str> = rel.split('/').collect();
    (parts.len() >= 4
        && parts[0].eq_ignore_ascii_case("projects")
        && parts[2].eq_ignore_ascii_case("assets"))
    .then(|| {
        (
            parts[..4].join("/"),
            parts[1].to_string(),
            parts[3].to_string(),
        )
    })
}

/// Whether `rel` is in the root's legacy workspace data folder (R4).
fn in_legacy_dir(rel: &str) -> bool {
    rel.split('/')
        .next()
        .is_some_and(|first| first.eq_ignore_ascii_case(LEGACY_WORKSPACE_DIR))
}

/// The file name of a `/`-separated path.
fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether the file at `path` was created and last changed after `since` (ms since the Unix
/// epoch); a time that can't be read says no.
fn made_after(path: &Path, since: i64) -> bool {
    let after = |t: std::io::Result<SystemTime>| {
        t.is_ok_and(|t| {
            t.duration_since(UNIX_EPOCH)
                .is_ok_and(|d| i64::try_from(d.as_millis()).is_ok_and(|ms| ms > since))
        })
    };
    std::fs::symlink_metadata(path).is_ok_and(|m| after(m.created()) && after(m.modified()))
}

impl Store {
    /// Puts the orphan `orphan` back (module docs), when it is one of `listed` (as
    /// [`Store::orphans`] lists them) and every file of it matches one open run.
    ///
    /// # Errors
    /// Why nothing was moved, in plain words: a read-only workspace, a path that isn't listed,
    /// a sealed or legacy folder, a cloud-only file, no run or more than one run that matches,
    /// a place that is taken, or a file call that failed (the moves made are taken back).
    pub async fn put_back_orphan(
        &self,
        orphan: &WsPath,
        listed: &[WsPath],
    ) -> Result<PutBack, String> {
        self.put_back_among(orphan, listed, None).await
    }

    /// [`Store::put_back_orphan`]; with `recovery`, matched against the runs it holds, and as
    /// the module docs say of recovery.
    async fn put_back_among(
        &self,
        orphan: &WsPath,
        listed: &[WsPath],
        recovery: Option<&AtRecovery>,
    ) -> Result<PutBack, String> {
        self.writable_store()
            .map_err(|_| "the workspace is open read-only; nothing was moved".to_string())?;
        if !listed.iter().any(|l| l.key() == orphan.key()) {
            return Err(format!("not an orphan the workspace lists: {orphan}"));
        }
        if in_version_folder(orphan) {
            return Err(format!(
                "a sealed version folder, which is never changed, so it stays listed: {orphan}"
            ));
        }
        if in_legacy_dir(orphan.as_str()) {
            return Err(format!(
                "in the workspace's data folder from before the rename, where nothing is moved, \
                 so it stays listed: {orphan}"
            ));
        }
        self.refuse_links(orphan).await.map_err(|e| e.to_string())?;
        let files = self
            .orphan_files(orphan, recovery.map(|r| r.wanted(orphan)))
            .await?;
        if files.is_empty() {
            return Err(format!("nothing in it to put back: {orphan}"));
        }
        if recovery.is_some()
            && self
                .undone_put_backs()
                .unwrap_or_default()
                .iter()
                .any(|undone| {
                    let files = files.iter().map(|f| (f.rel.as_str(), &*f.sha256));
                    undone.of(orphan.as_str(), files)
                })
        {
            return Err(format!(
                "you undid its last put-back, so it stays listed: {orphan}"
            ));
        }
        if let (Some(_), Some(since)) = (recovery, self.undone_known_since) {
            let paths: Vec<_> = files.iter().map(|f| f.rel.abs(self.root())).collect();
            let made_since = move || Ok(paths.iter().all(|path| made_after(path, since)));
            if !blocking(made_since).await.unwrap_or(false) {
                return Err(format!(
                    "it was there before the record of what you undid was lost, so it stays \
                     listed: {orphan}"
                ));
            }
        }
        let matched = self
            .match_run(orphan, &files, recovery.map(|r| &*r.runs))
            .await?;
        for (_, to, _) in &matched.moves {
            writable(to, Writer::Other).map_err(|e| e.to_string())?;
            self.check_locks(to).await.map_err(|e| e.to_string())?;
        }
        let (_, project, asset_id) =
            asset_of(&matched.asset).ok_or_else(|| format!("not an asset: {}", matched.asset))?;
        let _sealing = self.version_lock(&project, &asset_id).lock_owned().await;
        // Taken right after the version lock, as a sign-off's seal takes it: a backup that pauses
        // the writes would otherwise wait for a put-back that waits for that sign-off. Git is
        // waited for inside, as it may start while a pause lasts.
        crate::write_gate::writing(async {
            if recovery.is_none() {
                self.git_gate()
                    .wait_clear(GIT_WAIT)
                    .await
                    .map_err(|e| e.to_string())?;
            } else if self.git_gate().is_busy() {
                return Err(format!(
                    "git is working on the workspace, so it is left for the next open: {orphan}"
                ));
            }
            self.move_back(orphan, matched).await
        })
        .await
    }

    /// Every file of `orphan` with its hash (module docs). With `wanted`, the hashes each run it
    /// may belong to still misses, it stops as soon as no run can match.
    async fn orphan_files(
        &self,
        orphan: &WsPath,
        wanted: Option<Vec<&[String]>>,
    ) -> Result<Vec<Found>, String> {
        let no_match = || format!("no open run misses these files, so it stays listed: {orphan}");
        let could_hold = |files: usize| {
            wanted
                .as_ref()
                .is_none_or(|w| w.iter().any(|missing| missing.len() >= files))
        };
        if !could_hold(1) {
            return Err(no_match());
        }
        let abs = orphan.abs(self.root());
        let seen = self
            .see_hash(&abs)
            .await
            .map_err(|e| format!("can't be read ({e}): {orphan}"))?;
        let listed: Vec<(String, PathBuf)> = match seen {
            Seen::Found(h) => {
                return Ok(vec![Found {
                    name: orphan.file_name().to_string(),
                    rel: orphan.clone(),
                    sha256: h.sha256,
                }]);
            }
            Seen::Folder => {
                let dir = abs.clone();
                blocking(move || files_under(&dir))
                    .await
                    .map_err(|e| format!("can't be listed ({e}): {orphan}"))?
            }
            Seen::Missing => return Err(format!("there is nothing there: {orphan}")),
            Seen::Link => return Err(format!("a link, which is never followed: {orphan}")),
            Seen::Placeholder => {
                return Err(format!(
                    "a cloud-only file, which is never downloaded to be checked: {orphan}"
                ));
            }
        };
        if !could_hold(listed.len()) {
            return Err(no_match());
        }
        let mut found = Vec::new();
        for (name, path) in listed {
            let rel = WsPath::from_disk(format!("{}/{name}", orphan.as_str()));
            match self.see_hash(&path).await {
                Ok(Seen::Found(h)) => {
                    if wanted
                        .as_ref()
                        .is_some_and(|w| !w.iter().any(|missing| missing.contains(&h.sha256)))
                    {
                        return Err(no_match());
                    }
                    found.push(Found {
                        name,
                        rel,
                        sha256: h.sha256,
                    });
                }
                Ok(Seen::Placeholder) => {
                    return Err(format!(
                        "a cloud-only file, which is never downloaded to be checked, so nothing \
                         was moved: {rel}"
                    ));
                }
                Ok(_) => {}
                Err(e) => {
                    return Err(format!(
                        "a file can't be read ({e}), so nothing was moved: {rel}"
                    ));
                }
            }
        }
        Ok(found)
    }

    /// The one open run every file of `orphan` matches (module docs).
    async fn match_run(
        &self,
        orphan: &WsPath,
        files: &[Found],
        runs: Option<&[OpenRun]>,
    ) -> Result<Matched, String> {
        let own = asset_of(orphan.as_str()).map(|(asset, ..)| asset);
        let read;
        let runs = match runs {
            Some(runs) => runs,
            None => {
                let assets = match &own {
                    Some(asset) => vec![asset.clone()],
                    None => self.every_asset().await?,
                };
                read = self.open_runs(assets).await;
                &read
            }
        };
        let mut matched: Vec<Matched> = Vec::new();
        let mut why = None;
        let own = own.map(|a| path_key(&a));
        for (asset, run) in runs {
            if own.as_ref().is_some_and(|own| *own != path_key(asset)) {
                continue;
            }
            match self.pair(asset, run, files).await {
                Ok(moves) => matched.push(Matched {
                    asset: asset.clone(),
                    run: run.run_id.clone(),
                    moves,
                }),
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        match matched.len() {
            1 => Ok(matched.pop().expect("one match")),
            // Two reasons, each on its own line with its path last (Appendix M "App reports").
            0 => Err(format!(
                "not every file matches a file an open run recorded, with its place free, so \
                 nothing was moved and it stays listed: {orphan}\n{}",
                why.unwrap_or_else(|| "no open run recorded these files".to_string())
            )),
            n => Err(format!(
                "it matches {n} open runs, so where it belongs can't be told; nothing was moved \
                 and it stays listed: {orphan}"
            )),
        }
    }

    /// Each file of the orphan paired with a different recorded file of `run` (same hash, a
    /// free place under the asset's `candidates/`), the one of the same name first.
    async fn pair(
        &self,
        asset: &str,
        run: &lil_schema::CandidateRun,
        files: &[Found],
    ) -> Result<Vec<(WsPath, WsPath, String)>, String> {
        let candidates = path_key(&format!("{asset}/candidates/"));
        let mut used: HashSet<usize> = HashSet::new();
        let mut moves = Vec::new();
        for file in files {
            let mut options: Vec<(usize, &lil_schema::CandidateFile)> = run
                .files
                .iter()
                .enumerate()
                .filter(|(i, f)| !used.contains(i) && f.sha256.as_deref() == Some(&*file.sha256))
                .collect();
            options.sort_by_key(|(_, f)| name_of(&f.path) != name_of(&file.name));
            let mut place = None;
            for (i, recorded) in options {
                let Ok(to) = WsPath::parse(&format!("{asset}/{}", recorded.path)) else {
                    continue;
                };
                if !to.key().starts_with(&candidates) {
                    continue;
                }
                if !matches!(self.see_hash(&to.abs(self.root())).await, Ok(Seen::Missing)) {
                    continue;
                }
                place = Some((i, to));
                break;
            }
            let Some((i, to)) = place else {
                return Err(format!(
                    "no free file of run {} matches: {}",
                    run.run_id, file.rel
                ));
            };
            used.insert(i);
            moves.push((file.rel.clone(), to, file.sha256.clone()));
        }
        Ok(moves)
    }

    /// The open runs of the asset folders `assets`, each with its asset folder.
    async fn open_runs(&self, assets: Vec<String>) -> Vec<OpenRun> {
        let mut runs = Vec::new();
        for asset in assets {
            let Some(view) = self.asset_view(&asset).await else {
                continue;
            };
            for run in view.candidate_runs.into_iter().filter(|r| r.is_open()) {
                runs.push((asset.clone(), run));
            }
        }
        runs
    }

    /// Every asset folder of the workspace, `projects/<p>/assets/<a>`.
    async fn every_asset(&self) -> Result<Vec<String>, String> {
        let root = self.root().to_path_buf();
        blocking(move || {
            let mut assets = Vec::new();
            for project in list(&root.join("projects"))?
                .into_iter()
                .filter(|p| p.folder)
            {
                for asset in list(&project.path.join("assets"))?
                    .into_iter()
                    .filter(|a| a.folder)
                {
                    assets.push(format!("projects/{}/assets/{}", project.name, asset.name));
                }
            }
            Ok(assets)
        })
        .await
        .map_err(|e| format!("the assets can't be listed: {e}"))
    }

    /// The manifest of the asset folder `asset`, as the orphan list reads it; `None` when it
    /// has none or it can't be read.
    async fn asset_view(&self, asset: &str) -> Option<ManifestView> {
        let id = name_of(asset).to_string();
        let (probe, dir) = (self.probe().clone(), WsPath::from_disk(asset.to_string()));
        let abs = dir.abs(self.root());
        let names = blocking(move || asset_manifests(probe.as_ref(), &abs, &[id.as_str()]))
            .await
            .ok()?;
        let name = names.into_iter().next()?;
        let bytes = self
            .read(&WsPath::from_disk(format!("{asset}/{name}")))
            .await
            .ok()??;
        let text = std::str::from_utf8(&bytes).ok()?;
        Manifest::parse(text).ok().map(|(m, _)| m.view())
    }

    /// The moves of `matched`, the folders made and emptied (module docs).
    async fn move_back(&self, orphan: &WsPath, matched: Matched) -> Result<PutBack, String> {
        for (from, to, _) in &matched.moves {
            self.refuse_linked_move(from, to).await?;
        }
        let mut done = PutBack {
            orphan: orphan.as_str().to_string(),
            asset: matched.asset.clone(),
            run: matched.run.clone(),
            moved: Vec::new(),
            made: Vec::new(),
            emptied: Vec::new(),
        };
        let mut events = Vec::new();
        for (from, to, sha256) in &matched.moves {
            if let Err(e) = self.move_one(from, to, sha256, &mut done).await {
                // The words first, each reason on its own line with its paths last (Appendix
                // M "App reports").
                let back = self.undo_moves(&done).await;
                return Err(match back {
                    Ok(()) => format!(
                        "a file couldn't be moved back, and the files moved so far went back: \
                         {from} to {to}\n{e}"
                    ),
                    Err(more) => format!(
                        "a file couldn't be moved back, and taking the moves back failed too: \
                         {from} to {to}\n{e}\n{more}"
                    ),
                });
            }
            events.push(StoreEvent {
                identity: self.identity(to).await.ok(),
                path: to.clone(),
                kind: ChangeKind::MovedFrom(from.clone()),
                sha256: Some(sha256.clone()),
            });
        }
        done.emptied = self.remove_emptied(orphan, &done.moved).await;
        self.emit(events).await;
        tracing::info!(orphan = %orphan, run = %done.run, files = done.moved.len(), "an orphan was put back");
        Ok(done)
    }

    /// Refuses the move of `from` to `to` when either goes through a link: the move would reach
    /// outside the workspace ([`Store::refuse_links`]).
    async fn refuse_linked_move(&self, from: &WsPath, to: &WsPath) -> Result<(), String> {
        for rel in [from, to] {
            self.refuse_links(rel).await.map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Moves `from` to the free place `to` (making its folders), recording both in `done` as
    /// they are made, then checks it still holds `sha256`. On an error the caller takes back
    /// what `done` records, this file too when it had moved.
    async fn move_one(
        &self,
        from: &WsPath,
        to: &WsPath,
        sha256: &str,
        done: &mut PutBack,
    ) -> std::io::Result<()> {
        let (from_abs, to_abs) = (from.abs(self.root()), to.abs(self.root()));
        // The folders that aren't there yet, the outermost first.
        let mut missing = Vec::new();
        let mut at = to.parent().map(str::to_string);
        while let Some(dir) = at {
            let rel = WsPath::from_disk(dir.clone());
            if !matches!(self.see_hash(&rel.abs(self.root())).await?, Seen::Missing) {
                break;
            }
            missing.push(dir.clone());
            at = rel.parent().map(str::to_string);
        }
        missing.reverse();
        for dir in missing {
            let abs = WsPath::from_disk(dir.clone()).abs(self.root());
            blocking(move || fsops::create_dir_new(&abs)).await?;
            done.made.push(dir);
        }
        let (a, b) = (from_abs.clone(), to_abs.clone());
        self.fs_retry_move(None, &from_abs, move || fsops::move_new(&a, &b))
            .await?;
        done.moved.push(Moved {
            from: from.as_str().to_string(),
            to: to.as_str().to_string(),
            sha256: sha256.to_string(),
        });
        match self.see_hash(&to_abs).await? {
            Seen::Found(h) if h.sha256 == sha256 => Ok(()),
            _ => Err(std::io::Error::other("it changed while it was moved")),
        }
    }

    /// Removes the folders of `orphan` that the moves left empty, the innermost first, and
    /// returns them. A folder that still holds anything stays.
    async fn remove_emptied(&self, orphan: &WsPath, moved: &[Moved]) -> Vec<String> {
        let root = path_key(orphan.as_str());
        let mut dirs: Vec<String> = Vec::new();
        for m in moved {
            let mut at = m.from.rsplit_once('/').map(|(d, _)| d.to_string());
            while let Some(dir) = at {
                let key = path_key(&dir);
                if key != root && !key.starts_with(&format!("{root}/")) {
                    break;
                }
                if !dirs.contains(&dir) {
                    dirs.push(dir.clone());
                }
                at = dir.rsplit_once('/').map(|(d, _)| d.to_string());
            }
        }
        dirs.sort_by_key(|d| std::cmp::Reverse(d.matches('/').count()));
        let mut emptied = Vec::new();
        for dir in dirs {
            let abs = WsPath::from_disk(dir.clone()).abs(self.root());
            if blocking(move || fsops::remove_empty_dir(&abs))
                .await
                .is_ok()
            {
                emptied.push(dir);
            }
        }
        emptied
    }

    /// Whether `put_back` can be undone now (module docs): every file it moved is still at its
    /// place with its hash and its old place is free, or it is back already, and no path of the
    /// moves goes through a link. It only reads.
    ///
    /// # Errors
    /// Why it can't be undone, naming the file.
    pub async fn check_undo(&self, put_back: &PutBack) -> Result<(), String> {
        if asset_of(&put_back.asset).is_none() {
            return Err(format!("not an asset folder: {}", put_back.asset));
        }
        for m in &put_back.moved {
            let (to, from) = (self.rel(&m.to)?, self.rel(&m.from)?);
            self.refuse_linked_move(&to, &from).await?;
            let now = self.sha256_at(&to).await?;
            let before = self.sha256_at(&from).await?;
            if now.is_none() && before.as_deref() == Some(m.sha256.as_str()) {
                continue;
            }
            if now.as_deref() != Some(m.sha256.as_str()) {
                return Err(format!(
                    "a file changed or went since it was put back, so it is left as it is: {to}"
                ));
            }
            if before.is_some()
                || !matches!(
                    self.see_hash(&from.abs(self.root())).await,
                    Ok(Seen::Missing)
                )
            {
                return Err(format!(
                    "something is where a file was, which is never overwritten: {from}"
                ));
            }
        }
        Ok(())
    }

    /// Undoes `put_back` ([`Store::undo_put_backs`] of it alone).
    ///
    /// # Errors
    /// As [`Store::undo_put_backs`].
    pub async fn undo_put_back(&self, put_back: &PutBack) -> Result<(), String> {
        self.undo_put_backs(std::slice::from_ref(put_back)).await
    }

    /// Undoes `put_backs`, all or nothing (module docs): under the version locks of their
    /// assets and after the git gate, every one is checked ([`Store::check_undo`]) before
    /// anything moves; then each is undone, the latest first. A file already back is skipped,
    /// so an undo that stopped part-way (a file call that failed) can run again.
    ///
    /// # Errors
    /// Why it was refused, and then nothing moved; or the file call that stopped it.
    pub async fn undo_put_backs(&self, put_backs: &[PutBack]) -> Result<(), String> {
        let refused = |why: String| format!("nothing was moved: {why}");
        self.writable_store()
            .map_err(|_| refused("the workspace is open read-only".to_string()))?;
        let mut assets: Vec<(String, String, String)> = Vec::new();
        for p in put_backs {
            let (folder, project, asset_id) = asset_of(&p.asset)
                .ok_or_else(|| refused(format!("not an asset folder: {}", p.asset)))?;
            let key = path_key(&folder);
            if !assets.iter().any(|(k, ..)| *k == key) {
                assets.push((key, project, asset_id));
            }
        }
        assets.sort();
        let mut held = Vec::new();
        for (_, project, asset_id) in &assets {
            held.push(self.version_lock(project, asset_id).lock_owned().await);
        }
        // After the version locks, as in a put-back; and the checks inside, so what they saw is
        // still so when the files move.
        crate::write_gate::writing(async {
            self.git_gate()
                .wait_clear(GIT_WAIT)
                .await
                .map_err(|e| refused(e.to_string()))?;
            for p in put_backs {
                self.check_undo(p).await.map_err(refused)?;
            }
            for p in put_backs.iter().rev() {
                self.undo_moves(p).await.map_err(|e| {
                    format!("the undo stopped part-way, and running it again finishes it:\n{e}")
                })?;
            }
            Ok(())
        })
        .await
    }

    /// The moves of `put_back` taken back, after their checks (that of links is made again, as
    /// a rollback has no other): the emptied folders made again, each file moved back (one
    /// already back skipped, without reading it), then the folders it made removed once empty.
    async fn undo_moves(&self, put_back: &PutBack) -> Result<(), String> {
        for m in &put_back.moved {
            self.refuse_linked_move(&self.rel(&m.to)?, &self.rel(&m.from)?)
                .await?;
        }
        for dir in put_back.emptied.iter().rev() {
            let abs = self.rel(dir)?.abs(self.root());
            blocking(move || fsops::ensure_dir(&abs))
                .await
                .map_err(|e| format!("a folder can't be made again ({e}): {dir}"))?;
        }
        let mut events = Vec::new();
        for m in put_back.moved.iter().rev() {
            let (to, from) = (self.rel(&m.to)?, self.rel(&m.from)?);
            let (to_abs, from_abs) = (to.abs(self.root()), from.abs(self.root()));
            let (probe, at) = (self.probe().clone(), to_abs.clone());
            match blocking(move || probe.identity(&at)).await {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("can't be read ({e}): {to}")),
            }
            if let Some(dir) = from_abs.parent().map(Path::to_path_buf) {
                blocking(move || fsops::ensure_dir(&dir))
                    .await
                    .map_err(|e| format!("a file's folder can't be made ({e}): {from}"))?;
            }
            let (a, b) = (to_abs.clone(), from_abs);
            self.fs_retry_move(None, &to_abs, move || fsops::move_new(&a, &b))
                .await
                .map_err(|e| format!("a file couldn't be moved back ({e}): {to} to {from}"))?;
            events.push(StoreEvent {
                path: to,
                kind: ChangeKind::Removed,
                sha256: None,
                identity: None,
            });
        }
        for dir in put_back.made.iter().rev() {
            let abs = self.rel(dir)?.abs(self.root());
            let _ = blocking(move || fsops::remove_empty_dir(&abs)).await;
        }
        self.emit(events).await;
        tracing::info!(orphan = %put_back.orphan, "a put-back was undone");
        Ok(())
    }

    /// A recorded workspace path, checked.
    fn rel(&self, path: &str) -> Result<WsPath, String> {
        WsPath::parse(path).map_err(|e| e.to_string())
    }

    /// The hash of the file at `rel`, `None` when nothing is there.
    ///
    /// # Errors
    /// What is there is no plain local file, or it can't be read.
    pub async fn sha256_at(&self, rel: &WsPath) -> Result<Option<String>, String> {
        match self.see_hash(&rel.abs(self.root())).await {
            Ok(Seen::Found(h)) => Ok(Some(h.sha256)),
            Ok(Seen::Missing) => Ok(None),
            Ok(_) => Err(format!("no plain local file now: {rel}")),
            Err(e) => Err(format!("can't be read ({e}): {rel}")),
        }
    }

    /// Recovery's put-backs (module docs): every orphan of `listed` that matches one open run.
    /// One that doesn't stays listed.
    ///
    /// # Errors
    /// The asset folders can't be listed: nothing was moved.
    pub(super) async fn put_back_listed(&self, listed: &[WsPath]) -> Result<Vec<PutBack>, String> {
        let mut done = Vec::new();
        if listed.is_empty() {
            return Ok(done);
        }
        if self.undone_put_backs().is_none() {
            tracing::info!(
                "what recovery puts back can't be recorded in this run; the orphans stay listed"
            );
            return Ok(done);
        }
        let mut recovery = AtRecovery {
            runs: Vec::new(),
            missing: Vec::new(),
        };
        for (asset, run) in self.open_runs(self.every_asset().await?).await {
            let missing = self.missing_files(&asset, &run).await;
            if !missing.is_empty() {
                recovery.runs.push((asset, run));
                recovery.missing.push(missing);
            }
        }
        if recovery.runs.is_empty() {
            return Ok(done);
        }
        if self.git_gate().is_busy() {
            tracing::info!(
                "git is working on the workspace; its orphans are put back at a later open"
            );
            return Ok(done);
        }
        for orphan in listed {
            match self.put_back_among(orphan, listed, Some(&recovery)).await {
                Ok(p) => done.push(p),
                Err(why) => tracing::info!(orphan = %orphan, %why, "an orphan stays listed"),
            }
        }
        Ok(done)
    }

    /// The hashes of the files `run` of the asset folder `asset` recorded that aren't in their
    /// place. Nothing is read.
    async fn missing_files(&self, asset: &str, run: &lil_schema::CandidateRun) -> Vec<String> {
        let files: Vec<(PathBuf, String)> = run
            .files
            .iter()
            .filter_map(|f| {
                let to = WsPath::parse(&format!("{asset}/{}", f.path)).ok()?;
                Some((to.abs(self.root()), f.sha256.clone()?))
            })
            .collect();
        let probe = self.probe().clone();
        blocking(move || {
            Ok(files
                .into_iter()
                .filter(|(at, _)| {
                    probe
                        .identity(at)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                })
                .map(|(_, sha256)| sha256)
                .collect())
        })
        .await
        .unwrap_or_default()
    }
}
