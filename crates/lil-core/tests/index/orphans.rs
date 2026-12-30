//! `orphans_of` and `missing` against the disk (CORE-038), over random sequences of changes.

use super::*;

/// The runs whose `c.png` each asset of [`orphans_follow_the_disk`] can hold:
/// `r_2027010<run>_0800`, `run` in `1..=RUNS`.
const RUNS: usize = 3;

/// One step of [`orphans_follow_the_disk`]. `asset` picks `a` or `b`; every step tells the
/// index of its change the way the suite would: a reconcile (whole, or scoped to what changed)
/// for an outside change, the store's `Removed` event for the store's own move.
#[derive(Debug, Clone)]
enum OrphanOp {
    /// A conflict copy appears, in the asset's `work/` or at the project's root.
    Conflict {
        asset: usize,
        name: usize,
        root: bool,
    },
    /// A conflict copy is removed (if it is there).
    RemoveConflict {
        asset: usize,
        name: usize,
        root: bool,
    },
    /// `candidates/r_2027010<run>_0800/c.png` is written.
    RunFile { asset: usize, run: usize },
    /// `v<ver>.0.0/manifest.snapshot.json`.
    Snapshot { asset: usize, ver: usize },
    /// The manifest is rewritten: open runs from the `runs` bit mask (each one records its
    /// `c.png`), versions from the `versions` one (the first approved, the others signed off), or
    /// text that doesn't parse.
    Manifest {
        asset: usize,
        runs: u8,
        versions: u8,
        parses: bool,
        whole: bool,
    },
    /// The project folder is renamed in case only (`p` ↔ `P`).
    RenameProject { whole: bool },
    /// The asset folder is renamed in case only (`a` ↔ `A`).
    RenameAsset { asset: usize, whole: bool },
    /// The store moves the asset folder (or one of its run folders) away and says so.
    StoreRemove { asset: usize, run: Option<usize> },
    /// A run's `c.png` is deleted outside the suite (if it is there), then a whole reconcile.
    DeleteFile { asset: usize, run: usize },
    /// A whole reconcile.
    Reconcile,
}

fn orphan_op() -> impl proptest::strategy::Strategy<Value = OrphanOp> {
    use proptest::prelude::*;
    let asset = || 0..2usize;
    let run = || 1..=RUNS;
    prop_oneof![
        1 => (asset(), 0..2usize, any::<bool>())
            .prop_map(|(asset, name, root)| OrphanOp::Conflict { asset, name, root }),
        1 => (asset(), 0..2usize, any::<bool>())
            .prop_map(|(asset, name, root)| OrphanOp::RemoveConflict { asset, name, root }),
        2 => (asset(), run()).prop_map(|(asset, run)| OrphanOp::RunFile { asset, run }),
        1 => (asset(), 1..4usize).prop_map(|(asset, ver)| OrphanOp::Snapshot { asset, ver }),
        3 => (asset(), 0..8u8, 0..8u8, prop::bool::weighted(0.5), any::<bool>()).prop_map(
            |(asset, runs, versions, parses, whole)| OrphanOp::Manifest {
                asset,
                runs,
                versions,
                parses,
                whole
            }
        ),
        2 => any::<bool>().prop_map(|whole| OrphanOp::RenameProject { whole }),
        2 => (asset(), any::<bool>())
            .prop_map(|(asset, whole)| OrphanOp::RenameAsset { asset, whole }),
        1 => (asset(), proptest::option::of(run()))
            .prop_map(|(asset, run)| OrphanOp::StoreRemove { asset, run }),
        3 => (asset(), run()).prop_map(|(asset, run)| OrphanOp::DeleteFile { asset, run }),
        1 => Just(OrphanOp::Reconcile),
    ]
}

/// The model of [`orphans_follow_the_disk`]: the spellings of the project and asset folders as
/// they are now, and, for the `missing` oracle, what the index was last told each manifest
/// records and which run files it has a row for.
struct OrphanDisk {
    project: &'static str,
    assets: [&'static str; 2],
    trashed: usize,
    /// The open runs (bit `run - 1`) of each asset's last manifest that parsed; `None` while the
    /// asset has no row (the store removed it) or only a row that never parsed.
    recorded: [Option<u8>; 2],
    /// Whether the index has a row for each asset's run file (`[asset][run - 1]`).
    rows: [[bool; RUNS]; 2],
}

impl OrphanDisk {
    fn asset(&self, asset: usize) -> String {
        format!("projects/{}/assets/{}", self.project, self.assets[asset])
    }

    fn run_file(&self, asset: usize, run: usize) -> String {
        format!("{}/candidates/r_2027010{run}_0800/c.png", self.asset(asset))
    }

    fn conflict(&self, asset: usize, name: usize, root: bool) -> String {
        let file = format!("n{name}.txt.lil-conflict-20270101T080000Z");
        if root {
            format!("projects/{}/{file}", self.project)
        } else {
            format!("{}/work/{file}", self.asset(asset))
        }
    }

    fn expects(&self, asset: usize, run: usize) -> bool {
        self.recorded[asset].is_some_and(|runs| runs & (1 << (run - 1)) != 0)
    }

    /// A reconcile that covered `asset`'s run files: the row of a file that is gone and no
    /// longer expected is dropped (one still expected stays, as `missing`).
    fn settle(&mut self, fx: &Fx, asset: usize) {
        for run in 1..=RUNS {
            if !fx.file(&self.run_file(asset, run)).is_file() && !self.expects(asset, run) {
                self.rows[asset][run - 1] = false;
            }
        }
    }

    fn settle_all(&mut self, fx: &Fx) {
        self.settle(fx, 0);
        self.settle(fx, 1);
    }

    /// The `missing` files of project `p` after a whole reconcile: each run file the index has
    /// a row for, the last manifest that parsed still expects, and that is gone; case-folded and
    /// sorted.
    fn missing(&self, fx: &Fx) -> Vec<String> {
        let mut out = Vec::new();
        for asset in 0..2 {
            for run in 1..=RUNS {
                let rel = self.run_file(asset, run);
                if self.rows[asset][run - 1] && self.expects(asset, run) && !fx.file(&rel).is_file()
                {
                    out.push(rel.to_lowercase());
                }
            }
        }
        out.sort();
        out
    }
}

/// `project.status`'s orphans of project `p`, from a walk of the disk (the rules of
/// `Index::orphans_of`, with the manifest read now), case-folded and sorted.
#[allow(clippy::disallowed_methods)]
fn walked_orphans(root: &Path) -> Vec<String> {
    fn entries(dir: &Path) -> Vec<(String, PathBuf, bool)> {
        std::fs::read_dir(dir)
            .map(|rd| {
                rd.map(|e| {
                    let e = e.unwrap();
                    let name = e.file_name().to_string_lossy().into_owned();
                    (name, e.path(), e.file_type().unwrap().is_dir())
                })
                .collect()
            })
            .unwrap_or_default()
    }
    fn conflicts(dir: &Path, rel: &str, out: &mut Vec<String>) {
        for (name, path, is_dir) in entries(dir) {
            let rel = format!("{rel}/{name}");
            if is_dir {
                conflicts(&path, &rel, out);
            } else if name.contains(".lil-conflict-") {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    for (project, project_dir, _) in entries(&root.join("projects"))
        .into_iter()
        .filter(|(n, _, d)| *d && n.eq_ignore_ascii_case("p"))
    {
        conflicts(&project_dir, &format!("projects/{project}"), &mut out);
        for (asset, asset_dir, _) in entries(&project_dir.join("assets"))
            .into_iter()
            .filter(|e| e.2)
        {
            let base = format!("projects/{project}/assets/{asset}");
            let manifest = entries(&asset_dir)
                .into_iter()
                .find(|(n, _, d)| !d && n.eq_ignore_ascii_case(&format!("{asset}.manifest.json")));
            // `None`: the manifest doesn't parse, nothing is judged.
            let recorded: Option<(Vec<String>, Vec<String>)> = match manifest {
                None => Some((Vec::new(), Vec::new())),
                Some((_, path, _)) => {
                    serde_json::from_slice::<Value>(&std::fs::read(path).unwrap())
                        .ok()
                        .map(|m| {
                            let runs = m["candidate_runs"].as_array().cloned().unwrap_or_default();
                            let mut versions: Vec<String> = m["approved_version"]
                                .as_str()
                                .map(str::to_string)
                                .into_iter()
                                .collect();
                            versions.extend(runs.iter().filter_map(|r| {
                                r["signed_off"]["version"].as_str().map(str::to_string)
                            }));
                            let runs = runs
                                .iter()
                                .filter_map(|r| r["run_id"].as_str().map(str::to_lowercase))
                                .collect();
                            (runs, versions)
                        })
                }
            };
            let Some((runs, versions)) = recorded else {
                continue;
            };
            for (run, run_dir, is_dir) in entries(&asset_dir.join("candidates")) {
                if is_dir && !entries(&run_dir).is_empty() && !runs.contains(&run.to_lowercase()) {
                    out.push(format!("{base}/candidates/{run}"));
                }
            }
            for (folder, folder_dir, is_dir) in entries(&asset_dir) {
                let Some(version) = folder.strip_prefix(['v', 'V']) else {
                    continue;
                };
                if is_dir
                    && folder_dir.join("manifest.snapshot.json").is_file()
                    && !versions.iter().any(|v| v == version)
                {
                    out.push(format!("{base}/{folder}"));
                }
            }
        }
    }
    let mut out: Vec<String> = out.iter().map(|o| o.to_lowercase()).collect();
    out.sort();
    out
}

/// The manifest of asset `id` with the open runs of the `runs` bit mask and the versions of the
/// `versions` one (the first approved, each other one signed off from a run of its own).
fn orphan_manifest(id: &str, runs: u8, versions: u8) -> Vec<u8> {
    let chosen: Vec<String> = (1..4usize)
        .filter(|v| versions & (1 << (v - 1)) != 0)
        .map(|v| format!("{v}.0.0"))
        .collect();
    let mut list: Vec<Value> = (1..=RUNS)
        .filter(|r| runs & (1 << (r - 1)) != 0)
        .map(|r| open_run("p", id, &format!("r_2027010{r}_0800")))
        .collect();
    for (k, version) in chosen.iter().enumerate().skip(1) {
        let mut run = open_run("p", id, &format!("r_2027020{k}_0800"));
        run["status"] = json!("selected");
        run["signed_off"] = json!({"by": "user", "date": "2027-02-01", "version": version});
        list.push(run);
    }
    let mut extra = json!({"candidate_runs": list});
    if let Some(first) = chosen.first() {
        extra["approved_version"] = json!(first);
    }
    manifest_json("p", id, extra)
}

/// Applies `op` to the disk, tells the index of it, and keeps the model up to date. Returns
/// whether the step ended with a whole reconcile (then `missing` is checked too).
async fn apply_orphan_op(fx: &Fx, index: &Index, disk: &mut OrphanDisk, op: &OrphanOp) -> bool {
    let scoped = |rel: String| Scope::Paths(vec![p(&rel)]);
    match *op {
        OrphanOp::Conflict { asset, name, root } => {
            let rel = disk.conflict(asset, name, root);
            fx.write(&rel, b"an outside save");
            index.reconcile(scoped(rel)).await.unwrap();
            false
        }
        OrphanOp::RemoveConflict { asset, name, root } => {
            let rel = disk.conflict(asset, name, root);
            if fx.file(&rel).is_file() {
                outside_remove(&fx.file(&rel));
            }
            index.reconcile(scoped(rel)).await.unwrap();
            false
        }
        OrphanOp::RunFile { asset, run } => {
            fx.write(&disk.run_file(asset, run), b"take");
            index.reconcile(scoped(disk.asset(asset))).await.unwrap();
            disk.rows[asset][run - 1] = true;
            disk.settle(fx, asset);
            false
        }
        OrphanOp::Snapshot { asset, ver } => {
            let rel = format!("{}/v{ver}.0.0/manifest.snapshot.json", disk.asset(asset));
            fx.write(&rel, b"{}");
            index.reconcile(scoped(disk.asset(asset))).await.unwrap();
            disk.settle(fx, asset);
            false
        }
        OrphanOp::Manifest {
            asset,
            runs,
            versions,
            parses,
            whole,
        } => {
            let id = ["a", "b"][asset];
            let rel = format!("{}/{id}.manifest.json", disk.asset(asset));
            if parses {
                fx.write(&rel, &orphan_manifest(id, runs, versions));
                disk.recorded[asset] = Some(runs);
            } else {
                // A manifest that doesn't parse keeps what the last one recorded.
                fx.write(&rel, b"{not json <<<<<<< HEAD");
            }
            if whole {
                index.reconcile(Scope::All).await.unwrap();
                disk.settle_all(fx);
            } else {
                index.reconcile(scoped(rel)).await.unwrap();
            }
            whole
        }
        OrphanOp::RenameProject { whole } => {
            let to = if disk.project == "p" { "P" } else { "p" };
            let from = format!("projects/{}", disk.project);
            if fx.file(&from).is_dir() {
                outside_move(&fx.file(&from), &fx.file(&format!("projects/{to}")));
                disk.project = to;
            }
            let scope = if whole {
                Scope::All
            } else {
                scoped(format!("projects/{}", disk.project))
            };
            index.reconcile(scope).await.unwrap();
            disk.settle_all(fx);
            whole
        }
        OrphanOp::RenameAsset { asset, whole } => {
            let names = [["a", "A"], ["b", "B"]][asset];
            let to = if disk.assets[asset] == names[0] {
                names[1]
            } else {
                names[0]
            };
            let from = disk.asset(asset);
            if fx.file(&from).is_dir() {
                outside_move(
                    &fx.file(&from),
                    &fx.file(&format!("projects/{}/assets/{to}", disk.project)),
                );
                disk.assets[asset] = to;
            }
            if whole {
                index.reconcile(Scope::All).await.unwrap();
                disk.settle_all(fx);
            } else {
                index.reconcile(scoped(disk.asset(asset))).await.unwrap();
                disk.settle(fx, asset);
            }
            whole
        }
        OrphanOp::StoreRemove { asset, run } => {
            let rel = match run {
                Some(run) => format!("{}/candidates/r_2027010{run}_0800", disk.asset(asset)),
                None => disk.asset(asset),
            };
            if fx.file(&rel).is_dir() {
                disk.trashed += 1;
                outside_move(
                    &fx.file(&rel),
                    &fx.file(&format!(".trash/e_{}/payload/x", disk.trashed)),
                );
                // The store names the path with the slug's spelling.
                let ids = ["a", "b"];
                let said = match run {
                    Some(run) => format!(
                        "projects/p/assets/{}/candidates/r_2027010{run}_0800",
                        ids[asset]
                    ),
                    None => format!("projects/p/assets/{}", ids[asset]),
                };
                index
                    .applied(&[StoreEvent {
                        path: p(&said),
                        kind: ChangeKind::Removed,
                        sha256: None,
                        identity: None,
                    }])
                    .await;
                // The suite's own move: never `missing`, and the rows under it go.
                match run {
                    Some(run) => disk.rows[asset][run - 1] = false,
                    None => {
                        disk.rows[asset] = [false; RUNS];
                        disk.recorded[asset] = None;
                    }
                }
            }
            false
        }
        OrphanOp::DeleteFile { asset, run } => {
            let rel = disk.run_file(asset, run);
            if fx.file(&rel).is_file() {
                outside_remove(&fx.file(&rel));
            }
            index.reconcile(Scope::All).await.unwrap();
            disk.settle_all(fx);
            true
        }
        OrphanOp::Reconcile => {
            index.reconcile(Scope::All).await.unwrap();
            disk.settle_all(fx);
            true
        }
    }
}

/// The `missing` files of project `p` the index lists (rows spelled `p` or `P`), case-folded
/// and sorted.
async fn indexed_missing(index: &Index) -> Vec<String> {
    let mut out = Vec::new();
    for project in ["p", "P"] {
        for row in index
            .files_in_states(project, &[FileState::Missing])
            .await
            .unwrap()
        {
            out.push(row.path.as_str().to_lowercase());
        }
    }
    out.sort();
    out
}

/// How many sequences [`orphans_follow_the_disk`] runs: each one works on real files and a
/// real `index.db`, so far fewer than `[proptest] cases`; the seed is fixed, so every run
/// (CI's too) tries the same sequences.
const ORPHAN_CASES: u32 = 64;

/// After every step of a random sequence (conflict copies made and removed, case-only renames
/// of the project and asset folders, manifests that add or drop runs and versions or stop
/// parsing, run files and sealed snapshots appearing, recorded files deleted, the store's
/// removals, scoped and whole reconciles), `orphans_of` agrees with a walk of the disk, and
/// after every whole reconcile the `missing` files agree with a model of what the manifests
/// last recorded: a recorded file that is gone is never forgotten.
#[test] // spec: CORE-038, CORE-041
fn orphans_follow_the_disk() {
    use proptest::test_runner::{Config, RngAlgorithm, TestCaseError, TestRng, TestRunner};
    let config = Config {
        cases: ORPHAN_CASES,
        failure_persistence: None,
        ..Config::default()
    };
    let mut runner =
        TestRunner::new_with_rng(config, TestRng::from_seed(RngAlgorithm::ChaCha, &[21; 32]));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runner.run(&proptest::collection::vec(orphan_op(), 1..13), |ops| {
        rt.block_on(async {
            let fx = fx();
            // Both assets start with every run recorded and its file on disk, and a conflict copy.
            let all = u8::try_from((1 << RUNS) - 1).unwrap();
            let mut disk = OrphanDisk {
                project: "p",
                assets: ["a", "b"],
                trashed: 0,
                recorded: [Some(all); 2],
                rows: [[true; RUNS]; 2],
            };
            for (asset, id) in ["a", "b"].into_iter().enumerate() {
                fx.write(
                    &format!("projects/p/assets/{id}/{id}.manifest.json"),
                    &orphan_manifest(id, all, 0),
                );
                for run in 1..=RUNS {
                    fx.write(&disk.run_file(asset, run), b"take");
                }
                // A conflict copy in each asset's `work/`, so a store removal of the asset has
                // one to take with it.
                fx.write(&disk.conflict(asset, 0, false), b"an outside save");
            }
            let index = fx.open(Arc::new(SystemProbe));
            index.rebuild().await.unwrap();
            for (step, op) in ops.iter().enumerate() {
                let whole = apply_orphan_op(&fx, &index, &mut disk, op).await;
                let mut got: Vec<String> = index
                    .orphans_of("p")
                    .await
                    .unwrap()
                    .iter()
                    .map(|o| o.as_str().to_lowercase())
                    .collect();
                got.sort();
                let want = walked_orphans(&fx.root);
                if got != want {
                    return Err(TestCaseError::fail(format!(
                        "after step {step} ({op:?}): orphans: index {got:?}, disk {want:?}"
                    )));
                }
                if whole {
                    let (got, want) = (indexed_missing(&index).await, disk.missing(&fx));
                    if got != want {
                        return Err(TestCaseError::fail(format!(
                            "after step {step} ({op:?}): missing: index {got:?}, model {want:?}"
                        )));
                    }
                }
            }
            Ok(())
        })
    });
    if let Err(e) = result {
        panic!("{e}");
    }
}
