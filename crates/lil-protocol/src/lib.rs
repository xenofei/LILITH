//! RPC methods, events, result and error types, effect classes
//! (`read | write | destructive | exec`), the protocol version, and tool descriptors and
//! lowering (ARCH-110). [`lowering`] is the MCP lowering (ARCH-039). [`events_registry`] declares
//! every event kind the suite publishes (QA-107, PDF-R4). [`codes_meta`] holds each error code's
//! diagnostics metadata (PDF-R9) and [`explanations`] its plain page (QA-111).
//!
//! Platform-neutral: this crate has no Qt or Windows dependencies (ARCH-111, QA-027).

pub mod app;
pub mod backup;
pub mod canonical;
pub mod codes;
pub mod codes_meta;
pub mod commit_trailers;
pub mod diagnostics_ids;
pub mod estimate;
pub mod events;
pub mod events_registry;
pub mod explanations;
pub mod jsonrpc;
pub mod lowering;
pub mod outcome;
pub mod session;
pub mod tools;
pub mod words;

pub use canonical::{args_hash, canonical_json};
pub use codes::CodeSpec;
pub use events::*;
pub use jsonrpc::*;
pub use outcome::*;
pub use session::*;
pub use tools::*;
