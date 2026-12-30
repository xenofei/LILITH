//! CORE-110: the only hard deletes.

use super::*;

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test] // spec: CORE-110
fn hard_deletes_happen_only_in_purge_temp_cleanup_and_index_rebuild() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    // Whole-file and whole-tree deletes: the purge, temps, settled backups, recovery, empty
    // staging handles, the index rebuild, the 90-day prune of the core's own copies of a
    // `state.db` made before a migration (OPS-083), a backup run's stage folder, the core's own
    // copies, emptied when a run starts and removed when it fails or ends (OPS-074), the new
    // folders of a backup drive add that failed part way (Appendix L), the temporary folder a
    // restored workspace's local data is copied into before it is renamed into place: the
    // core's own copy of what the restore's side folder keeps, deleted when the fill fails or
    // an earlier fill left it, never a live local data folder (Appendix L "Bringing work
    // back"), and Diagnostics' own copies in the local folder: the log lines it keeps with a
    // finding, and a half-written copy of its database.
    let deletes = |rel: &str| {
        matches!(
            rel,
            "store/fsops.rs"
                | "store/trash.rs"
                | "store/write.rs"
                | "store/staging.rs"
                | "state/mod.rs"
                | "backup/stage.rs"
                | "backup/adding.rs"
                | "backup/restore.rs"
                | "diagnostics/kept_logs.rs"
                | "diagnostics/store.rs"
        ) || rel.starts_with("index/")
    };
    // Hash-checked deletes of the core's own bytes through one unshared handle: settled
    // backups (the store's and `suite.toml`'s), a failed seal's own copies and snapshot, and a
    // refused restore's own staged copies.
    let checked = |rel: &str| {
        matches!(
            rel,
            "store/fsops.rs"
                | "store/write.rs"
                | "store/suite_toml.rs"
                | "store/versions.rs"
                | "store/staging.rs"
        )
    };
    // Whole-tree deletes of the diagnostics bundle preview's own folders, each under
    // `<local dir>\diagnostics\previews\` and never a link followed: a discarded preview, a
    // half-written one, and one past its age (PDF-R17, QA-121).
    let tree_deletes = |rel: &str| deletes(rel) || rel == "diagnostics/bundle.rs";
    // The stale `index.lock` alone, through one unshared handle after its checks, and the open
    // that tells whether it is held, which deletes nothing (ARCH-083, `remove_stale_lock`).
    let lock_delete = |rel: &str| checked(rel) || rel == "store/git_gate.rs";
    type Allowed<'a> = &'a dyn Fn(&str) -> bool;
    let tokens: [(&str, Allowed); 4] = [
        ("remove_file(", &deletes),
        ("remove_dir_all(", &tree_deletes),
        ("remove_if(", &lock_delete),
        ("remove_if_hash(", &checked),
    ];
    let mut found = Vec::new();
    let mut outside = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(file).unwrap();
        for (i, line) in text.lines().enumerate() {
            for (token, allowed) in &tokens {
                if line.contains(token) {
                    let at = format!("{rel}:{}: {}", i + 1, line.trim());
                    if allowed(&rel) {
                        found.push(at);
                    } else {
                        outside.push(at);
                    }
                }
            }
        }
    }
    assert!(
        outside.is_empty(),
        "hard deletes outside the allowed places: {outside:#?}"
    );
    for (place, what) in [
        ("store/trash.rs", "the purge's delete"),
        ("store/versions.rs", "the seal rollback's checked delete"),
    ] {
        assert!(
            found.iter().any(|f| f.starts_with(place)),
            "{what} wasn't found: {found:#?}"
        );
    }
    assert!(!found.is_empty(), "the scan found no delete at all");
}
