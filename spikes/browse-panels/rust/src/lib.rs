//! browse_panels_bridge: the cxx-qt side of the browse-panels spike (plan 4c, Task 0;
//! docs/spikes/13-browse-panels.md).
//!
//! - `canned`: a 10,000-asset source's `assets.query` pages, made as the core sends them, and
//!   their parse (plain Rust, with a test).
//! - `model`: `AssetModel`, the grid's `QAbstractListModel` over those pages.

pub mod canned;
pub mod model;
