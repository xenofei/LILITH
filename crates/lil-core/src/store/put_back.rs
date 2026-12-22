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
//!   empty are removed. A move that fails takes the earlier ones back.
//!
//! [`PutBack`] records every move, so [`Store::undo_put_backs`] restores the exact earlier
//! state, all or nothing: every file of every put-back is checked first ([`Store::check_undo`]:
//! it still holds its hash and its old place is free, or it is back already), and one that
//! fails refuses the whole undo with nothing moved. Then each file moves back, the emptied
//! folders are made again and the folders the put-back made go once empty. Nothing is ever
//! deleted: only empty folders are removed. An undo that stopped part-way (a file call that
//! failed) can run again: a file already back is skipped.
//!
//! Recovery ([`Store::recover`]) puts back every listed orphan that matches so, reading the
//! open runs once (and hashing nothing when none recorded a hash), and returns what it did in
//! [`RecoveryReport::put_back`](super::RecoveryReport::put_back).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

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

/// A file of the orphan: its path below the orphan (its name for a one-file orphan), its
/// workspace path and its hash.
struct Found {
    name: String,
    rel: WsPath,
    sha256: String,
}

/// An open run, with its asset folder.
type OpenRun = (String, lil_schema::CandidateRun);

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

    /// [`Store::put_back_orphan`], matched against `runs` (every open run, read once) when
    /// given, else against the open runs it reads.
    async fn put_back_among(
        &self,
        orphan: &WsPath,
        listed: &[WsPath],
        runs: Option<&[OpenRun]>,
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
        let files = self.orphan_files(orphan).await?;
        if files.is_empty() {
            return Err(format!("nothing in it to put back: {orphan}"));
        }
        let matched = self.match_run(orphan, &files, runs).await?;
        for (_, to, _) in &matched.moves {
            writable(to, Writer::Other).map_err(|e| e.to_string())?;
            self.check_locks(to).await.map_err(|e| e.to_string())?;
        }
        let (_, project, asset_id) =
            asset_of(&matched.asset).ok_or_else(|| format!("not an asset: {}", matched.asset))?;
        let _sealing = self.version_lock(&project, &asset_id).lock_owned().await;
        self.git_gate()
            .wait_clear(GIT_WAIT)
            .await
            .map_err(|e| e.to_string())?;
        self.move_back(orphan, matched).await
    }

    /// Every file of `orphan` with its hash (module docs).
    async fn orphan_files(&self, orphan: &WsPath) -> Result<Vec<Found>, String> {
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
            Seen::Missing => return Err(format!("there is nothing at {orphan}")),
            Seen::Link => return Err(format!("a link, which is never followed: {orphan}")),
            Seen::Placeholder => {
                return Err(format!(
                    "a cloud-only file, which is never downloaded to be checked: {orphan}"
                ));
            }
        };
        let mut found = Vec::new();
        for (name, path) in listed {
            let rel = WsPath::from_disk(format!("{}/{name}", orphan.as_str()));
            match self.see_hash(&path).await {
                Ok(Seen::Found(h)) => found.push(Found {
                    name,
                    rel,
                    sha256: h.sha256,
                }),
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
            let moved = self.move_one(from, to, sha256, &mut done.made).await;
            if let Err(e) = moved {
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
            done.moved.push(Moved {
                from: from.as_str().to_string(),
                to: to.as_str().to_string(),
                sha256: sha256.clone(),
            });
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

    /// Moves `from` to the free place `to` (making its folders, recorded in `made`), then
    /// checks it still holds `sha256`; one that doesn't goes back.
    async fn move_one(
        &self,
        from: &WsPath,
        to: &WsPath,
        sha256: &str,
        made: &mut Vec<String>,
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
            made.push(dir);
        }
        let (a, b) = (from_abs.clone(), to_abs.clone());
        self.fs_retry_move(None, &from_abs, move || fsops::move_new(&a, &b))
            .await?;
        match self.see_hash(&to_abs).await? {
            Seen::Found(h) if h.sha256 == sha256 => Ok(()),
            _ => {
                let (a, b) = (to_abs.clone(), from_abs.clone());
                self.fs_retry_move(None, &to_abs, move || fsops::move_new(&a, &b))
                    .await?;
                Err(std::io::Error::other(
                    "it changed while it was moved, so it went back",
                ))
            }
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
    /// place with its hash and its old place is free, or it is back already. It only reads.
    ///
    /// # Errors
    /// Why it can't be undone, naming the file.
    pub async fn check_undo(&self, put_back: &PutBack) -> Result<(), String> {
        if asset_of(&put_back.asset).is_none() {
            return Err(format!("not an asset folder: {}", put_back.asset));
        }
        for m in &put_back.moved {
            let (to, from) = (self.rel(&m.to)?, self.rel(&m.from)?);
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
    }

    /// The moves of `put_back` taken back, after their checks: the emptied folders made again,
    /// each file moved back (one already back skipped), then the folders it made removed once
    /// empty.
    async fn undo_moves(&self, put_back: &PutBack) -> Result<(), String> {
        for dir in put_back.emptied.iter().rev() {
            let abs = self.rel(dir)?.abs(self.root());
            blocking(move || fsops::ensure_dir(&abs))
                .await
                .map_err(|e| format!("a folder can't be made again ({e}): {dir}"))?;
        }
        let mut events = Vec::new();
        for m in put_back.moved.iter().rev() {
            let (to, from) = (self.rel(&m.to)?, self.rel(&m.from)?);
            if self.sha256_at(&to).await?.is_none() {
                continue;
            }
            let (to_abs, from_abs) = (to.abs(self.root()), from.abs(self.root()));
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
    /// One that doesn't stays listed. The open runs are read once; with no recorded hash in any
    /// of them, nothing is hashed.
    ///
    /// # Errors
    /// The asset folders can't be listed: nothing was moved.
    pub(super) async fn put_back_listed(&self, listed: &[WsPath]) -> Result<Vec<PutBack>, String> {
        if listed.is_empty() {
            return Ok(Vec::new());
        }
        let runs = self.open_runs(self.every_asset().await?).await;
        let hashed = runs
            .iter()
            .any(|(_, run)| run.files.iter().any(|f| f.sha256.is_some()));
        let mut done = Vec::new();
        if !hashed {
            return Ok(done);
        }
        for orphan in listed {
            match self.put_back_among(orphan, listed, Some(&runs)).await {
                Ok(p) => done.push(p),
                Err(why) => tracing::info!(orphan = %orphan, %why, "an orphan stays listed"),
            }
        }
        Ok(done)
    }
}
