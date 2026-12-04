//! Canned `assets.query` pages, made once per source as the core would send them, and their
//! parse. Plain Rust (no Qt), so the shapes have a test.
//!
//! A page is `{assets: [AssetSummary], next_cursor, total, facets?, tags_more?}` (Appendix H;
//! `crates/lil-core/src/tools/asset_read_tools.rs`), 200 rows; the first page carries the facets,
//! as a page asked for with `facets: true`. `AssetSummary` is today's
//! (`crates/lil-core/src/pipeline/detail.rs`) plus P4c-R6's `open_notes`.

use serde::Deserialize;
use serde_json::{Value, json};

pub const PAGE_ROWS: usize = 200;

const PREFIXES: [&str; 5] = ["chr", "prop", "bg", "ui", "tex"];
const TYPES: [&str; 8] = [
    "character",
    "prop",
    "background",
    "ui",
    "texture",
    "sprite",
    "icon",
    "concept",
];
const STATUSES: [&str; 10] = [
    "planned",
    "in_progress",
    "in_review",
    "approved",
    "needs_changes",
    "blocked",
    "stale",
    "on_hold",
    "final",
    "draft",
];
const LABELS: [&str; 5] = ["red", "yellow", "green", "blue", "purple"];

/// A small deterministic generator, so every run sees the same pages.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

fn hex64(rng: &mut Lcg) -> String {
    (0..8)
        .map(|_| format!("{:08x}", rng.below(u32::MAX as u64)))
        .collect()
}

fn asset(n: usize, rng: &mut Lcg) -> Value {
    let prefix = PREFIXES[n % PREFIXES.len()];
    let asset_id = format!("{prefix}_asset_{n:05}");
    let project = format!("project-{}", n % 10);
    let status = STATUSES[rng.below(STATUSES.len() as u64) as usize];
    let sealed = rng.below(10) < 7;
    let version = sealed.then(|| format!("1.{}.{}", rng.below(6), rng.below(10)));
    let tags: Vec<String> = (0..3)
        .map(|_| format!("tag_{:03}", rng.below(200)))
        .collect();
    let label = (rng.below(3) == 0).then(|| LABELS[rng.below(5) as usize]);
    let display = (rng.below(10) < 9).then(|| {
        json!({
            "path": format!("projects/{project}/assets/{asset_id}/v1/{asset_id}.png"),
            "sha256": hex64(rng),
            "media_kind": "image",
        })
    });
    let last_change = (rng.below(20) < 19).then(|| {
        json!({"to": status, "by": "ui", "utc": format!("2026-11-{:02}T10:{:02}:00Z", 1 + rng.below(28), rng.below(60))})
    });
    let repair = (rng.below(100) == 0).then(|| json!({"kind": "moved", "from": "old/place"}));
    json!({
        "ref": format!("asset:{project}/{asset_id}"),
        "project": project,
        "asset_id": asset_id,
        "type": TYPES[n % TYPES.len()],
        "status": status,
        "version": version,
        "approved_version": version,
        "updated": format!("2026-11-{:02}T{:02}:{:02}:00Z", 1 + rng.below(28), rng.below(24), rng.below(60)),
        "needs_repair": repair.is_some(),
        "tags": tags,
        "rating": rng.below(6),
        "label": label,
        "runs_waiting": if rng.below(4) == 0 { 1 + rng.below(2) } else { 0 },
        "external": rng.below(20) == 0,
        "working_doc": rng.below(10) == 0,
        "display": display,
        "last_change": last_change,
        "repair": repair,
        "open_notes": if rng.below(5) == 0 { 1 + rng.below(4) } else { 0 },
    })
}

fn facets(total: usize, rng: &mut Lcg) -> Value {
    let counts = |values: &[&str], rng: &mut Lcg| -> Vec<Value> {
        values
            .iter()
            .map(|v| json!({"value": v, "count": 1 + rng.below((total / values.len()) as u64 * 2)}))
            .collect()
    };
    let tags: Vec<Value> = (0..100)
        .map(|i| json!({"value": format!("tag_{i:03}"), "count": 50 + rng.below(100)}))
        .collect();
    json!({
        "status": counts(&STATUSES, rng),
        "type": counts(&TYPES, rng),
        "tags": tags,
        "rating": (0..6).map(|r| json!({"value": r, "count": rng.below(3000)})).collect::<Vec<_>>(),
        "label": counts(&["red", "yellow", "green", "blue", "purple", "none"], rng),
        "flag": counts(&["pick", "reject", "none"], rng),
        "notes": [{"value": "open", "count": rng.below(2000)}],
    })
}

/// Every page of a source of `total` assets, as JSON text.
pub fn make_pages(total: usize) -> Vec<String> {
    let mut rng = Lcg(0x5eed_1234);
    let pages = total.div_ceil(PAGE_ROWS);
    (0..pages)
        .map(|p| {
            let first = p * PAGE_ROWS;
            let last = (first + PAGE_ROWS).min(total);
            let assets: Vec<Value> = (first..last).map(|n| asset(n, &mut rng)).collect();
            let mut page = json!({
                "assets": assets,
                "next_cursor": (last < total).then(|| format!("c_{:08x}", p + 1)),
                "total": total,
            });
            if p == 0 {
                page["facets"] = facets(total, &mut rng);
                page["tags_more"] = json!(true);
            }
            page.to_string()
        })
        .collect()
}

#[derive(Debug, Deserialize)]
pub struct Page {
    pub assets: Vec<Summary>,
    pub next_cursor: Option<String>,
    pub total: u64,
    #[serde(default)]
    pub facets: Option<Value>,
    #[serde(default)]
    pub tags_more: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct Display {
    pub path: String,
    pub sha256: Option<String>,
    pub media_kind: String,
}

#[derive(Debug, Deserialize)]
pub struct LastChange {
    pub to: String,
    pub by: String,
    pub utc: String,
}

/// One `AssetSummary` row, as the model keeps it.
#[derive(Debug, Deserialize)]
pub struct Summary {
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub project: String,
    pub asset_id: String,
    #[serde(rename = "type")]
    pub asset_type: Option<String>,
    pub status: Option<String>,
    pub version: Option<String>,
    pub approved_version: Option<String>,
    pub updated: String,
    pub needs_repair: bool,
    pub tags: Vec<String>,
    pub rating: u8,
    pub label: Option<String>,
    pub runs_waiting: u32,
    #[serde(default)]
    pub external: Option<bool>,
    pub working_doc: bool,
    pub display: Option<Display>,
    pub last_change: Option<LastChange>,
    pub repair: Option<Value>,
    #[serde(default)]
    pub open_notes: u32,
}

impl Summary {
    /// The number at the end of the asset id: which generated thumbnail is the asset's.
    pub fn number(&self) -> usize {
        let digits = self.asset_id.rsplit('_').next().unwrap_or("0");
        digits.parse().unwrap_or(0)
    }
}

pub fn parse(page: &str) -> serde_json::Result<Page> {
    serde_json::from_str(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_of_10000_is_50_pages_of_200_that_parse() {
        let pages = make_pages(10_000);
        assert_eq!(pages.len(), 50);
        for (i, text) in pages.iter().enumerate() {
            let page = parse(text).expect("parses");
            assert_eq!(page.assets.len(), 200);
            assert_eq!(page.total, 10_000);
            assert_eq!(page.facets.is_some(), i == 0);
            assert_eq!(page.next_cursor.is_some(), i < 49);
            assert_eq!(page.assets[0].number(), i * 200);
        }
    }
}
