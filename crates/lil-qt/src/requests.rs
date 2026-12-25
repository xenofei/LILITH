//! Request ids (APP-028): each `Core.call`, `Core.appCall` and `Core.setWorkspace` returns a
//! string id at once, and its outcome comes later as a signal carrying that id. QML never holds
//! a request object, only the id.
//!
//! [`Requests`] keeps the open ones with whatever the bridge needs to stop each (its task).
//! An id is open from [`Requests::open`] until [`Requests::finish`] takes it (its outcome is
//! delivered) or [`Requests::cancel`] drops it: an outcome that arrives for an id no longer open
//! is dropped, so a cancelled call never reaches its callback. Ids are `rq_<n>`, never reused
//! within a process.
//!
//! [`client_error`] is the error a call reports when the core couldn't be used: the core's own
//! errors keep their code; a core that can't be reached is `core.unreachable` (ruling P3-R25,
//! as `lil-mcp` reports it), with the client's plain-language message; a protocol fault is
//! `params.invalid` or `core.bug` ([`lil_client::protocol_fault_body`]), never `core.unreachable`.
//! A call refused because the session's workspace changed before it was sent is
//! `core.unreachable` too: nothing was sent, and the panels' queues stop on that code. These three
//! bodies carry `data: {sent, reason}` (`not_connected`, `closed`, `workspace_changed`), which the
//! panels' words choose by, never by the message.
//!
//! The core never writes the name of a project, an asset, a collection or a file into an error's
//! message (`ErrorBody::about`): [`named`] puts it before the message, from the error's data.
//!
//! [`ShownWorkspace`] is the workspace each `Core.call` and `Core.appCall` is bound to.
//!
//! Qt-free: the bridge's `Core` owns one, on the GUI thread.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use lil_client::ClientError;
use lil_protocol::ErrorBody;
use lil_protocol::codes::{CORE_UNREACHABLE, PROTOCOL_INCOMPATIBLE};
use serde_json::json;

/// The next request number, for the whole process: ids stay unique across `Core` objects.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The open requests and their handles (module docs).
#[derive(Debug)]
pub struct Requests<T> {
    open: HashMap<String, T>,
}

impl<T> Default for Requests<T> {
    fn default() -> Self {
        Requests {
            open: HashMap::new(),
        }
    }
}

impl<T> Requests<T> {
    pub fn new() -> Requests<T> {
        Requests::default()
    }

    /// A fresh id, open from now on.
    pub fn open(&mut self, handle: T) -> String {
        let id = format!("rq_{}", NEXT.fetch_add(1, Ordering::Relaxed));
        self.open.insert(id.clone(), handle);
        id
    }

    /// Replaces the handle of the open request `id`; `false` when it isn't open.
    pub fn set(&mut self, id: &str, handle: T) -> bool {
        match self.open.get_mut(id) {
            Some(slot) => {
                *slot = handle;
                true
            }
            None => false,
        }
    }

    /// Whether `id` is open.
    pub fn is_open(&self, id: &str) -> bool {
        self.open.contains_key(id)
    }

    /// Takes `id`'s handle to deliver its final outcome; `None` when it isn't open (cancelled,
    /// or already finished), and then the outcome is dropped.
    pub fn finish(&mut self, id: &str) -> Option<T> {
        self.open.remove(id)
    }

    /// Cancels `id`: its handle, to stop its work; `None` for an id that isn't open.
    pub fn cancel(&mut self, id: &str) -> Option<T> {
        self.open.remove(id)
    }

    /// Every open request's handle, closing them all (the app closes).
    pub fn drain(&mut self) -> Vec<(String, T)> {
        self.open.drain().collect()
    }

    pub fn len(&self) -> usize {
        self.open.len()
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}

/// The workspace QML sees: the id of `Core.workspace` as last applied on the GUI thread, `None`
/// while it shows no workspace, as it does before the first session state. Each `Core.call` and
/// `Core.appCall` is bound to it (`qt::runtime` module docs, "Bound calls").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShownWorkspace(Option<String>);

impl ShownWorkspace {
    /// Applies a session state's workspace as `Core` applies it to its property: `None` (a state
    /// that carries none, such as `connecting`) leaves it; `Some` is the hello's workspace as
    /// JSON, `None` inside for no workspace. When the id changes, the Copy and drag tokens of the
    /// workspace left are forgotten ([`crate::exports::forget_tokens`]).
    pub fn apply(&mut self, workspace: Option<Option<&str>>) {
        if let Some(json) = workspace {
            let id = json.and_then(|json| {
                let info: serde_json::Value = serde_json::from_str(json).ok()?;
                info["id"].as_str().map(str::to_string)
            });
            if id != self.0 {
                crate::exports::forget_tokens();
            }
            self.0 = id;
        }
    }

    /// The id, `None` for no workspace.
    pub fn id(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

/// The core's `error` as the panels show it: its message after the name its data holds, such as
/// "Asset sketchbook/crane: There is no such asset …", unless the message says it already.
pub fn named(mut error: ErrorBody) -> ErrorBody {
    let name = |key: &str| {
        let name = error.data.as_ref()?.get(key)?.as_str()?;
        (!name.is_empty() && !says(&error.message, name)).then(|| name.to_string())
    };
    // The ref the error is about: an input or a pin of the asset, or the one the call gave.
    let given = name("ref");
    let link = given
        .as_ref()
        .map_or_else(String::new, |r| format!(" ({r})"));
    let what = match (name("project"), name("asset_id")) {
        (Some(project), Some(asset)) => format!("Asset {project}/{asset}{link}"),
        (None, Some(asset)) => format!("Asset {asset}{link}"),
        (Some(project), None) => format!("Project {project}"),
        (None, None) => match (name("collection"), name("file")) {
            (Some(collection), _) => format!("\u{201c}{collection}\u{201d}"),
            (None, Some(file)) => file,
            (None, None) => match given {
                Some(given) => format!("Ref {given}"),
                None => return error,
            },
        },
    };
    error.message = format!("{what}: {}", error.message);
    error
}

/// Whether `text` holds `name` as a word of its own: a project "art" isn't named by "part" or
/// "art-old".
fn says(text: &str, name: &str) -> bool {
    let inside = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    text.match_indices(name).any(|(at, _)| {
        !text[..at].ends_with(inside) && !text[at + name.len()..].starts_with(inside)
    })
}

/// What a log line says of a call's error or of its pending confirmation, from the JSON the
/// panels get: ids only. The whole JSON names projects, assets and collections, and in one
/// string the shareable bundle can't number them (Appendix M "Bundles and the redaction
/// preview").
#[derive(Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct Logged {
    /// The error's code; empty for a pending call.
    pub code: String,
    /// The call's trace id; empty for a pending call.
    pub trace_id: String,
    /// The pending confirmation's id; empty for an error.
    pub confirmation_id: String,
}

impl Logged {
    pub fn of(json: &str) -> Logged {
        serde_json::from_str(json).unwrap_or_default()
    }
}

/// The error result for a call the core couldn't take or finish (module docs). `trace_id` is
/// the call's.
pub fn client_error(e: &ClientError, trace_id: &str) -> ErrorBody {
    match e {
        ClientError::Refused(error) | ClientError::UnknownWorkspace { error, .. } => error.clone(),
        ClientError::Incompatible { core_protocol } => {
            let mut error = ErrorBody::new(&PROTOCOL_INCOMPATIBLE, e.to_string(), trace_id);
            if !core_protocol.is_empty() {
                error.data = Some(json!({ "core_protocol": core_protocol }));
            }
            error
        }
        ClientError::NotConnected => unreachable(
            "The core isn't connected, so nothing was sent. Try again once it is.",
            false,
            "not_connected",
            trace_id,
        ),
        ClientError::Closed => unreachable(
            "The connection to the core closed while the call was under way. It may have run.",
            true,
            "closed",
            trace_id,
        ),
        ClientError::WorkspaceChanged => unreachable(
            "The workspace changed before this was sent, so nothing was sent.",
            false,
            "workspace_changed",
            trace_id,
        ),
        ClientError::Protocol(fault) => lil_client::protocol_fault_body(fault, trace_id),
        other => ErrorBody::new(&CORE_UNREACHABLE, other.to_string(), trace_id),
    }
}

/// A `core.unreachable` body the bridge makes itself, with `data: {sent, reason}` so a panel can
/// tell "nothing was sent" (`sent: false`) from "it may have been sent, and may have run"
/// (`sent: true`: lil-client's `Closed` doesn't know which) without reading the message:
/// `reason` is `not_connected`, `closed` or `workspace_changed`.
fn unreachable(message: &str, sent: bool, reason: &str, trace_id: &str) -> ErrorBody {
    let mut error = ErrorBody::new(&CORE_UNREACHABLE, message, trace_id);
    error.data = Some(json!({ "sent": sent, "reason": reason }));
    error
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: APP-028
    fn cancel_of_an_unknown_id_is_false() {
        let mut r: Requests<u32> = Requests::new();
        assert!(r.cancel("rq_404").is_none(), "an id never opened");
        let id = r.open(7);
        assert!(id.starts_with("rq_"), "{id}");
        assert!(r.is_open(&id));
        assert_eq!(r.cancel(&id), Some(7));
        assert!(r.cancel(&id).is_none(), "cancelled already");
        // Its outcome, arriving late, is dropped.
        assert!(r.finish(&id).is_none());
    }

    /// The core keeps names out of its messages (QA-084), so the panels' words name what the
    /// call was about from the error's data, once, whatever else the data holds.
    #[test] // spec: APP-028, QA-084
    fn an_error_is_shown_with_the_name_its_data_holds() {
        let shown = |message: &str, data| {
            named(ErrorBody::new(&CORE_UNREACHABLE, message, "tr_1").about(data)).message
        };
        let both = json!({"project": "sketchbook", "asset_id": "crane"});
        assert_eq!(
            shown("No such asset.", both.clone()),
            "Asset sketchbook/crane: No such asset."
        );
        assert_eq!(
            shown("Not collected: sketchbook/crane", both),
            "Not collected: sketchbook/crane",
            "said already"
        );
        assert_eq!(
            shown(
                "It was needed for an input of an asset.",
                json!({"project": "sketchbook", "asset_id": "crane", "ref": "kite@1.0.0"})
            ),
            "Asset sketchbook/crane (kite@1.0.0): It was needed for an input of an asset."
        );
        assert_eq!(
            shown("This is not a valid ref.", json!({"ref": "crane@1.0.0"})),
            "Ref crane@1.0.0: This is not a valid ref."
        );
        assert_eq!(
            shown("Taken.", json!({"project": "harbor"})),
            "Project harbor: Taken."
        );
        assert_eq!(
            shown("Taken.", json!({"collection": "Mood", "id": "x"})),
            "\u{201c}Mood\u{201d}: Taken."
        );
        assert_eq!(shown("Busy.", json!({"project": 7, "why": "x"})), "Busy.");
        // Only a word of its own is the name.
        for message in [
            "It can't start: part of it is gone.",
            "Not in art-old or art_2.",
        ] {
            assert_eq!(
                shown(message, json!({"project": "art"})),
                format!("Project art: {message}")
            );
        }
        assert_eq!(
            shown("Not in `art`.", json!({"project": "art"})),
            "Not in `art`."
        );
    }

    /// A log line says which error or confirmation it was, and nothing of what the call named.
    #[test] // spec: QA-084
    fn a_logged_call_holds_its_ids_alone() {
        let error = named(
            ErrorBody::new(&CORE_UNREACHABLE, "Taken.", "tr_1").about(json!({"project": "art"})),
        );
        let logged = Logged::of(&serde_json::to_string(&error).unwrap());
        assert_eq!(
            (&*logged.code, &*logged.trace_id, &*logged.confirmation_id),
            (CORE_UNREACHABLE.code, "tr_1", "")
        );
        let pending = json!({"confirmation_id": "c_1", "retry_token": "rt", "covers": ["cap"]});
        assert_eq!(
            Logged::of(&pending.to_string()),
            Logged {
                confirmation_id: "c_1".to_string(),
                ..Logged::default()
            }
        );
        assert_eq!(Logged::of("no JSON"), Logged::default());
    }

    #[test] // spec: APP-028
    fn ids_are_unique_and_finish_once() {
        let mut a: Requests<()> = Requests::new();
        let mut b: Requests<()> = Requests::new();
        let (x, y) = (a.open(()), b.open(()));
        assert_ne!(x, y, "unique across objects too");
        assert!(a.finish(&x).is_some());
        assert!(a.finish(&x).is_none(), "a second outcome is dropped");
        assert!(!a.set(&x, ()), "a finished id takes no handle");
        assert_eq!((a.len(), b.len()), (0, 1));
        assert_eq!(b.drain().len(), 1);
        assert!(b.is_empty());
    }

    #[test] // spec: APP-028
    fn a_core_that_cannot_be_used_is_core_unreachable() {
        let e = client_error(&ClientError::NotConnected, "tr_0000000000000001");
        assert_eq!(e.code, "core.unreachable");
        assert_eq!(e.trace_id, "tr_0000000000000001");
        assert!(e.message.contains("nothing was sent"), "{}", e.message);
        let e = client_error(&ClientError::Closed, "tr_1");
        assert!(e.message.contains("may have run"), "{}", e.message);
        let refused = ErrorBody::new(
            &lil_protocol::codes::WORKSPACE_UNSUPPORTED,
            "not served",
            "t_1",
        );
        let e = client_error(&ClientError::Refused(refused), "tr_1");
        assert_eq!(e.code, "workspace.unsupported", "the core's own code");
        let e = client_error(
            &ClientError::Incompatible {
                core_protocol: "2.0".into(),
            },
            "tr_1",
        );
        assert_eq!(e.code, "protocol.incompatible");
        assert_eq!(e.data, Some(json!({"core_protocol": "2.0"})));
    }

    /// A call refused because the session's workspace changed is `core.unreachable`, the code
    /// the panels' queues stop on, and says that nothing was sent.
    #[test] // spec: APP-028, ARCH-030
    fn a_call_for_a_workspace_the_session_left_is_core_unreachable() {
        let e = client_error(&ClientError::WorkspaceChanged, "tr_0000000000000001");
        assert_eq!(e.code, "core.unreachable");
        assert_eq!(
            e.message,
            "The workspace changed before this was sent, so nothing was sent."
        );
        assert_eq!(e.trace_id, "tr_0000000000000001");
    }

    /// The bridge's three `core.unreachable` bodies say in `data` whether anything was sent and
    /// why, beside their unchanged code, category, retry and message.
    #[test] // spec: APP-028
    fn the_unreachable_bodies_say_whether_anything_was_sent() {
        for (e, sent, reason, message) in [
            (
                ClientError::NotConnected,
                false,
                "not_connected",
                "The core isn't connected, so nothing was sent. Try again once it is.",
            ),
            (
                ClientError::Closed,
                true,
                "closed",
                "The connection to the core closed while the call was under way. It may have run.",
            ),
            (
                ClientError::WorkspaceChanged,
                false,
                "workspace_changed",
                "The workspace changed before this was sent, so nothing was sent.",
            ),
        ] {
            let body = client_error(&e, "tr_1");
            assert_eq!(body.code, "core.unreachable", "{reason}");
            assert_eq!(body.message, message);
            assert_eq!(body.trace_id, "tr_1");
            assert_eq!(body.data, Some(json!({"sent": sent, "reason": reason})));
            let wire = serde_json::to_value(&body).unwrap();
            assert_eq!(wire["category"], "transient", "{reason}");
            assert_eq!(wire["retry"], "same_idempotency_key", "{reason}");
            assert_eq!(wire["data"], json!({"sent": sent, "reason": reason}));
        }
    }

    /// The workspace a call is bound to follows `Core.workspace`: none before the first state,
    /// the hello's id once a state carries it, kept by a state that carries none (`connecting`),
    /// and none again for a hello without a workspace.
    #[test] // spec: APP-028, ARCH-030
    fn the_shown_workspace_follows_the_workspace_property() {
        let mut shown = ShownWorkspace::default();
        assert_eq!(shown.id(), None, "before the first state");
        shown.apply(None);
        assert_eq!(shown.id(), None);
        shown.apply(Some(Some(r#"{"id":"0123456789abcdef","path":"C:\\ws"}"#)));
        assert_eq!(shown.id(), Some("0123456789abcdef"));
        shown.apply(None);
        assert_eq!(shown.id(), Some("0123456789abcdef"), "kept by `connecting`");
        shown.apply(Some(Some(r#"{"id":"00000000000000aa","path":"D:\\b"}"#)));
        assert_eq!(shown.id(), Some("00000000000000aa"));
        shown.apply(Some(None));
        assert_eq!(shown.id(), None, "a hello without a workspace");
    }

    /// PROTO-3: a protocol fault isn't an unreachable core, and the same request would only be
    /// faulted again. An invalid request, or one too long to send, is `params.invalid`; any other
    /// fault is `core.bug`. The fault's text is kept.
    #[test] // spec: APP-028, QA-010
    fn a_protocol_fault_is_params_invalid_or_core_bug() {
        use lil_protocol::{RpcError, rpc_code};
        for (code, want, retry) in [
            (rpc_code::INVALID_PARAMS, "params.invalid", "after_resolve"),
            (rpc_code::LINE_TOO_LONG, "params.invalid", "after_resolve"),
            (rpc_code::INTERNAL_ERROR, "core.bug", "never"),
            (rpc_code::METHOD_NOT_FOUND, "core.bug", "never"),
            (rpc_code::PARSE_ERROR, "core.bug", "never"),
        ] {
            let fault = ClientError::Protocol(RpcError::new(code, "the fault's own words"));
            let e = client_error(&fault, "tr_1");
            assert_eq!(e.code, want, "{code}");
            assert_eq!(serde_json::to_value(e.retry).unwrap(), retry, "{code}");
            assert_eq!(e.trace_id, "tr_1");
            assert!(
                e.message.contains("the fault's own words"),
                "{code}: {}",
                e.message
            );
        }
        // The client refused it before sending.
        let too_long = ClientError::Protocol(RpcError::new(
            rpc_code::LINE_TOO_LONG,
            "the tools/call request is longer than the 4 MiB line limit",
        ));
        let e = client_error(&too_long, "tr_1");
        assert!(e.message.starts_with("Nothing was sent"), "{}", e.message);
    }
}
