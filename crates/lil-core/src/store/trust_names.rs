//! The open step that names old trust records' sources (ARCH-060; plan 4c follow-up 3).
//!
//! Since this step, an `import` or `collect` trust record names its source by file name, with
//! the file's `sha256`. A record written before names it by the full path it came from: the
//! workspace's open walks the manifests the index holds once, after recovery and the index and
//! before the first reconcile, and renames each such source to its file name, adding `sha256`
//! where the manifest records the file's hash (`lil_schema::Manifest::name_trust_refs`). The
//! `done_once` row that ends the step for good is the open's to write (`workspace`), and only
//! once no manifest was skipped.

use lil_schema::Manifest;

use super::paths::{Writer, WsPath};
use super::write::{Store, StoreError};

/// What [`Store::name_trust_refs`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamedTrustRefs {
    /// The manifests written: each had a record naming its source by a full path.
    pub named: Vec<WsPath>,
    /// The manifests that couldn't be read, don't parse or couldn't be written: the step
    /// runs again at the next open.
    pub skipped: Vec<WsPath>,
}

impl Store {
    /// Names the sources of the old trust records in `manifests` (module docs): a manifest
    /// with such a record is edited through [`Store::edit_manifest`] (atomic, with the usual
    /// backup) under its asset's version lock; one with nothing to change isn't written, and
    /// one that is gone is passed over. A manifest that can't be read, doesn't parse or can't
    /// be written is skipped and named in the core log; the others go on.
    pub async fn name_trust_refs(&self, manifests: &[WsPath]) -> NamedTrustRefs {
        let mut done = NamedTrustRefs::default();
        for rel in manifests {
            match self.name_trust_refs_in(rel).await {
                Ok(true) => done.named.push(rel.clone()),
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(manifest = %rel, error = %e, "an old trust record's source can't be named; the next open tries again");
                    done.skipped.push(rel.clone());
                }
            }
        }
        done
    }

    /// [`Store::name_trust_refs`] for one manifest: whether it was written.
    async fn name_trust_refs_in(&self, rel: &WsPath) -> Result<bool, StoreError> {
        let Some(bytes) = self.read(rel).await? else {
            return Ok(false);
        };
        let mut m = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| Manifest::parse(text).ok())
            .map(|(m, _)| m)
            .ok_or_else(|| StoreError::NeedsRepair(rel.clone()))?;
        if !m.name_trust_refs() {
            return Ok(false);
        }
        // `projects/<project>/assets/<asset_id>/<file>`: the asset's version lock.
        let parts: Vec<&str> = rel.as_str().split('/').collect();
        let lock = match parts.as_slice() {
            ["projects", project, "assets", asset_id, _] => {
                Some(self.version_lock(project, asset_id))
            }
            _ => None,
        };
        let _guard = match &lock {
            Some(lock) => Some(lock.lock().await),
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
        Ok(true)
    }
}
