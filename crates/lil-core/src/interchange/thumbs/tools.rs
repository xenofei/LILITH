//! The thumbnail cache's Diagnostics tools (APP-038), module `diagnostics`, always available:
//!
//! | Tool | Effect | Arguments | `structured` |
//! |---|---|---|---|
//! | `diagnostics.thumbs` | read | `{}` | `{bytes, entries, cap_bytes}` |
//! | `diagnostics.clear_thumbs` | write | `{}` | `{removed, bytes, entries, cap_bytes}` |
//!
//! Both are of the default workspace's cache (`<workspace local dir>\thumbs\`); with no default
//! workspace, `bytes` and `entries` are 0 and nothing is removed. `cap_bytes` is the cache's size
//! cap, `suite.toml`'s `[thumbnails] cache_cap_mib` as read when the core started. A clear
//! removes every cache entry, a hard delete of local cache files restricted to `thumbs\`: a
//! thumbnail asked for again is drawn again.

use std::sync::Arc;

use lil_protocol::EffectClass;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::service::{CacheSize, ThumbService};
use crate::tools::{Registry, typed_tool};

/// The module the tools are declared in: always available, as Diagnostics' own tools are.
const MODULE: &str = "diagnostics";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Serialize, JsonSchema)]
struct CacheResult {
    /// The cache entries' bytes.
    bytes: u64,
    entries: u64,
    /// The size cap in bytes.
    cap_bytes: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ClearResult {
    /// How many entries were removed.
    removed: u64,
    /// The cache entries' bytes after the clear.
    bytes: u64,
    entries: u64,
    /// The size cap in bytes.
    cap_bytes: u64,
}

fn size_text(size: CacheSize) -> String {
    format!("{} bytes in {} entries", size.bytes, size.entries)
}

/// Registers `diagnostics.thumbs` and `diagnostics.clear_thumbs` on `reg`.
pub fn register_thumbs_tools(reg: &mut Registry, thumbs: &Arc<ThumbService>) {
    let t = thumbs.clone();
    reg.register(typed_tool(
        "diagnostics.thumbs",
        "The thumbnail cache of the default workspace: its size in bytes, its entries and its \
         size cap (suite.toml [thumbnails] cache_cap_mib, read when the core starts). Over the \
         cap, the least recently used thumbnails go first, large renders before tiers.",
        EffectClass::Read,
        MODULE,
        move |_ctx, _args: NoArgs| {
            let t = t.clone();
            Box::pin(async move {
                let size = t.cache_size().await.unwrap_or(CacheSize {
                    bytes: 0,
                    entries: 0,
                });
                let summary = format!("thumbnail cache: {}", size_text(size));
                let result = CacheResult {
                    bytes: size.bytes,
                    entries: size.entries,
                    cap_bytes: t.cap_bytes(),
                };
                Ok((result, summary))
            })
        },
    ));
    let t = thumbs.clone();
    reg.register(typed_tool(
        "diagnostics.clear_thumbs",
        "Removes every thumbnail of the default workspace's thumbnail cache; a thumbnail asked \
         for again is drawn again. Nothing else is touched.",
        EffectClass::Write,
        MODULE,
        move |_ctx, _args: NoArgs| {
            let t = t.clone();
            Box::pin(async move {
                let (removed, size) = t.clear().await.unwrap_or((
                    0,
                    CacheSize {
                        bytes: 0,
                        entries: 0,
                    },
                ));
                let summary = format!(
                    "{removed} thumbnail(s) removed; the cache holds {}",
                    size_text(size)
                );
                let result = ClearResult {
                    removed,
                    bytes: size.bytes,
                    entries: size.entries,
                    cap_bytes: t.cap_bytes(),
                };
                Ok((result, summary))
            })
        },
    ));
}
