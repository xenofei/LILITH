//! `doc.list_open` (Appendix F "Product tools"), module `docs`:
//!
//! | Tool | Effect | Arguments | `structured` |
//! |---|---|---|---|
//! | `doc.list_open` | read | `{cursor?}` | `{documents: [{doc_id, path, held_by}], next_cursor?}` |
//!
//! It pages by offset (`tools::paging`: a page ends before its rows' JSON passes
//! `LIST_ROWS_BYTES`, ARCH-025).
//!
//! Documents themselves, and the `doc.*` tools that open and change them, are plan 5.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use lil_protocol::{CallerKind, EffectClass, ErrorBody, Listed, codes};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::DOCS_MODULE;
use super::holds::{HoldGuard, HoldOwner, HoldView, Holds};
use crate::session::Session;
use crate::tools::{Registry, TEST_MODULE, offset_of, offset_page, typed_tool};
use crate::transport::ConnObserver;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListOpenArgs {
    /// The previous page's `next_cursor`.
    cursor: Option<String>,
}

/// What a document too large to list keeps (`lil_protocol::RowStub`, ARCH-025).
const LISTED_IDS: &[&str] = &["doc_id"];

#[derive(Debug, Serialize, JsonSchema)]
struct ListOpenResult {
    documents: Vec<Listed<HoldView>>,
    /// Pass it as `cursor` for the next page; absent on the last.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

/// Registers `doc.list_open` on `reg`.
pub fn register_doc_tools(reg: &mut Registry, holds: &Arc<Holds>) {
    let holds = holds.clone();
    reg.register(typed_tool(
        "doc.list_open",
        "Lists the documents that are open in the session's workspace, and loose ones that \
         belong to none: each has a doc_id, its path and held_by, the app \
         that holds it (the first app to open a document holds it, and others open it \
         read-only), or `core` while the core is operating on a closed document. A write to a \
         held document from anyone but its holder fails with doc.held_elsewhere. A row over \
         64 KiB of JSON is listed as its doc_id with row_cut: true. A page may end before the \
         list does (under 3 MiB): pass its next_cursor as cursor for the rest.",
        EffectClass::Read,
        DOCS_MODULE,
        move |ctx, args: ListOpenArgs| {
            let holds = holds.clone();
            Box::pin(async move {
                let skip = offset_of(args.cursor.as_deref(), "doc.list_open", &ctx.trace_id)?;
                let workspace = ctx.session.workspace.as_ref().map(|w| w.id.as_str());
                let (documents, next_cursor) =
                    offset_page(holds.list_for(workspace), skip, LISTED_IDS);
                let summary = format!("{} open document(s)", documents.len());
                Ok((
                    ListOpenResult {
                        documents,
                        next_cursor,
                    },
                    summary,
                ))
            })
        },
    ));
}

/// The test channel's way to take a hold over the wire (nothing else does before plan 5): the
/// app connections that said hello, and the guards of the holds `test.hold` took.
#[derive(Default)]
pub struct TestHolds {
    /// Session id → connection id and app name, for `ui:*` sessions.
    sessions: Mutex<HashMap<String, (u64, String)>>,
    guards: Mutex<Vec<HoldGuard>>,
}

impl ConnObserver for TestHolds {
    fn ready(&self, conn_id: u64, session: &Session) {
        if let CallerKind::Ui(app) = &session.caller {
            lock(&self.sessions).insert(session.id.clone(), (conn_id, app.clone()));
        }
    }

    fn closed(&self, conn_id: u64) {
        lock(&self.sessions).retain(|_, (conn, _)| *conn != conn_id);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TestHoldArgs {
    doc_id: String,
    path: String,
}

/// Registers `test.hold` on `reg` (test channels only): the calling `ui:*` connection takes the
/// hold on `doc_id`, as an app opening a document will, and keeps it until it closes.
pub fn register_test_hold(reg: &mut Registry, holds: &Arc<Holds>, test: &Arc<TestHolds>) {
    let (holds, test) = (holds.clone(), test.clone());
    reg.register(typed_tool(
        "test.hold",
        "Test channels only: the calling app connection takes the hold on a document and keeps \
         it until the connection closes.",
        EffectClass::Write,
        TEST_MODULE,
        move |ctx, args: TestHoldArgs| {
            let (holds, test) = (holds.clone(), test.clone());
            Box::pin(async move {
                let owner = lock(&test.sessions).get(&ctx.session.id).cloned();
                let Some((conn, app)) = owner else {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        "test.hold is for a ui:* connection",
                        ctx.trace_id.clone(),
                    ));
                };
                let guard = holds
                    .acquire(
                        &args.doc_id,
                        Path::new(&args.path),
                        HoldOwner::Connection(conn, app),
                    )
                    .map_err(|mut e| {
                        e.trace_id.clone_from(&ctx.trace_id);
                        e
                    })?;
                lock(&test.guards).push(guard);
                Ok((
                    ListOpenResult {
                        documents: holds.list().into_iter().map(Listed::Row).collect(),
                        next_cursor: None,
                    },
                    "held".to_string(),
                ))
            })
        },
    ));
}
