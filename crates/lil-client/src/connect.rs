//! Finding, starting, verifying and greeting the core, and draining it (ARCH-004, ARCH-014,
//! ARCH-018, ARCH-019, ARCH-023, ARCH-027).
//!
//! [`Client::connect`]:
//! 1. **Find or start.** `open_client` is retried with a backoff from 25 ms, doubling to
//!    250 ms. A busy pipe is retried. No pipe is [`ClientError::NotRunning`] under
//!    [`StartPolicy::NoStart`]; otherwise the core is started through its own launcher
//!    (`lil-core --launch` with the configured `spawn_env`), so that it outlives this client
//!    (ARCH-019, [`spawn_orphan`]), and the search goes on. The deadline is `start_timeout`, the
//!    launch included; while the core this client started that way (the core it "spawned", below)
//!    is still alive it extends up to `start_hard_cap`. When that
//!    core has exited, code 3 (it lost the start race to another core) or 0 (it ran and was
//!    stopped) means the search goes on, and a new core is spawned only if no other serves: its
//!    launch gets `start_timeout` anew, within `start_hard_cap`. Any other code is
//!    [`ClientError::StartFailed`].
//! 2. **Verify** (ARCH-027): the pipe's server PID is opened at once; its user must be the
//!    current user and its executable must be in `server_dirs`, else
//!    [`ClientError::Untrusted`]. Nothing is sent to an untrusted server.
//! 3. **`core/prove`** (Appendix G "Connections"): the pid names the pipe's creator, whoever holds
//!    the pipe now, so the holder proves itself before it hears anything about this client. The
//!    client calls `core/prove` with the name of a fresh event ([`ProofEvent`]) and then looks at
//!    the event: whatever the server answered, only the event set is a proof. A failed proof
//!    warns and doesn't block (ARCH-027, owner decision 2026-12-18): the client logs it, keeps
//!    it ([`Client::proof_warning`], for Diagnostics and `lil status`) and carries on with the
//!    hello, so a core from before protocol 1.3, which answers -32001, still serves it. Only an
//!    elevated client ([`ClientConfig::proof_required`]) stops there: [`ClientError::Untrusted`],
//!    and nothing more is sent. The proof shares the hello's deadline and its early close
//!    (below), so a slow start of this client's own core is [`ClientError::Timeout`] at worst,
//!    never untrusted.
//! 4. **`core/hello`.** The core claims its pipe before it opens the suite `state.db`, so the
//!    connection may close before the hello reply when that core then fails to start. If this
//!    client spawned that core, its exit code (waited for up to 10 s) says why. Otherwise the
//!    find loop runs once more (the client's own core then reports its failure); a second
//!    early close is [`ClientError::Closed`]. A server that cannot be inspected because it is
//!    gone is the same race; one that cannot be inspected for any other reason (another
//!    user's process) is [`ClientError::Untrusted`].
//! 5. **Version direction** (ARCH-023). On `protocol.incompatible` a client whose
//!    major is greater than the core's sends `core/drain` on that connection, waits up to 60 s
//!    for the pipe to go, starts a new core and says hello once more. Any other client, and
//!    any client under [`StartPolicy::NoStart`] (it could not start the replacement), reports
//!    [`ClientError::Incompatible`] at once and leaves the core running (ARCH-014).

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lil_platform::IdSource as _;
use lil_platform::RandomIds;
use lil_platform::launch::{LAUNCH_ARG, spawn_orphan};
use lil_platform::paths::folder_key;
use lil_platform::pipe::{ConnectError, ProofEvent, open_client, server_pid};
use lil_platform::process::{
    ProcessHandle, ProcessInfo, ProcessInspector as _, SpawnRequest, SystemInspector,
    current_user_sid,
};
use lil_protocol::codes::{CORE_DRAINING, PROTOCOL_INCOMPATIBLE, WORKSPACE_UNKNOWN};
use lil_protocol::{
    ALL_TOPICS, CAPABILITIES, DrainResult, HelloParams, HelloResult, NO_WORKSPACE, Outcome,
    PingResult, ProveParams, RpcError, SubscribeParams, SubscribeResult, ToolCallParams,
    ToolDescriptor, ToolOutput, ToolsListResult, UnsubscribeParams, UnsubscribeResult, method,
    rpc_code, schema_hash, takes_all_topics,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(test)]
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep, timeout, timeout_at};

use crate::conn::{Conn, EventStream};
use crate::{ClientConfig, ClientError, NOT_PROVED, StartFailure, StartPolicy, WRONG_FOLDER};

/// The first pause between attempts to open the pipe.
const BACKOFF_START: Duration = Duration::from_millis(25);
/// The longest pause between attempts.
const BACKOFF_MAX: Duration = Duration::from_millis(250);
/// The exit code of a core that lost the race for the pipe to another core.
const LOST_RACE: u32 = 3;
/// The exit code of a core that stopped normally (idle, drained, session end).
const NORMAL_EXIT: u32 = 0;
/// How long a client waits for the exit code of a core it started that closed the connection
/// before saying hello.
const EARLY_CLOSE_WAIT: Duration = Duration::from_secs(10);
/// How long an automatic drain-and-replace waits for the old core's pipe to go.
const REPLACE_WAIT: Duration = Duration::from_secs(60);

/// A connection with a session on the core.
pub struct Client {
    conn: Arc<Conn>,
    hello: HelloResult,
    proof_warning: Option<String>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("session_id", &self.hello.session_id)
            .field("core", &self.hello.core)
            .finish_non_exhaustive()
    }
}

/// What `core/hello` led to.
enum Handshake {
    Ready(Box<Client>),
    /// The core refused the hello for another major version; the connection is still open
    /// (`core/drain` is allowed on it when this client's major is greater).
    Incompatible {
        core_protocol: String,
        conn: Arc<Conn>,
    },
}

impl Client {
    /// Finds or starts the channel's core, verifies it and says hello (module docs).
    pub async fn connect(cfg: &ClientConfig) -> Result<Client, ClientError> {
        let (core_protocol, conn) = match handshake(cfg).await? {
            Handshake::Ready(client) => return Ok(*client),
            Handshake::Incompatible {
                core_protocol,
                conn,
            } => (core_protocol, conn),
        };
        // Only a newer client replaces the core (ARCH-023); an older one leaves it running
        // (ARCH-014). A client that may not start a core never stops one either: it could not put
        // a new one in its place.
        let older_core = core_protocol
            .parse::<lil_protocol::ProtocolVersion>()
            .is_ok_and(|core| cfg.protocol.major > core.major);
        if !older_core || cfg.start == StartPolicy::NoStart {
            return Err(ClientError::Incompatible { core_protocol });
        }
        let deadline = Instant::now() + REPLACE_WAIT;
        // A greater major is drained at once (ARCH-023): it is never asked to confirm.
        if !send_drain(&conn, deadline).await? {
            return Err(unexpected_pending(method::DRAIN));
        }
        drop(conn);
        wait_gone(&cfg.env.pipe_name(), deadline).await?;
        match handshake(cfg).await? {
            Handshake::Ready(client) => Ok(*client),
            Handshake::Incompatible { core_protocol, .. } => {
                Err(ClientError::Incompatible { core_protocol })
            }
        }
    }

    /// The core's reply to `core/hello`.
    pub fn hello(&self) -> &HelloResult {
        &self.hello
    }

    /// Why the core's `core/prove` failed, when it did and this client carried on all the same
    /// (module docs, step 3); `None` when it proved that it holds its pipe.
    pub fn proof_warning(&self) -> Option<&str> {
        self.proof_warning.as_deref()
    }

    /// Whether the connection has closed: every later call is [`ClientError::Closed`], and a
    /// new [`Client::connect`] is needed (it starts a core if none runs).
    pub fn is_closed(&self) -> bool {
        self.conn.is_closed()
    }

    /// `tools/call`. Without `key`, a fresh idempotency key `ik_<16 hex>` is minted
    /// (ARCH-110: `lil-client` owns idempotency keys), so the call runs once; pass the same key
    /// again to retry it. A tool's failure is an error [`Outcome`], not a [`ClientError`].
    pub async fn call_tool(
        &self,
        name: &str,
        args: serde_json::Map<String, Value>,
        key: Option<String>,
    ) -> Result<Outcome<ToolOutput>, ClientError> {
        self.call_tool_traced(name, args, key, None).await
    }

    /// [`Client::call_tool`], carrying the caller's `trace_id` (ARCH-118).
    pub(crate) async fn call_tool_traced(
        &self,
        name: &str,
        args: serde_json::Map<String, Value>,
        key: Option<String>,
        trace_id: Option<String>,
    ) -> Result<Outcome<ToolOutput>, ClientError> {
        let params = ToolCallParams {
            name: name.to_string(),
            arguments: args,
            idempotency_key: Some(key.unwrap_or_else(|| RandomIds.id("ik"))),
            trace_id,
        };
        let result = self
            .conn
            .call(method::TOOLS_CALL, to_value(&params))
            .await?;
        decode(result, method::TOOLS_CALL)
    }

    /// `app/confirmations.list` (APP-043): the confirmations in `state`, newest first. A `cli`
    /// session may call it too (read-only); it needs `confirmations.v1` in the shared
    /// capabilities, which this client offers.
    pub async fn confirmations(
        &self,
        state: lil_protocol::app::ListWhich,
    ) -> Result<Outcome<lil_protocol::app::ConfirmationsListResult>, ClientError> {
        let params = lil_protocol::app::ConfirmationsListParams {
            state,
            limit: None,
            cursor: None,
        };
        let method = lil_protocol::app::CONFIRMATIONS_LIST;
        let result = self.conn.call(method, to_value(&params)).await?;
        decode(result, method)
    }

    /// An `app/*` method (APP-043) with `params`, its result as an [`Outcome`]: a refusal
    /// (`caller.not_allowed` for a caller that may not call it, say) is an error outcome, not
    /// a [`ClientError`]. A method outside `app/` is [`ClientError::Protocol`] and is not sent:
    /// the session methods have their own calls.
    pub async fn app_call(
        &self,
        method: &str,
        params: Value,
    ) -> Result<Outcome<Value>, ClientError> {
        if !method.starts_with(method::APP_PREFIX) {
            return Err(ClientError::Protocol(RpcError::new(
                rpc_code::INVALID_REQUEST,
                format!("{method} is not an app/* method"),
            )));
        }
        let result = self.conn.call(method, params).await?;
        decode(result, method)
    }

    /// `core/ping` (Appendix M "`core/ping`", PDF-R16): the cheap read of "Not answering",
    /// which the core answers on the connection's own task. Send it only to a core that shares
    /// `diagnostics.v1`; an older one answers -32601 ([`ClientError::Protocol`]).
    pub async fn ping(&self) -> Result<(), ClientError> {
        let result = self.conn.call(method::PING, json!({})).await?;
        match decode::<PingResult>(result, method::PING)? {
            Outcome::Ok(PingResult {}) => Ok(()),
            Outcome::Error { error } => Err(ClientError::Refused(error)),
            Outcome::PendingConfirmation(_) => Err(unexpected_pending(method::PING)),
        }
    }

    /// `backup/password` (protocol 1.5, Appendix L): the repository password of `destination`,
    /// which the core gives only to a `cli` session whose process restic started for an
    /// operation of the core that is open. A refusal (`caller.not_allowed`) is an error
    /// outcome, not a [`ClientError`]. Needs `backups.v1` in the shared capabilities, which
    /// this client offers; the caller checks the hello first. The answer is never logged.
    pub async fn backup_password(
        &self,
        destination: &str,
    ) -> Result<Outcome<lil_protocol::backup::BackupPasswordResult>, ClientError> {
        let params = lil_protocol::backup::BackupPasswordParams {
            destination: destination.to_string(),
        };
        let method = lil_protocol::backup::PASSWORD;
        let result = self.conn.call(method, to_value(&params)).await?;
        decode(result, method)
    }

    /// `backup/sheet_shown` (protocol 1.5, Appendix L "The recovery sheet"): the recovery sheet
    /// of the add that made `destination` is on screen, so the add stands. Only the connection
    /// that got the add's answer may send it, and only within the add's wait; a refusal
    /// (`caller.not_allowed`, `params.invalid`, a late one) is an error outcome, not a
    /// [`ClientError`]. Needs `backups.v1` in the shared capabilities, which this client offers.
    pub async fn backup_sheet_shown(
        &self,
        destination: &str,
    ) -> Result<Outcome<lil_protocol::backup::BackupSheetShownResult>, ClientError> {
        let params = lil_protocol::backup::BackupSheetShownParams {
            destination: destination.to_string(),
        };
        let method = lil_protocol::backup::SHEET_SHOWN;
        let result = self.conn.call(method, to_value(&params)).await?;
        decode(result, method)
    }

    /// `backup/add_state` (protocol 1.5, Appendix L "The recovery sheet"): where the add that
    /// made `destination` is (`waiting`, `undoing`, `stood` or `undone`), read only: for any
    /// connection, so a caller whose acknowledgement got no answer reads it on a new one. A
    /// refusal is an error outcome. Needs `backups.v1` in the shared capabilities, which this
    /// client offers.
    pub async fn backup_add_state(
        &self,
        destination: &str,
    ) -> Result<Outcome<lil_protocol::backup::BackupAddStateResult>, ClientError> {
        let params = lil_protocol::backup::BackupAddStateParams {
            destination: destination.to_string(),
        };
        let method = lil_protocol::backup::ADD_STATE;
        let result = self.conn.call(method, to_value(&params)).await?;
        decode(result, method)
    }

    /// `backup/reconnectable` (protocol 1.5, Appendix L): the repositories on connected drives
    /// that `lil backup reconnect` can add, one entry each. For a `cli` session whose hello said
    /// `non_interactive: false` and that shares `backups.v1`; a refusal is an error outcome.
    pub async fn backup_reconnectable(
        &self,
    ) -> Result<Outcome<lil_protocol::backup::BackupReconnectableResult>, ClientError> {
        let method = lil_protocol::backup::RECONNECTABLE;
        let params = lil_protocol::backup::BackupReconnectableParams {};
        let result = self.conn.call(method, to_value(&params)).await?;
        decode(result, method)
    }

    /// `backup/reconnect` (protocol 1.5, Appendix L): adds the repository `repo_id` on the
    /// volume `volume_guid` with the recovery sheet's `password`, under the same rules as
    /// [`Client::backup_reconnectable`]. The password is never logged.
    pub async fn backup_reconnect(
        &self,
        volume_guid: &str,
        repo_id: &str,
        password: &str,
    ) -> Result<Outcome<lil_protocol::backup::BackupReconnectResult>, ClientError> {
        let method = lil_protocol::backup::RECONNECT;
        let params = lil_protocol::backup::BackupReconnectParams {
            volume_guid: volume_guid.to_string(),
            repo_id: repo_id.to_string(),
            password: password.to_string(),
        };
        let result = self.conn.call(method, to_value(&params)).await?;
        decode(result, method)
    }

    /// The connection, for the session's own event sink.
    pub(crate) fn conn(&self) -> &Arc<Conn> {
        &self.conn
    }

    /// `topics` as this connection's core takes them: `*` only from
    /// [`lil_protocol::ALL_TOPICS_SINCE`] (an older core would refuse the whole call).
    fn on_the_wire(&self, mut topics: Vec<String>) -> Vec<String> {
        if !takes_all_topics(&self.hello.protocol) {
            topics.retain(|t| t != ALL_TOPICS);
        }
        topics
    }

    /// `lil/subscribe` on this connection with no stream of its own: the events reach every
    /// sink that wants them (the session's). `*` isn't sent to a core older than
    /// [`lil_protocol::ALL_TOPICS_SINCE`] (nothing is answered for it); nothing left to send
    /// answers at once.
    pub(crate) async fn subscribe_only(
        &self,
        topics: Vec<String>,
        since_seq: BTreeMap<String, u64>,
    ) -> Result<SubscribeResult, ClientError> {
        let topics = self.on_the_wire(topics);
        if topics.is_empty() {
            return Ok(SubscribeResult { topics: Vec::new() });
        }
        let params = SubscribeParams { topics, since_seq };
        let result = self.conn.call(method::SUBSCRIBE, to_value(&params)).await?;
        match decode::<SubscribeResult>(result, method::SUBSCRIBE)? {
            Outcome::Ok(subscribed) => Ok(subscribed),
            Outcome::Error { error } => Err(ClientError::Refused(error)),
            Outcome::PendingConfirmation(_) => Err(unexpected_pending(method::SUBSCRIBE)),
        }
    }

    /// `lil/unsubscribe` on this connection; as [`Client::subscribe_only`] for `*`.
    pub(crate) async fn unsubscribe_only(&self, topics: Vec<String>) -> Result<(), ClientError> {
        let topics = self.on_the_wire(topics);
        if topics.is_empty() {
            return Ok(());
        }
        let params = UnsubscribeParams { topics };
        let result = self
            .conn
            .call(method::UNSUBSCRIBE, to_value(&params))
            .await?;
        match decode::<UnsubscribeResult>(result, method::UNSUBSCRIBE)? {
            Outcome::Ok(_) => Ok(()),
            Outcome::Error { error } => Err(ClientError::Refused(error)),
            Outcome::PendingConfirmation(_) => Err(unexpected_pending(method::UNSUBSCRIBE)),
        }
    }

    /// `tools/list`: the tools this session may see.
    pub async fn list_tools(&self) -> Result<Vec<ToolDescriptor>, ClientError> {
        let result = self.conn.call(method::TOOLS_LIST, json!({})).await?;
        match decode::<ToolsListResult>(result, method::TOOLS_LIST)? {
            Outcome::Ok(list) => Ok(list.tools),
            Outcome::Error { error } => Err(ClientError::Refused(error)),
            Outcome::PendingConfirmation(_) => Err(unexpected_pending(method::TOOLS_LIST)),
        }
    }

    /// `lil/subscribe` (ARCH-032). The stream gets every event of `topics` from now on, after
    /// the replay from `since` (per topic; a topic missing from it means live events only).
    /// Cursors for topics not in `topics` are dropped.
    ///
    /// A cursor is honoured only for a topic new to this connection: the core ignores it for a
    /// topic already subscribed here, which keeps its place in the sequence instead (and its
    /// events then reach every stream subscribed to it).
    pub async fn subscribe(
        &self,
        topics: Vec<String>,
        since: BTreeMap<String, u64>,
    ) -> Result<EventStream, ClientError> {
        let since_seq = since
            .into_iter()
            .filter(|(topic, _)| topics.contains(topic))
            .collect();
        // Registered before the request is written: replays may beat the reply.
        let (sink, rx) = self.conn.add_sink(&topics).ok_or(ClientError::Closed)?;
        let params = SubscribeParams { topics, since_seq };
        let subscribed = match self.conn.call(method::SUBSCRIBE, to_value(&params)).await {
            Ok(result) => match decode::<SubscribeResult>(result, method::SUBSCRIBE) {
                Ok(Outcome::Ok(subscribed)) => Ok(subscribed),
                Ok(Outcome::Error { error }) => Err(ClientError::Refused(error)),
                Ok(Outcome::PendingConfirmation(_)) => Err(unexpected_pending(method::SUBSCRIBE)),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        match subscribed {
            Ok(subscribed) => Ok(EventStream::new(
                rx,
                subscribed.topics,
                sink,
                self.conn.clone(),
            )),
            Err(e) => {
                self.conn.remove_sink(sink);
                Err(e)
            }
        }
    }
}

/// What [`drain_and_wait`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrainOutcome {
    /// No core was running.
    NotRunning,
    /// The core accepted the drain and its pipe is gone.
    Stopped,
    /// The core has work, so it asked for your confirmation in LILITH
    /// (ARCH-023): it drains once you approve, and keeps serving until then. Not waited for.
    AwaitsConfirmation,
}

/// `lil core stop`: asks the channel's core to finish its work and exit, then waits up to
/// `within` for its pipe to go. Never starts a core.
///
/// The hello names no workspace (a stop does not depend on one). A core owned by the current
/// user is asked even when its executable is not in `server_dirs`: a drain is harmless and
/// clears a foreign core (ARCH-027). Either way the holder of the pipe proves itself first, as
/// the module docs say. A core whose protocol is newer than this client's refuses
/// the drain: [`ClientError::Incompatible`]. A core that is draining already refuses the hello
/// with `core.draining`, and this waits for it to go. A core whose drain would stop running
/// work asks for your confirmation: [`DrainOutcome::AwaitsConfirmation`], at once.
pub async fn drain_and_wait(
    cfg: &ClientConfig,
    within: Duration,
) -> Result<DrainOutcome, ClientError> {
    let pipe_name = cfg.env.pipe_name();
    let deadline = Instant::now() + within;
    let mut backoff = Backoff::new();
    let pipe = loop {
        match open_client(&pipe_name) {
            Ok(pipe) => break pipe,
            Err(ConnectError::NotFound) => return Ok(DrainOutcome::NotRunning),
            Err(ConnectError::Busy) => {}
            Err(ConnectError::Io(e)) => return Err(ClientError::Io(e)),
        }
        if Instant::now() >= deadline {
            return Err(ClientError::Timeout);
        }
        backoff.pause().await;
    };
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
    let inspected = match server_pid(&pipe) {
        Ok(pid) => SystemInspector
            .inspect(pid)
            .map_err(|e| unverifiable(pid, &e)),
        Err(e) if gone(&e) => Err(None),
        Err(e) => return Err(ClientError::Io(e)),
    };
    let info = match inspected {
        Ok(info) => {
            check_user(&info)?;
            info
        }
        // A server that cannot be verified is never asked (ARCH-027).
        Err(Some(untrusted)) => return Err(untrusted),
        // The server went away under us.
        Err(None) => {
            drop(pipe);
            wait_gone(&pipe_name, deadline).await?;
            return Ok(DrainOutcome::Stopped);
        }
    };

    let conn = Conn::start(pipe);
    match prove(&conn, deadline, &info, cfg.proof_required).await {
        // The server went away under us.
        Err(ClientError::Closed) => {
            drop(conn);
            wait_gone(&pipe_name, deadline).await?;
            return Ok(DrainOutcome::Stopped);
        }
        // A failed proof is logged; the stop goes on.
        proved => {
            proved?;
        }
    }
    let hello = hello_params(cfg, NO_WORKSPACE);
    match timeout_at(deadline, conn.call(method::HELLO, hello)).await {
        Err(_) => return Err(ClientError::Timeout),
        Ok(Err(ClientError::Closed)) => {}
        Ok(Err(e)) => return Err(e),
        Ok(Ok(result)) => match decode::<HelloResult>(result, method::HELLO)? {
            Outcome::Ok(_) => {}
            // The core decides about the drain from the refused connection's major.
            Outcome::Error { error } if error.code == PROTOCOL_INCOMPATIBLE.code => {}
            // Already shutting down (Appendix G "Connections"): wait for it to go.
            Outcome::Error { error } if error.code == CORE_DRAINING.code => {
                drop(conn);
                wait_gone(&pipe_name, deadline).await?;
                return Ok(DrainOutcome::Stopped);
            }
            Outcome::Error { error } => return Err(ClientError::Refused(error)),
            Outcome::PendingConfirmation(_) => return Err(unexpected_pending(method::HELLO)),
        },
    }
    if !send_drain(&conn, deadline).await? {
        return Ok(DrainOutcome::AwaitsConfirmation);
    }
    drop(conn);
    wait_gone(&pipe_name, deadline).await?;
    Ok(DrainOutcome::Stopped)
}

/// Step 3 of the module docs on `conn`, whose server was reported as `server`: `Ok(None)` with
/// the event set. Without it, [`ClientError::Untrusted`] when `required` (an elevated client),
/// else `Ok` with the warning, which is logged. [`ClientError::Closed`] is the connect race, for
/// the caller to take as it takes a hello's.
async fn prove(
    conn: &Conn,
    deadline: Instant,
    server: &ProcessInfo,
    required: bool,
) -> Result<Option<String>, ClientError> {
    let proof = ProofEvent::new().map_err(ClientError::Io)?;
    let params = to_value(&ProveParams {
        name: proof.name().to_string(),
    });
    match timeout_at(deadline, conn.call(method::PROVE, params)).await {
        Err(_) => return Err(ClientError::Timeout),
        Ok(Err(ClientError::Closed)) => return Err(ClientError::Closed),
        // What the server said counts for nothing: the event being set is the proof.
        Ok(_) => {}
    }
    if proof.is_set() {
        return Ok(None);
    }
    if required {
        return Err(ClientError::Untrusted {
            pid: server.pid,
            image: server.image.clone(),
            reason: NOT_PROVED.to_string(),
        });
    }
    let warning = format!(
        "The LILITH core (pid {}) didn't prove that it holds its pipe; LILITH carries on with it. \
         A core in another Windows session, or from a build older than protocol 1.3, can't prove it.",
        server.pid
    );
    tracing::warn!(pid = server.pid, image = %server.image.display(), "{warning}");
    Ok(Some(warning))
}

/// Sends `core/drain` on `conn`: `true` once it drains, `false` when it waits for your
/// confirmation. A connection that closes instead of answering counts as accepted (the core is
/// going); the frozen refusal is [`ClientError::Incompatible`].
async fn send_drain(conn: &Conn, deadline: Instant) -> Result<bool, ClientError> {
    match timeout_at(deadline, conn.call(method::DRAIN, json!({}))).await {
        Err(_) => Err(ClientError::Timeout),
        Ok(Err(ClientError::Closed)) => Ok(true),
        Ok(Err(e)) => Err(e),
        Ok(Ok(result)) => match decode::<DrainResult>(result, method::DRAIN)? {
            Outcome::Ok(_) => Ok(true),
            Outcome::Error { error } if error.code == PROTOCOL_INCOMPATIBLE.code => {
                Err(ClientError::Incompatible {
                    core_protocol: core_protocol(&error.data).unwrap_or_default(),
                })
            }
            Outcome::Error { error } => Err(ClientError::Refused(error)),
            Outcome::PendingConfirmation(_) => Ok(false),
        },
    }
}

/// Polls the pipe until it no longer exists; [`ClientError::Timeout`] at `deadline`.
async fn wait_gone(pipe_name: &str, deadline: Instant) -> Result<(), ClientError> {
    let mut backoff = Backoff::new();
    loop {
        match open_client(pipe_name) {
            Err(ConnectError::NotFound) => return Ok(()),
            // A draining core may still accept a connection; it is closed again at once.
            Ok(pipe) => drop(pipe),
            Err(ConnectError::Busy) => {}
            Err(ConnectError::Io(e)) => return Err(ClientError::Io(e)),
        }
        if Instant::now() >= deadline {
            return Err(ClientError::Timeout);
        }
        backoff.pause().await;
    }
}

/// One find-verify-hello pass.
async fn handshake(cfg: &ClientConfig) -> Result<Handshake, ClientError> {
    let mut finder = Finder::new(cfg);
    let pipe = finder.open().await?;
    handshake_from(cfg, &mut finder, pipe).await
}

/// Verify and hello on `pipe`, which `finder` opened. A connection that closes before the
/// hello reply without a start failure to report (another client's core that exited, or this
/// client's own core stopped normally) sends the client round the find loop once more, within
/// the same deadline: hello has no side effects, and a core that cannot start is then this
/// client's own, whose exit code is reported.
async fn handshake_from(
    cfg: &ClientConfig,
    finder: &mut Finder<'_>,
    pipe: NamedPipeClient,
) -> Result<Handshake, ClientError> {
    match greet(cfg, finder, pipe).await {
        Err(ClientError::Closed) => {
            let pipe = finder.open().await?;
            greet(cfg, finder, pipe).await
        }
        other => other,
    }
}

/// Steps 2 to 4 on the pipe `finder` opened: verify the server, have it prove it holds the pipe,
/// then say hello.
async fn greet(
    cfg: &ClientConfig,
    finder: &mut Finder<'_>,
    pipe: NamedPipeClient,
) -> Result<Handshake, ClientError> {
    // ARCH-027: the server process is opened at once, before anything is sent.
    let pid = match server_pid(&pipe) {
        Ok(pid) => pid,
        Err(_) => return Err(finder.closed_early(None).await),
    };
    let info = match SystemInspector.inspect(pid) {
        Ok(info) => info,
        Err(e) => match unverifiable(pid, &e) {
            Some(untrusted) if !finder.spawned_pid(pid) => return Err(untrusted),
            // Gone (the connect race), or this client's own core.
            _ => return Err(finder.closed_early(Some(pid)).await),
        },
    };
    check_user(&info)?;
    check_dir(cfg, &info)?;

    let conn = Conn::start(pipe);
    let deadline = finder.hello_deadline(pid);
    let proof_warning = match prove(&conn, deadline, &info, cfg.proof_required).await {
        Err(ClientError::Closed) => return Err(finder.closed_early(Some(pid)).await),
        proved => proved?,
    };
    let hello = hello_params(cfg, &cfg.workspace);
    let result = match timeout_at(deadline, conn.call(method::HELLO, hello)).await {
        Err(_) => return Err(ClientError::Timeout),
        Ok(Err(ClientError::Closed)) => return Err(finder.closed_early(Some(pid)).await),
        Ok(Err(e)) => return Err(e),
        Ok(Ok(result)) => result,
    };
    match decode::<HelloResult>(result, method::HELLO)? {
        Outcome::Ok(hello) => Ok(Handshake::Ready(Box::new(Client {
            conn,
            hello,
            proof_warning,
        }))),
        Outcome::Error { error } if error.code == PROTOCOL_INCOMPATIBLE.code => {
            match core_protocol(&error.data) {
                Some(core_protocol) => Ok(Handshake::Incompatible {
                    core_protocol,
                    conn,
                }),
                None => Err(ClientError::Refused(error)),
            }
        }
        Outcome::Error { error } if error.code == WORKSPACE_UNKNOWN.code => {
            match &cfg.workspace_origin {
                Some(origin) => Err(ClientError::UnknownWorkspace {
                    origin: origin.clone(),
                    default: crate::workspace::registered_default(&cfg.env),
                    error,
                }),
                None => Err(ClientError::Refused(error)),
            }
        }
        Outcome::Error { error } => Err(ClientError::Refused(error)),
        Outcome::PendingConfirmation(_) => Err(unexpected_pending(method::HELLO)),
    }
}

/// Finds the core's pipe, starting the core when allowed (step 1 of the module docs).
struct Finder<'a> {
    cfg: &'a ClientConfig,
    pipe_name: String,
    started: Instant,
    /// The core this client spawned, while it may still be the one starting.
    spawned: Option<ProcessHandle>,
    /// This client has spawned a core: one it spawns now replaces a core that ended.
    launched: bool,
}

impl<'a> Finder<'a> {
    fn new(cfg: &'a ClientConfig) -> Finder<'a> {
        Finder {
            cfg,
            pipe_name: cfg.env.pipe_name(),
            started: Instant::now(),
            spawned: None,
            launched: false,
        }
    }

    /// Whether `pid` is the core this client spawned.
    fn spawned_pid(&self, pid: u32) -> bool {
        self.spawned.as_ref().is_some_and(|h| h.pid() == pid)
    }

    fn spawned_alive(&self) -> bool {
        self.spawned
            .as_ref()
            .is_some_and(|h| matches!(h.exit_code(), Ok(None)))
    }

    /// `start_timeout`, extended up to `start_hard_cap` while the spawned core is alive.
    fn deadline(&self) -> Instant {
        if self.spawned_alive() {
            self.hard_deadline()
        } else {
            self.started + self.cfg.start_timeout
        }
    }

    /// The end of the start, whatever happens.
    fn hard_deadline(&self) -> Instant {
        self.started + self.cfg.start_hard_cap.max(self.cfg.start_timeout)
    }

    /// Until when a launch made at `now` may take. The first counts inside `start_timeout`. One
    /// that follows a lost race gets that long anew: what the race left can be too little to start
    /// anything.
    fn launch_deadline(&self, now: Instant) -> Instant {
        if self.launched {
            self.hard_deadline().min(now + self.cfg.start_timeout)
        } else {
            self.deadline()
        }
    }

    /// The hello may take until the start's hard cap when this client started the core
    /// serving `pid` (it may still be opening its state), else `start_timeout` from now.
    fn hello_deadline(&self, pid: u32) -> Instant {
        match &self.spawned {
            Some(h) if h.pid() == pid => self.hard_deadline(),
            _ => Instant::now() + self.cfg.start_timeout,
        }
    }

    async fn open(&mut self) -> Result<NamedPipeClient, ClientError> {
        let mut backoff = Backoff::new();
        loop {
            match open_client(&self.pipe_name) {
                Ok(pipe) => return Ok(pipe),
                // A connection took the free instance; the core makes the next one at once.
                Err(ConnectError::Busy) => {}
                Err(ConnectError::NotFound) => self.not_found().await?,
                Err(ConnectError::Io(e)) => return Err(ClientError::Io(e)),
            }
            if Instant::now() >= self.deadline() {
                return Err(ClientError::Timeout);
            }
            backoff.pause().await;
        }
    }

    /// No pipe: wait for the core this client started, or start one.
    async fn not_found(&mut self) -> Result<(), ClientError> {
        if let Some(handle) = &self.spawned {
            match handle.exit_code() {
                // Still starting.
                Ok(None) => return Ok(()),
                // It lost the race and the winner is gone too, or it ran and was stopped
                // (drained by another client): not a start failure; start another below.
                Ok(Some(LOST_RACE | NORMAL_EXIT)) => self.spawned = None,
                Ok(Some(code)) => return Err(self.start_failed(Some(code))),
                Err(e) => return Err(ClientError::Io(e)),
            }
        }
        match self.cfg.start {
            StartPolicy::NoStart => Err(ClientError::NotRunning),
            StartPolicy::StartIfNeeded => {
                let launcher = SpawnRequest {
                    exe: self.cfg.core_exe.clone(),
                    args: vec![LAUNCH_ARG.into()],
                    extra_env: self.cfg.spawn_env.clone(),
                    remove_env: Vec::new(),
                };
                let now = Instant::now();
                let within = self.launch_deadline(now).saturating_duration_since(now);
                // The launch blocks, and `lil-mcp` has one runtime thread.
                let launched = spawn_blocking(move || spawn_orphan(&launcher, within)).await;
                match launched.unwrap_or_else(|e| Err(io::Error::other(e))) {
                    Ok(handle) => {
                        self.spawned = Some(handle);
                        self.launched = true;
                        Ok(())
                    }
                    // The launch ran out of time; an error Windows gave has its code.
                    Err(e) if e.kind() == io::ErrorKind::TimedOut && e.raw_os_error().is_none() => {
                        Err(ClientError::Timeout)
                    }
                    Err(source) => Err(ClientError::CannotStart {
                        exe: self.cfg.core_exe.clone(),
                        source,
                    }),
                }
            }
        }
    }

    /// The connection to the core serving `server_pid` (if known) closed before the hello
    /// reply, or the server could not be inspected. When this client started that core, its
    /// exit code says why (it claims the pipe before it opens the suite `state.db`).
    async fn closed_early(&mut self, server_pid: Option<u32>) -> ClientError {
        let Some(handle) = &self.spawned else {
            return ClientError::Closed;
        };
        if server_pid.is_some_and(|pid| pid != handle.pid()) {
            return ClientError::Closed;
        }
        match timeout(EARLY_CLOSE_WAIT, handle.wait()).await {
            // It lost the race, or ran and was stopped normally (another client drained it
            // inside the hello window): not a start failure. Forgotten, so a retry of the
            // find loop may start a new one.
            Ok(Ok(LOST_RACE | NORMAL_EXIT)) => {
                self.spawned = None;
                ClientError::Closed
            }
            Ok(Ok(code)) => self.start_failed(Some(code)),
            _ => ClientError::Closed,
        }
    }

    fn start_failed(&self, exit_code: Option<u32>) -> ClientError {
        ClientError::StartFailed {
            exit_code,
            kind: StartFailure::from_exit_code(exit_code),
            state_db: self.cfg.env.suite_state_db(),
            logs_dir: self.cfg.env.logs_dir(),
        }
    }
}

/// 25 ms, doubling to 250 ms.
struct Backoff(Duration);

impl Backoff {
    fn new() -> Backoff {
        Backoff(BACKOFF_START)
    }

    async fn pause(&mut self) {
        sleep(self.0).await;
        self.0 = (self.0 * 2).min(BACKOFF_MAX);
    }
}

/// What an `inspect` failure for the server `pid` means. `None`: the process is gone (the
/// connect race). Anything else (another user's process that cannot be opened, say) makes
/// the server untrusted (ARCH-027), named by its PID.
fn unverifiable(pid: u32, e: &io::Error) -> Option<ClientError> {
    if e.kind() == io::ErrorKind::NotFound {
        return None;
    }
    Some(ClientError::Untrusted {
        pid,
        // Unknown: the process could not be opened to read it.
        image: PathBuf::new(),
        reason: format!("it cannot be verified: {e}"),
    })
}

/// ARCH-027: the server runs as the current user.
fn check_user(info: &ProcessInfo) -> Result<(), ClientError> {
    let me = current_user_sid().map_err(ClientError::Io)?;
    if info.user_sid.eq_ignore_ascii_case(&me) {
        Ok(())
    } else {
        Err(ClientError::Untrusted {
            pid: info.pid,
            image: info.image.clone(),
            reason: "it runs as another user".to_string(),
        })
    }
}

/// ARCH-027: the server's executable is in one of `server_dirs`.
fn check_dir(cfg: &ClientConfig, info: &ProcessInfo) -> Result<(), ClientError> {
    let trusted = info.image.parent().is_some_and(|dir| {
        let dir = folder_key(dir);
        !dir.is_empty() && cfg.server_dirs.iter().any(|d| folder_key(d) == dir)
    });
    if trusted {
        return Ok(());
    }
    let dirs: Vec<String> = cfg
        .server_dirs
        .iter()
        .map(|d| d.display().to_string())
        .collect();
    Err(ClientError::Untrusted {
        pid: info.pid,
        image: info.image.clone(),
        reason: format!("{WRONG_FOLDER} ({})", dirs.join("; ")),
    })
}

/// The `core/hello` params of `cfg`, naming `workspace`.
fn hello_params(cfg: &ClientConfig, workspace: &str) -> Value {
    to_value(&HelloParams {
        protocol: cfg.protocol.to_string(),
        build_id: cfg.build_id.clone(),
        schema_hash: schema_hash(),
        capabilities: CAPABILITIES.iter().map(|c| (*c).to_string()).collect(),
        caller_kind: cfg.caller_kind.to_string(),
        non_interactive: cfg.non_interactive,
        workspace: workspace.to_string(),
        engine_token: None,
        profile_id: None,
    })
}

/// `data.core_protocol` of a `protocol.incompatible` refusal.
fn core_protocol(data: &Option<Value>) -> Option<String> {
    data.as_ref()?
        .get("core_protocol")?
        .as_str()
        .map(str::to_string)
}

fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("protocol params serialise")
}

/// A method's `result` as its `Outcome<T>`.
fn decode<T: DeserializeOwned>(result: Value, method: &str) -> Result<Outcome<T>, ClientError> {
    serde_json::from_value(result).map_err(|e| {
        ClientError::Protocol(RpcError::new(
            rpc_code::PARSE_ERROR,
            format!("the core's {method} result is not readable: {e}"),
        ))
    })
}

fn unexpected_pending(method: &str) -> ClientError {
    ClientError::Protocol(RpcError::new(
        rpc_code::INVALID_REQUEST,
        format!("the core answered {method} with pending_confirmation, which it never does"),
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use lil_protocol::CallerKind;
    use lil_testkit::{TestEnv, ensure_built, sha256_file};

    use super::*;

    /// The connect race of step 3, met on purpose: the core claims its pipe before it checks
    /// the suite `state.db`, and releases it before it exits. The pipe is opened the moment it
    /// exists, so every connection here is made before the core exits (a loop of plain
    /// connects at the production backoff rarely lands in that window). Each must still be the
    /// start failure, never `Closed` or `Io`.
    #[test] // spec: CORE-004
    fn connection_made_before_a_failing_core_exits_is_a_start_failure() {
        const DEADLINE: std::time::Duration = Duration::from_secs(30);
        let env = TestEnv::new();
        let bins = ensure_built();
        let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
        cfg.core_exe = bins.lil_core.clone();
        cfg.server_dirs = vec![bins.dir.clone()];
        cfg.spawn_env = env.child_env();
        let db = env.env.suite_state_db();
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        std::fs::write(&db, vec![0xAB_u8; 4096]).unwrap();
        let before = sha256_file(&db);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let mut met = 0;
        for round in 0..20 {
            let mut finder = Finder::new(&cfg);
            rt.block_on(finder.not_found()).expect("spawn the core");
            let pipe = rt.block_on(async {
                let deadline = Instant::now() + DEADLINE;
                loop {
                    match open_client(&finder.pipe_name) {
                        Ok(pipe) => return Some(pipe),
                        Err(ConnectError::NotFound | ConnectError::Busy) => {}
                        Err(ConnectError::Io(e)) => panic!("round {round}: {e}"),
                    }
                    // Exited before the pipe was seen: no connection this round.
                    if !finder.spawned_alive() {
                        return None;
                    }
                    assert!(Instant::now() < deadline, "round {round}: no pipe, no exit");
                    tokio::task::yield_now().await;
                }
            });
            let Some(pipe) = pipe else { continue };
            met += 1;
            let result = rt.block_on(async {
                tokio::time::timeout(DEADLINE, greet(&cfg, &mut finder, pipe)).await
            });
            match result.expect("greet did not finish within the deadline") {
                Err(ClientError::StartFailed {
                    exit_code: Some(5),
                    kind: StartFailure::StateDamaged,
                    state_db,
                    ..
                }) => assert_eq!(state_db, db),
                Err(other) => panic!("round {round}: expected StartFailed(5), got {other:?}"),
                Ok(_) => panic!("round {round}: a damaged core said hello"),
            }
        }
        assert!(met > 0, "no round connected before the core exited");
        assert_eq!(sha256_file(&db), before, "{} was changed", db.display());
    }

    /// The time a start may take is over when this client's own core has lost the race and the
    /// winner is gone too: the next core's launch gets that time anew, whichever way the lost race
    /// was seen, and the core it started is waited for as the first one was.
    #[test] // spec: ARCH-019
    fn a_launch_after_a_lost_race_gets_the_time_of_a_start() {
        const DEADLINE: std::time::Duration = Duration::from_secs(30);
        let env = TestEnv::new();
        let bins = ensure_built();
        let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
        cfg.core_exe = bins.lil_core.clone();
        cfg.server_dirs = vec![bins.dir.clone()];
        cfg.spawn_env = env.child_env();
        // The cores this starts end by themselves.
        let db = env.env.suite_state_db();
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        std::fs::write(&db, vec![0xAB_u8; 4096]).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let lost = SpawnRequest {
            exe: std::env::var_os("ComSpec")
                .expect("%ComSpec% is set")
                .into(),
            args: ["/d", "/c", "exit 3"].map(Into::into).to_vec(),
            extra_env: Vec::new(),
            remove_env: Vec::new(),
        };

        for closed_early in [false, true] {
            let mut finder = Finder::new(&cfg);
            let core = lil_platform::process::spawn_detached(&lost).unwrap();
            let code = rt.block_on(async { timeout(DEADLINE, core.wait()).await });
            assert_eq!(code.expect("it ends").unwrap(), LOST_RACE);
            finder.spawned = Some(core);
            finder.launched = true;
            finder.started = Instant::now() - cfg.start_timeout;
            if closed_early {
                let closed = rt.block_on(finder.closed_early(None));
                assert!(matches!(closed, ClientError::Closed), "{closed:?}");
            }
            rt.block_on(finder.not_found()).expect("another core");
            let core = finder.spawned.take().expect("another core");
            let code = rt.block_on(async { timeout(DEADLINE, core.wait()).await });
            assert_eq!(code.expect("it ends").unwrap(), 5);
        }

        // Never past the hard cap; and the first launch has no more than the start's own time.
        let mut finder = Finder::new(&cfg);
        let (began, second) = (finder.started, Duration::from_secs(1));
        let late = began + cfg.start_hard_cap - second;
        assert_eq!(finder.launch_deadline(late), began + cfg.start_timeout);
        finder.launched = true;
        assert_eq!(finder.launch_deadline(late), late + second);
        assert_eq!(finder.launch_deadline(began), began + cfg.start_timeout);
    }

    /// A `HelloResult` for a client whose connection goes to a fake server.
    fn fake_hello() -> HelloResult {
        HelloResult {
            session_id: "s_0000000000000001".into(),
            instance_id: "c_0000000000000001".into(),
            protocol: "1.0".into(),
            build_id: "fake".into(),
            schema_hash: schema_hash(),
            capabilities: vec!["events.v1".into()],
            caller_kind: "cli".into(),
            workspace: None,
            core: lil_protocol::CoreInfo {
                pid: std::process::id(),
                channel: "test-fake".into(),
                pipe: "fake".into(),
            },
        }
    }

    /// A client connected to a fake server on a pipe of its own, named after `label`.
    async fn fake_pair(label: &str) -> (Client, NamedPipeServer) {
        fake_pair_sharing(label, fake_hello().capabilities).await
    }

    /// [`fake_pair`], the fake server sharing `capabilities`.
    pub(crate) async fn fake_pair_sharing(
        label: &str,
        capabilities: Vec<String>,
    ) -> (Client, NamedPipeServer) {
        let name = format!(r"\\.\pipe\lil-client-unit-{}-{label}", std::process::id());
        let server = lil_platform::pipe::create_instance(&name, true).expect("fake server");
        let pipe = open_client(&name).expect("open the fake server");
        server.connect().await.expect("accept");
        let client = Client {
            conn: Conn::start(pipe),
            hello: HelloResult {
                capabilities,
                ..fake_hello()
            },
            proof_warning: None,
        };
        (client, server)
    }

    /// A line from the core that is not the protocol ends the connection: the call waiting
    /// for its reply gets `Closed` instead of hanging.
    #[test] // spec: ARCH-025
    fn an_unreadable_line_closes_the_connection() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (client, server) = fake_pair("garbage").await;
            let fake = tokio::spawn(async move {
                let (read, mut write) = tokio::io::split(server);
                let mut lines = BufReader::new(read).lines();
                lines
                    .next_line()
                    .await
                    .unwrap()
                    .expect("the tools/list request");
                write.write_all(b"this is not JSON\n").await.unwrap();
                write.flush().await.unwrap();
                // The fake keeps its end open: only the client may end the connection.
                let _ = lines.next_line().await;
            });
            let result = tokio::time::timeout(Duration::from_secs(10), client.list_tools())
                .await
                .expect("the call hung after an unreadable line");
            assert!(matches!(result, Err(ClientError::Closed)), "{result:?}");
            drop(client);
            fake.await.expect("the fake server");
        });
    }

    /// Inspecting the server fails for another user's process (access denied): that server is
    /// untrusted and named by its PID, never a closed connection. Only a process that is gone
    /// is the connect race.
    #[test] // spec: ARCH-027
    fn inspect_failures_are_untrusted_unless_the_process_is_gone() {
        let denied = io::Error::from_raw_os_error(5);
        match unverifiable(4242, &denied) {
            Some(ClientError::Untrusted { pid, image, reason }) => {
                assert_eq!(pid, 4242);
                assert!(image.as_os_str().is_empty(), "{}", image.display());
                assert!(reason.contains("cannot be verified"), "{reason}");
                let text = ClientError::Untrusted { pid, image, reason }.to_string();
                assert!(text.contains("4242"), "{text}");
                assert!(!text.contains("lil core stop"), "{text}");
                assert!(!text.contains("by  ("), "{text}");
            }
            other => panic!("expected Untrusted, got {other:?}"),
        }
        let gone = io::Error::new(io::ErrorKind::NotFound, "process 4242 is not running");
        assert!(unverifiable(4242, &gone).is_none());
    }

    /// Two clients start at once on a damaged `state.db`, and this one connects to the
    /// *other* client's core, which then exits: it retries the find loop once, starts its own
    /// core and reports that core's start failure, not `Closed`.
    #[test] // spec: CORE-004
    fn early_close_of_another_clients_core_retries_into_the_start_failure() {
        const DEADLINE: std::time::Duration = Duration::from_secs(30);
        let env = TestEnv::new();
        let bins = ensure_built();
        let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
        cfg.core_exe = bins.lil_core.clone();
        cfg.server_dirs = vec![bins.dir.clone()];
        cfg.spawn_env = env.child_env();
        let db = env.env.suite_state_db();
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        std::fs::write(&db, vec![0xAB_u8; 4096]).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let mut met = 0;
        for round in 0..5 {
            // The other client's core, connected to the moment its pipe exists.
            let mut other = Finder::new(&cfg);
            rt.block_on(other.not_found())
                .expect("spawn the other core");
            let pipe = rt.block_on(async {
                let deadline = Instant::now() + DEADLINE;
                loop {
                    match open_client(&other.pipe_name) {
                        Ok(pipe) => return Some(pipe),
                        Err(ConnectError::NotFound | ConnectError::Busy) => {}
                        Err(ConnectError::Io(e)) => panic!("round {round}: {e}"),
                    }
                    if !other.spawned_alive() {
                        return None;
                    }
                    assert!(Instant::now() < deadline, "round {round}: no pipe, no exit");
                    tokio::task::yield_now().await;
                }
            });
            let Some(pipe) = pipe else { continue };
            met += 1;
            let mut finder = Finder::new(&cfg);
            let result = rt.block_on(async {
                tokio::time::timeout(DEADLINE, handshake_from(&cfg, &mut finder, pipe)).await
            });
            match result.expect("the handshake did not finish within the deadline") {
                Err(ClientError::StartFailed {
                    exit_code: Some(5),
                    kind: StartFailure::StateDamaged,
                    ..
                }) => {}
                Err(other) => panic!("round {round}: expected StartFailed(5), got {other:?}"),
                Ok(_) => panic!("round {round}: a damaged core said hello"),
            }
            let other_core = other.spawned.take().expect("the other core");
            rt.block_on(async { tokio::time::timeout(DEADLINE, other_core.wait()).await })
                .expect("the other core did not exit")
                .unwrap();
        }
        assert!(met > 0, "no round connected before the other core exited");
    }

    /// The core may queue a subscription's replayed events before its `lil/subscribe` reply
    /// (Task 11). A fake server sends them in that order, plus an event of a topic not
    /// subscribed: the stream gets every replayed and later event in order, nothing else, and
    /// ends when the server goes away.
    #[test] // spec: ARCH-032
    fn replayed_events_before_the_subscribe_reply_are_kept_in_order() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (client, server) = fake_pair("replay").await;

            let fake = tokio::spawn(async move {
                let (read, mut write) = tokio::io::split(server);
                let mut lines = BufReader::new(read).lines();
                let request: Value =
                    serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
                assert_eq!(request["method"], "lil/subscribe");
                // The stray cursor was dropped (ruling P21).
                assert_eq!(
                    request["params"],
                    json!({"topics": ["test:r"], "since_seq": {"test:r": 0}})
                );
                let event = |topic: &str, seq: u64| {
                    let params = json!({"topic": topic, "seq": seq, "kind": "event", "data": {"n": seq}});
                    format!("{}\n", lil_protocol::encode_notification(method::EVENT, &params))
                };
                let mut out = String::new();
                for seq in 1..=3 {
                    out.push_str(&event("test:r", seq));
                }
                out.push_str(&event("test:other", 1));
                out.push_str(&format!(
                    "{}\n",
                    json!({"jsonrpc": "2.0", "id": request["id"], "result": {"status": "ok", "topics": [{"topic": "test:r", "seq": 3}]}})
                ));
                out.push_str(&event("test:r", 4));
                write.write_all(out.as_bytes()).await.unwrap();
                write.flush().await.unwrap();
                // Dropping both halves closes the fake server's end.
            });

            let since = BTreeMap::from([("test:r".to_string(), 0), ("test:stray".to_string(), 9)]);
            let mut stream = client
                .subscribe(vec!["test:r".to_string()], since)
                .await
                .expect("lil/subscribe");
            fake.await.expect("the fake server");
            assert_eq!(stream.topics()[0].seq, 3);
            let mut seqs = Vec::new();
            while let Some(event) = tokio::time::timeout(Duration::from_secs(30), stream.next())
                .await
                .expect("the stream neither ended nor delivered")
            {
                assert_eq!(event.topic, "test:r");
                assert_eq!(event.data, json!({"n": event.seq}));
                seqs.push(event.seq);
            }
            assert_eq!(seqs, [1, 2, 3, 4]);
        });
    }

    #[test] // spec: ARCH-027
    fn folder_keys_ignore_case_prefix_and_trailing_separator() {
        assert_eq!(
            folder_key(Path::new(r"\\?\Z:\No Such\Bin\")),
            folder_key(Path::new(r"z:/no such/bin"))
        );
        assert_eq!(folder_key(Path::new(r"Z:\")), r"z:\");
        assert_ne!(
            folder_key(Path::new(r"Z:\no such\bin")),
            folder_key(Path::new(r"Z:\no such\other bin"))
        );
    }

    /// A server that holds the pipe and doesn't set the event, whatever it answers: an elevated
    /// client's `greet` and stop path call it untrusted, and it hears nothing but the proof.
    #[test] // spec: ARCH-027
    fn an_elevated_client_refuses_an_answer_without_the_event_set() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for answer in [
            json!({"result": {"status": "ok", "proved": true}}),
            json!({"error": {"code": rpc_code::METHOD_NOT_FOUND, "message": "method not found"}}),
            json!({"error": {"code": rpc_code::HANDSHAKE_REQUIRED, "message": "call core/hello"}}),
        ] {
            // A fake on `env`'s pipe that gives `answer` to everything, and says what it read.
            let exchange = |env: &TestEnv| {
                let server = lil_platform::pipe::create_instance(&env.env.pipe_name(), true);
                let answer = answer.clone();
                async move {
                    let server = server.expect("fake server");
                    server.connect().await.expect("accept");
                    let (read, mut write) = tokio::io::split(server);
                    let mut lines = BufReader::new(read).lines();
                    let mut got = Vec::new();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let request: Value = serde_json::from_str(&line).unwrap();
                        let mut reply = answer.clone();
                        reply["jsonrpc"] = json!("2.0");
                        reply["id"] = request["id"].clone();
                        let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
                        let _ = write.flush().await;
                        got.push(request["method"].clone());
                    }
                    got
                }
            };
            let not_proved = |result: Result<(), ClientError>| match result {
                Err(ClientError::Untrusted { reason, pid, .. }) => {
                    assert_eq!(reason, NOT_PROVED);
                    assert_eq!(pid, std::process::id());
                }
                other => panic!("{answer}: expected Untrusted, got {other:?}"),
            };
            rt.block_on(async {
                let env = TestEnv::new();
                let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
                cfg.start = StartPolicy::NoStart;
                cfg.proof_required = true;
                let (greeted, got) = tokio::join!(
                    async { Client::connect(&cfg).await.map(|_| ()) },
                    exchange(&env)
                );
                not_proved(greeted);
                assert_eq!(got, [method::PROVE], "{answer}");

                let env = TestEnv::new();
                let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
                cfg.proof_required = true;
                let (stopped, got) = tokio::join!(
                    async {
                        drain_and_wait(&cfg, Duration::from_secs(30))
                            .await
                            .map(|_| ())
                    },
                    exchange(&env)
                );
                not_proved(stopped);
                assert_eq!(got, [method::PROVE], "{answer}");
            });
        }
    }

    /// Owner decision 2026-12-18: a client that isn't elevated takes a failed proof (the event
    /// not set, whatever the server answered: a 1.3+ core's `proved`, or an older core's -32601
    /// or -32001) as a warning, which the client keeps, and carries on with the hello; so does
    /// the stop path.
    #[test] // spec: ARCH-027
    fn a_failed_proof_warns_and_the_client_carries_on_with_the_hello() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for answer in [
            json!({"result": {"status": "ok", "proved": true}}),
            json!({"error": {"code": rpc_code::METHOD_NOT_FOUND, "message": "method not found"}}),
            json!({"error": {"code": rpc_code::HANDSHAKE_REQUIRED, "message": "call core/hello"}}),
        ] {
            // A fake on `env`'s pipe that gives `answer` to the proof, without setting its
            // event, and `hello` to the hello; it says what it read.
            let exchange = |env: &TestEnv, hello: Value| {
                let server = lil_platform::pipe::create_instance(&env.env.pipe_name(), true);
                let answer = answer.clone();
                async move {
                    let server = server.expect("fake server");
                    server.connect().await.expect("accept");
                    let (read, mut write) = tokio::io::split(server);
                    let mut lines = BufReader::new(read).lines();
                    let mut got = Vec::new();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let request: Value = serde_json::from_str(&line).unwrap();
                        let mut reply = if request["method"] == method::PROVE {
                            answer.clone()
                        } else {
                            json!({"result": hello})
                        };
                        reply["jsonrpc"] = json!("2.0");
                        reply["id"] = request["id"].clone();
                        let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
                        let _ = write.flush().await;
                        got.push(request["method"].clone());
                    }
                    got
                }
            };
            rt.block_on(async {
                let env = TestEnv::new();
                let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
                cfg.start = StartPolicy::NoStart;
                cfg.proof_required = false;
                // The client is dropped once it is read, so the fake's loop ends.
                let greeted = async {
                    Client::connect(&cfg)
                        .await
                        .map(|client| client.proof_warning().map(str::to_string))
                };
                let hello = json!(Outcome::Ok(fake_hello()));
                let (warning, got) = tokio::join!(greeted, exchange(&env, hello));
                let warning = warning.expect("the client carried on").expect("a warning");
                assert!(
                    warning.contains(&std::process::id().to_string()),
                    "{warning}"
                );
                assert_eq!(got, [method::PROVE, method::HELLO], "{answer}");

                let env = TestEnv::new();
                let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
                cfg.proof_required = false;
                let draining = lil_protocol::ErrorBody::new(
                    &CORE_DRAINING,
                    "The core is shutting down.",
                    "t_0000000000000001",
                );
                let hello = json!(Outcome::<HelloResult>::Error { error: draining });
                let (stopped, got) = tokio::join!(
                    drain_and_wait(&cfg, Duration::from_secs(30)),
                    exchange(&env, hello)
                );
                assert_eq!(
                    stopped.expect("the stop"),
                    DrainOutcome::Stopped,
                    "{answer}"
                );
                assert_eq!(got, [method::PROVE, method::HELLO], "{answer}");
            });
        }
    }

    /// The core this client started has to prove itself like any other: `greet`, on an
    /// elevated client's own core, sends the proof, and without the event set says nothing more.
    #[test] // spec: ARCH-027
    fn a_clients_own_core_is_asked_for_the_proof_too() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let env = TestEnv::new();
            let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
            cfg.proof_required = true;
            let name = env.env.pipe_name();
            let server = lil_platform::pipe::create_instance(&name, true).expect("fake server");
            let pipe = open_client(&name).expect("open the fake server");
            // This process serves the pipe, so it is the core the finder started.
            let mut finder = Finder::new(&cfg);
            finder.spawned = Some(lil_platform::process::open(std::process::id()).unwrap());
            assert!(finder.spawned_pid(server_pid(&pipe).unwrap()));
            let fake = async {
                server.connect().await.expect("accept");
                let (read, mut write) = tokio::io::split(server);
                let mut lines = BufReader::new(read).lines();
                let mut got = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let proved = json!({"status": "ok", "proved": true});
                    let reply = json!({"jsonrpc": "2.0", "id": request["id"], "result": proved});
                    let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
                    let _ = write.flush().await;
                    got.push(request["method"].clone());
                }
                got
            };
            let (greeted, got) = tokio::join!(
                async { greet(&cfg, &mut finder, pipe).await.map(|_| ()) },
                fake
            );
            assert_eq!(got, [method::PROVE]);
            assert!(
                matches!(greeted, Err(ClientError::Untrusted { .. })),
                "{greeted:?}"
            );
        });
    }

    /// A server that never answers the proof gets the path's deadline and nothing more.
    #[test] // spec: ARCH-027
    fn a_server_silent_to_the_proof_times_out_and_hears_nothing_more() {
        use tokio::io::{AsyncBufReadExt as _, BufReader};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let env = TestEnv::new();
            let mut cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
            cfg.start = StartPolicy::NoStart;
            cfg.start_timeout = Duration::from_millis(200);
            let server = lil_platform::pipe::create_instance(&env.env.pipe_name(), true)
                .expect("fake server");
            let fake = async {
                server.connect().await.expect("accept");
                let mut lines = BufReader::new(server).lines();
                let mut got = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let request: Value = serde_json::from_str(&line).unwrap();
                    got.push(request["method"].clone());
                }
                got
            };
            let (greeted, got) =
                tokio::join!(async { Client::connect(&cfg).await.map(|_| ()) }, fake);
            assert!(matches!(greeted, Err(ClientError::Timeout)), "{greeted:?}");
            assert_eq!(got, [method::PROVE]);
        });
    }

    /// A second `lil core stop` while the core drains: the core refuses its hello with
    /// `core.draining` (Appendix G "Connections"), and that is a core already stopping, so
    /// this waits for its pipe to go instead of failing.
    #[test] // spec: ARCH-023, ARCH-021
    fn drain_and_wait_takes_a_draining_core_as_stopping() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        let env = TestEnv::new();
        let cfg = ClientConfig::for_env(env.env.clone(), CallerKind::Cli).unwrap();
        let server = |first| lil_platform::pipe::create_instance(&env.env.pipe_name(), first);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let server = server(true).expect("fake server");
            let fake = async {
                server.connect().await.expect("accept");
                let (read, mut write) = tokio::io::split(server);
                let mut lines = BufReader::new(read).lines();
                let line = lines.next_line().await.unwrap().expect("a proof");
                let prove: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(prove["method"], method::PROVE, "{prove}");
                let name = prove["params"]["name"].as_str().unwrap();
                lil_platform::pipe::set_proof_event(name).unwrap();
                let proved = json!({"status": "ok", "proved": true});
                let reply = json!({"jsonrpc": "2.0", "id": prove["id"], "result": proved});
                write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .unwrap();
                let line = lines.next_line().await.unwrap().expect("a hello");
                let hello: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(hello["method"], method::HELLO, "{hello}");
                let refusal = lil_protocol::ErrorBody::new(
                    &CORE_DRAINING,
                    "The core is shutting down.",
                    "t_0000000000000001",
                );
                let outcome = Outcome::<HelloResult>::Error { error: refusal };
                let reply = json!({"jsonrpc": "2.0", "id": hello["id"], "result": outcome});
                write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .unwrap();
                write.flush().await.unwrap();
                // Nothing more is asked of it; the core then goes, and its pipe with it.
                let rest = lines.next_line().await.unwrap();
                assert!(rest.is_none(), "{rest:?}");
            };
            let (drained, ()) = tokio::join!(drain_and_wait(&cfg, Duration::from_secs(30)), fake);
            assert_eq!(drained.expect("drain_and_wait"), DrainOutcome::Stopped);
        });
    }
}
