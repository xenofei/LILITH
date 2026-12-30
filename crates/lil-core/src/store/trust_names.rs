//! The open step that names old trust records' sources (ARCH-060; plan 4c follow-up 3).
//!
//! Since this step, an `import` or `collect` trust record names its source by file name, with
//! the file's `sha256`. A record written before names it by the full path it came from: the
//! workspace's open walks the manifests the index holds once, after recovery and the index and
//! before the first reconcile, and renames each such source to its file name, adding `sha256`
//! where the manifest records the file's hash (`lil_schema::Manifest::name_trust_refs`). The
//! `done_once` row that ends the step for good is the open's to write (`workspace`), and only
//! once no manifest was skipped. A manifest that comes in later (restored from the trash,
//! pulled, added while the core was stopped) is named when a reconcile or rebuild finds it new
//! or changed (`Index::set_manifest_hook`). Sealed snapshots are never touched.

use lil_protocol::codes;
use lil_schema::Manifest;

use super::paths::{Writer, WsPath};
use super::write::{Store, StoreError};
use crate::events::Op;

/// What [`Store::name_trust_refs`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamedTrustRefs {
    /// The manifests written: each had a record naming its source by a full path.
    pub named: Vec<WsPath>,
    /// The manifests that couldn't be read, don't parse or couldn't be written: the step
    /// runs again at the next open.
    pub skipped: Vec<WsPath>,
    /// Without `wait`: the manifests to name whose asset's version lock was held, left for a
    /// call that waits.
    pub busy: Vec<WsPath>,
}

/// What [`Store::name_trust_refs`] did to one manifest.
enum Named {
    Written,
    Unchanged,
    Busy,
}

impl Store {
    /// Names the sources of the old trust records in `manifests` (module docs): a manifest
    /// with such a record is edited through [`Store::edit_manifest`] (atomic, with the usual
    /// backup) under its asset's version lock; one with nothing to change isn't written, and
    /// one that is gone is passed over. A manifest that can't be read, doesn't parse or can't
    /// be written is skipped and named in the core log; the others go on. Without `wait`, a
    /// manifest whose version lock is held is left in `busy` instead of waited for: the
    /// index's whole-workspace runs wait for this call, and a tool may hold that lock while it
    /// waits for the index.
    pub async fn name_trust_refs(&self, manifests: &[WsPath], wait: bool) -> NamedTrustRefs {
        let mut done = NamedTrustRefs::default();
        for rel in manifests {
            // Each manifest is its own subject of the step (QA-114). Once named (or found with
            // nothing to name), it has nothing left for the step, which may never run on it
            // again: its one success settles it.
            let op = Op::new("store.name_trust_refs", rel.as_str());
            let named = self.name_trust_refs_in(rel, wait).await;
            if matches!(named, Ok(Named::Written | Named::Unchanged)) {
                self.diagnostics().settled(&codes::CORE_UPKEEP_FAILED, op);
            }
            match named {
                Ok(Named::Written) => done.named.push(rel.clone()),
                Ok(Named::Unchanged) => {}
                Ok(Named::Busy) => done.busy.push(rel.clone()),
                Err(e) => {
                    tracing::warn!(manifest = %rel, error = %e, "an old trust record's source can't be named; the next open tries again");
                    let diagnostics = self.diagnostics();
                    diagnostics.report(
                        &codes::CORE_UPKEEP_FAILED,
                        op,
                        &format!("The source of an old trust record in a manifest can't be named; the next open tries again: {e}"),
                        serde_json::json!({"manifest": rel.as_str()}),
                    );
                    done.skipped.push(rel.clone());
                }
            }
        }
        done
    }

    /// [`Store::name_trust_refs`] for one manifest.
    async fn name_trust_refs_in(&self, rel: &WsPath, wait: bool) -> Result<Named, StoreError> {
        let Some(bytes) = self.read(rel).await? else {
            return Ok(Named::Unchanged);
        };
        let mut m = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| Manifest::parse(text).ok())
            .map(|(m, _)| m)
            .ok_or_else(|| StoreError::NeedsRepair(rel.clone()))?;
        if !m.name_trust_refs() {
            return Ok(Named::Unchanged);
        }
        // `projects/<project>/assets/<asset_id>/<file>`: the asset's version lock.
        let parts: Vec<&str> = rel.as_str().split('/').collect();
        let lock = match parts.as_slice() {
            ["projects", project, "assets", asset_id, _] => {
                Some(self.version_lock(project, asset_id))
            }
            _ => None,
        };
        let _guard = match lock {
            Some(lock) if wait => Some(lock.lock_owned().await),
            Some(lock) => match lock.try_lock_owned() {
                Ok(guard) => Some(guard),
                Err(_) => return Ok(Named::Busy),
            },
            None => None,
        };
        self.edit_manifest(
            rel,
            &|m: &mut Manifest| {
                m.name_trust_refs();
                Ok(())
            },
            Writer::Other,
        )
        .await?;
        tracing::info!(manifest = %rel, "old trust records name their sources by file name");
        Ok(Named::Written)
    }
}
