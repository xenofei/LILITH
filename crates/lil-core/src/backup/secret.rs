//! The backup password and the core's guard on it (OPS-050; Appendix L "The password").
//!
//! - [`Secret`]: a password or key, zeroed on drop, never shown by `Debug`. [`new_password`]
//!   makes the repository password: 32 random bytes as RFC 4648 base32 in upper case without
//!   padding, 52 characters ([`Secret::grouped`] gives the recovery sheet's 13 groups of 4).
//! - [`Store`]: the secrets by name, `backup/<destination id>` ([`entry`]) under the channel's
//!   credential prefix ([`Credentials`]): Windows Credential Manager ([`CredentialManager`]),
//!   or in memory ([`MemoryStore`]), which every test channel's core uses so no test reaches
//!   Credential Manager (OPS-090; [`store_for`]).
//! - [`SecretEnv`]: secrets that reach one restic only as variables of its environment (the
//!   off-site part's access keys); never an argument.
//! - [`Operations`]: the operations of the core that run restic for a destination, the restic
//!   processes each started (process id and creation time), and the answer to the core method
//!   `backup/password` ([`Operations::answer`]). restic reads the password only through
//!   `--password-command "<lil.exe>" backup password-command <destination id>`; the core
//!   answers only while an operation that runs restic for that destination is open and the
//!   asking process's parent is a restic the core started for it, matched by process id and
//!   creation time, so a reused process id doesn't match. Anything else is refused with
//!   [`NOT_ALLOWED`]. While an add or a reconnect is open the answer is the password it holds in
//!   memory; otherwise it is the destination's entry.
//!
//! The guard keeps the password out of `lil`'s output and out of an agent's reach through
//! `lil`; it is no defence against a program already running as you, which can read your
//! Credential Manager entries itself (Appendix L).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use lil_platform::Env;
use lil_platform::credentials::{
    Credential, CredentialError, CredentialStore, MemoryCredentialStore, WindowsCredentialStore,
};
use lil_platform::env::Channel;
use lil_platform::process::ProcessInspector;
use zeroize::{Zeroize as _, Zeroizing};

/// The refusal's words, for every `backup/password` call the guard doesn't answer (Appendix L).
pub const NOT_ALLOWED: &str = "Only the backup tool, started by LILITH for a backup in progress, can read the backup password.";

/// The refusal's words for `backup/reconnectable` and `backup/reconnect` from any caller but
/// `lil backup reconnect` in a terminal (Appendix L "`lil backup`").
pub const RECONNECT_NEEDS_TERMINAL: &str =
    "lil backup reconnect asks for your recovery sheet's password, so it needs a terminal.";

/// The random bytes in a repository password.
pub const PASSWORD_BYTES: usize = 32;
/// The characters of a repository password: `PASSWORD_BYTES` in base32 without padding.
pub const PASSWORD_CHARS: usize = 52;

/// The user name of a backup password's Credential Manager entry (not secret).
const ENTRY_USER: &str = "restic";

/// A password or key. Zeroed when dropped; `Debug` shows `<redacted>`, and there is no
/// `Display`, so it can't reach a log line by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(value: String) -> Secret {
        Secret(Zeroizing::new(value))
    }

    /// The value, for the one place it goes (restic's environment, the `backup/password`
    /// answer, Credential Manager).
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The value in groups of 4 separated by spaces: the recovery sheet's form (Appendix L).
    pub fn grouped(&self) -> Zeroizing<String> {
        // Room for every separator up front, so the buffer never moves and leaves a copy.
        let mut out = Zeroizing::new(String::with_capacity(self.0.len() + self.0.len() / 4));
        for (i, c) in self.0.chars().enumerate() {
            if i > 0 && i % 4 == 0 {
                out.push(' ');
            }
            out.push(c);
        }
        out
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// A new repository password (Appendix L): [`PASSWORD_BYTES`] bytes from the operating
/// system's generator, as RFC 4648 base32 in upper case without padding.
///
/// # Panics
/// When the generator fails: no password may be made without it.
pub fn new_password() -> Secret {
    let mut bytes = Zeroizing::new([0u8; PASSWORD_BYTES]);
    lil_platform::ids::random_bytes(&mut *bytes)
        .expect("the operating system random generator failed");
    Secret(base32(&*bytes))
}

/// The password a person typed from the recovery sheet, as restic gets it: without its spaces
/// (or any other white space), in upper case (Appendix L "The recovery sheet").
pub fn from_sheet(typed: &str) -> Secret {
    let mut out = Zeroizing::new(String::with_capacity(typed.len()));
    for c in typed.chars().filter(|c| !c.is_whitespace()) {
        for u in c.to_uppercase() {
            out.push(u);
        }
    }
    Secret(out)
}

/// Whether `password` has a recovery sheet's shape: [`PASSWORD_CHARS`] characters of the base32
/// alphabet, as [`from_sheet`] gives them back. Anything else is never a LILITH password.
pub fn sheet_shaped(password: &Secret) -> bool {
    let p = password.expose();
    p.len() == PASSWORD_CHARS
        && p.bytes()
            .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b))
}

/// RFC 4648 base32, upper case, without padding.
fn base32(bytes: &[u8]) -> Zeroizing<String> {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(5) * 8));
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((buffer << (5 - bits)) & 31) as usize]));
    }
    buffer.zeroize();
    out
}

/// Whether `id` is a destination id: `dst_` and 8 lowercase hex characters (Appendix L).
pub fn is_destination_id(id: &str) -> bool {
    id.strip_prefix("dst_").is_some_and(|hex| {
        hex.len() == 8
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The name of a destination's repository password in a [`Store`]: `backup/<destination id>`
/// (under the channel's credential prefix, `LILITH/backup/dst_…` on the stable channel).
pub fn entry(destination: &str) -> String {
    format!("backup/{destination}")
}

/// Why a [`Store`] call failed. Never holds a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(pub String);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

impl From<CredentialError> for StoreError {
    fn from(e: CredentialError) -> StoreError {
        StoreError(e.to_string())
    }
}

/// The secrets by name (names relative to the channel's credential prefix, such as
/// [`entry`]'s).
pub trait Store: Send + Sync + fmt::Debug {
    /// `Ok(None)` when there is no such secret.
    fn get(&self, name: &str) -> Result<Option<Secret>, StoreError>;
    /// Creates or replaces it.
    fn set(&self, name: &str, value: &Secret) -> Result<(), StoreError>;
    /// Removes it; `Ok(false)` when there was none.
    fn remove(&self, name: &str) -> Result<bool, StoreError>;
}

/// A [`Store`] over `lil-platform`'s generic credentials, every name under `prefix`
/// ([`Env::credential_prefix`]). The target checks are `lil-platform`'s
/// ([`lil_platform::credentials::check_target`]).
#[derive(Debug)]
pub struct Credentials<S> {
    prefix: String,
    store: S,
}

/// Windows Credential Manager.
pub type CredentialManager = Credentials<WindowsCredentialStore>;
/// In memory, with the same target checks: test channels and tests.
pub type MemoryStore = Credentials<MemoryCredentialStore>;

impl<S> Credentials<S> {
    pub fn new(prefix: impl Into<String>, store: S) -> Credentials<S> {
        Credentials {
            prefix: prefix.into(),
            store,
        }
    }

    fn target(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }
}

impl MemoryStore {
    /// An empty store under `env`'s credential prefix.
    pub fn for_env(env: &Env) -> MemoryStore {
        Credentials::new(env.credential_prefix(), MemoryCredentialStore::new())
    }
}

impl<S: CredentialStore + Send + Sync + fmt::Debug> Store for Credentials<S> {
    fn get(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        Ok(self
            .store
            .get(&self.target(name))?
            .map(|c| Secret(c.secret)))
    }

    fn set(&self, name: &str, value: &Secret) -> Result<(), StoreError> {
        let credential = Credential {
            username: ENTRY_USER.to_string(),
            secret: value.0.clone(),
            comment: None,
        };
        Ok(self.store.set(&self.target(name), &credential)?)
    }

    fn remove(&self, name: &str) -> Result<bool, StoreError> {
        Ok(self.store.delete(&self.target(name))?)
    }
}

/// The core's secret store for `env`: in memory on a test channel, so a test core never reaches
/// Credential Manager (OPS-090), else Credential Manager under the channel's prefix.
pub fn store_for(env: &Env) -> Arc<dyn Store> {
    match env.channel() {
        Channel::Test(_) => Arc::new(MemoryStore::for_env(env)),
        _ => Arc::new(Credentials::new(
            env.credential_prefix(),
            WindowsCredentialStore,
        )),
    }
}

/// Secrets that reach one restic only as variables of its own environment (the off-site part's
/// access keys, Appendix L): never an argument, never this process's environment. `Debug` shows
/// the names only.
#[derive(Clone, Default)]
pub struct SecretEnv {
    vars: Vec<(String, Secret)>,
}

impl SecretEnv {
    /// No variables.
    pub fn none() -> SecretEnv {
        SecretEnv::default()
    }

    /// Adds the variable `name`.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: Secret) -> SecretEnv {
        self.vars.push((name.into(), value));
        self
    }

    /// The variables' names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.vars.iter().map(|(n, _)| n.as_str())
    }

    pub(crate) fn vars(&self) -> &[(String, Secret)] {
        &self.vars
    }
}

impl fmt::Debug for SecretEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretEnv")
            .field("names", &self.names().collect::<Vec<_>>())
            .finish()
    }
}

/// A restic process the core started: its process id and creation time (100 ns ticks since
/// 1601, as `ProcessInspector::started` reads it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    pub pid: u32,
    pub created: u64,
}

/// Why the guard didn't answer `backup/password`. Never holds a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// `caller.not_allowed` with [`NOT_ALLOWED`]; the text says why, for the core's log only.
    NotAllowed(&'static str),
    /// The caller is the right restic, but this PC holds no password for the destination.
    NoPassword,
    /// The store failed.
    Store(StoreError),
}

/// One open operation.
struct Open {
    destination: String,
    /// The password an add or a reconnect holds in memory, answered instead of the entry.
    password: Option<Secret>,
    /// The restic processes this operation started and that still run.
    restics: Vec<Started>,
}

#[derive(Default)]
struct Inner {
    next: u64,
    open: HashMap<u64, Open>,
    /// Tests only: every restic recorded, by destination, kept after it ends.
    #[cfg(test)]
    history: Vec<(String, Started)>,
}

/// The core's operations that run restic, by destination, and the guard on `backup/password`
/// (module docs). One per core.
#[derive(Default)]
pub struct Operations {
    inner: Mutex<Inner>,
}

impl fmt::Debug for Operations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Operations")
            .field("open", &self.lock().open.len())
            .finish()
    }
}

impl Operations {
    pub fn new() -> Arc<Operations> {
        Arc::new(Operations::default())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Every update is one map call, so a poisoned lock still holds a consistent map.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Opens an operation that runs restic for `destination` (a run, an add, a list, a
    /// restore, a reconnect or a doctor check). `password` is the one an add or a reconnect
    /// holds in memory; `None` answers with the destination's entry. It stays open until the
    /// returned [`Operation`] is dropped.
    pub fn open(self: &Arc<Self>, destination: &str, password: Option<Secret>) -> Operation {
        let mut inner = self.lock();
        inner.next += 1;
        let id = inner.next;
        inner.open.insert(
            id,
            Open {
                destination: destination.to_string(),
                password,
                restics: Vec::new(),
            },
        );
        Operation {
            ops: self.clone(),
            id,
        }
    }

    /// Whether an operation is open for `destination` now.
    pub fn is_open(&self, destination: &str) -> bool {
        self.lock()
            .open
            .values()
            .any(|o| o.destination == destination)
    }

    fn started(&self, id: u64, started: Started) {
        let mut inner = self.lock();
        if let Some(open) = inner.open.get_mut(&id) {
            open.restics.push(started);
            #[cfg(test)]
            {
                let destination = open.destination.clone();
                inner.history.push((destination, started));
            }
        }
    }

    fn ended(&self, id: u64, pid: u32) {
        if let Some(open) = self.lock().open.get_mut(&id) {
            open.restics.retain(|s| s.pid != pid);
        }
    }

    /// The restics recorded now for the operations open for `destination` (tests).
    #[cfg(test)]
    pub(crate) fn restics_of(&self, destination: &str) -> Vec<Started> {
        self.lock()
            .open
            .values()
            .filter(|o| o.destination == destination)
            .flat_map(|o| o.restics.iter().copied())
            .collect()
    }

    /// Every restic recorded for `destination`, ended ones too (tests).
    #[cfg(test)]
    pub(crate) fn history_of(&self, destination: &str) -> Vec<Started> {
        self.lock()
            .history
            .iter()
            .filter(|(d, _)| d == destination)
            .map(|(_, s)| *s)
            .collect()
    }

    /// The answer to `backup/password {destination}` from the pipe client `client_pid`
    /// (module docs), its process facts read through `inspector`: the password, or why not.
    pub fn answer(
        &self,
        destination: &str,
        client_pid: u32,
        inspector: &dyn ProcessInspector,
        store: &dyn Store,
    ) -> Result<Secret, Refusal> {
        // The restics of the operations open for the destination, read under the lock; the
        // process facts are read without it.
        let restics: Vec<(u64, Started)> = {
            let inner = self.lock();
            inner
                .open
                .iter()
                .filter(|(_, o)| o.destination == destination)
                .flat_map(|(id, o)| o.restics.iter().map(move |s| (*id, *s)))
                .collect()
        };
        if restics.is_empty() {
            return Err(Refusal::NotAllowed(
                "no operation that runs restic for this destination is open",
            ));
        }
        if client_pid == 0 {
            return Err(Refusal::NotAllowed("the client's process is unknown"));
        }
        let Ok(client) = inspector.inspect(client_pid) else {
            return Err(Refusal::NotAllowed("the client's process can't be read"));
        };
        let Some(parent) = client.parent_pid else {
            return Err(Refusal::NotAllowed("the client has no parent process"));
        };
        let Some((id, restic)) = restics.into_iter().find(|(_, s)| s.pid == parent) else {
            return Err(Refusal::NotAllowed(
                "the client's parent isn't a restic LILITH started for this destination",
            ));
        };
        match inspector.started(parent) {
            Ok(created) if created == restic.created => {}
            Ok(_) => {
                return Err(Refusal::NotAllowed(
                    "the client's parent has a restic's process id but another creation time",
                ));
            }
            Err(_) => return Err(Refusal::NotAllowed("the client's parent can't be read")),
        }
        // A process whose own parent exited before that restic took its id started earlier
        // than the restic did.
        match inspector.started(client_pid) {
            Ok(created) if created >= restic.created => {}
            Ok(_) => {
                return Err(Refusal::NotAllowed(
                    "the client started before the restic that has its parent's process id",
                ));
            }
            Err(_) => return Err(Refusal::NotAllowed("the client's process can't be read")),
        }
        let held = {
            let inner = self.lock();
            match inner.open.get(&id) {
                Some(open) => open.password.clone(),
                None => return Err(Refusal::NotAllowed("the operation has ended")),
            }
        };
        if let Some(password) = held {
            return Ok(password);
        }
        match store.get(&entry(destination)) {
            Ok(Some(password)) => Ok(password),
            Ok(None) => Err(Refusal::NoPassword),
            Err(e) => Err(Refusal::Store(e)),
        }
    }
}

/// An open operation (see [`Operations::open`]); dropping it closes it.
#[derive(Debug)]
pub struct Operation {
    ops: Arc<Operations>,
    id: u64,
}

impl Operation {
    /// What a restic runner uses to record the processes it starts for this operation.
    pub fn recorder(&self) -> Recorder {
        Recorder {
            ops: self.ops.clone(),
            id: self.id,
        }
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        self.ops.lock().open.remove(&self.id);
    }
}

/// Records the restic processes started for one [`Operation`]; once the operation has closed,
/// recording does nothing.
#[derive(Debug, Clone)]
pub struct Recorder {
    ops: Arc<Operations>,
    id: u64,
}

impl Recorder {
    /// A restic of the operation started.
    pub fn started(&self, started: Started) {
        self.ops.started(self.id, started);
    }

    /// The restic `pid` of the operation ended.
    pub fn ended(&self, pid: u32) {
        self.ops.ended(self.id, pid);
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use lil_platform::process::ProcessInfo;
    use lil_testkit::TestEnv;

    use super::*;

    const DST: &str = "dst_0123abcd";

    /// Process facts by pid: `(parent, created)`.
    #[derive(Debug, Default)]
    struct FakeProcs(HashMap<u32, (Option<u32>, u64)>);

    impl FakeProcs {
        fn with(mut self, pid: u32, parent: Option<u32>, created: u64) -> FakeProcs {
            self.0.insert(pid, (parent, created));
            self
        }
    }

    impl ProcessInspector for FakeProcs {
        fn inspect(&self, pid: u32) -> io::Result<ProcessInfo> {
            let (parent_pid, _) = self.0.get(&pid).ok_or(io::ErrorKind::NotFound)?;
            Ok(ProcessInfo {
                pid,
                image: PathBuf::from(r"C:\x\lil.exe"),
                user_sid: "S-1".into(),
                parent_pid: *parent_pid,
            })
        }

        fn started(&self, pid: u32) -> io::Result<u64> {
            Ok(self.0.get(&pid).ok_or(io::ErrorKind::NotFound)?.1)
        }
    }

    fn store_with(env: &TestEnv, password: &str) -> MemoryStore {
        let store = MemoryStore::for_env(&env.env);
        store
            .set(&entry(DST), &Secret::new(password.into()))
            .unwrap();
        store
    }

    #[test] // spec: OPS-050
    fn a_typed_sheet_password_loses_its_spaces_and_case() {
        let made = new_password();
        let typed = made.grouped().to_lowercase();
        assert_eq!(from_sheet(&typed), made);
        assert_eq!(from_sheet(&format!(" {}\r\n", made.expose())), made);
        assert!(sheet_shaped(&from_sheet(&typed)));
        for wrong in ["", "   ", "abcd efgh", &made.expose()[1..]] {
            assert!(!sheet_shaped(&from_sheet(wrong)), "{wrong:?}");
        }
        let with_one = format!("{}1", &made.expose()[1..]);
        assert!(!sheet_shaped(&from_sheet(&with_one)));
    }

    #[test] // spec: OPS-050
    fn base32_follows_rfc_4648() {
        for (input, expected) in [
            ("", ""),
            ("f", "MY"),
            ("fo", "MZXQ"),
            ("foo", "MZXW6"),
            ("foob", "MZXW6YQ"),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(input.as_bytes()).as_str(), expected, "{input:?}");
        }
    }

    #[test] // spec: OPS-050
    fn a_new_password_is_52_base32_characters_in_13_groups_of_4() {
        let a = new_password();
        let b = new_password();
        assert_ne!(a, b, "two passwords from the generator differ");
        for p in [&a, &b] {
            assert_eq!(p.expose().len(), PASSWORD_CHARS);
            assert!(
                p.expose()
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || (b'2'..=b'7').contains(&c))
            );
            let grouped = p.grouped();
            let groups: Vec<&str> = grouped.split(' ').collect();
            assert_eq!(groups.len(), 13);
            assert!(groups.iter().all(|g| g.len() == 4));
            assert_eq!(groups.concat(), p.expose());
        }
    }

    #[test] // spec: OPS-050
    fn debug_never_shows_a_secret() {
        let secret = Secret::new("SECRETSECRET".into());
        let env = SecretEnv::none().with("B2_ACCOUNT_KEY", secret.clone());
        let shown = format!("{secret:?} {env:?}");
        assert!(!shown.contains("SECRETSECRET"), "{shown}");
        assert!(shown.contains("B2_ACCOUNT_KEY"), "{shown}");
    }

    #[test] // spec: OPS-050
    fn destination_ids_and_entry_names() {
        assert!(is_destination_id(DST));
        for bad in [
            "dst_0123ABCD",
            "dst_0123abc",
            "dst_0123abcde",
            "dsx_0123abcd",
            "dst_0123abcg",
            "",
        ] {
            assert!(!is_destination_id(bad), "{bad:?}");
        }
        assert_eq!(entry(DST), "backup/dst_0123abcd");
    }

    /// The store sets, gets and removes `<prefix>backup/<id>`, and a test channel's core
    /// gets a store in memory (OPS-090).
    #[test] // spec: OPS-050, OPS-090
    fn the_store_keeps_entries_under_the_channels_prefix() {
        let env = TestEnv::new();
        let store = MemoryStore::for_env(&env.env);
        assert_eq!(store.get(&entry(DST)).unwrap(), None);
        store.set(&entry(DST), &Secret::new("P".into())).unwrap();
        assert_eq!(store.get(&entry(DST)).unwrap().unwrap().expose(), "P");
        assert_eq!(store.remove(&entry(DST)), Ok(true));
        assert_eq!(store.remove(&entry(DST)), Ok(false));
        assert_eq!(store.get(&entry(DST)).unwrap(), None);
        // The target is `LILITH-test-<id>/backup/dst_…`.
        assert!(
            store
                .target(&entry(DST))
                .starts_with(&env.env.credential_prefix())
        );
        assert!(format!("{:?}", store_for(&env.env)).contains("MemoryCredentialStore"));
    }

    #[test] // spec: OPS-050
    fn the_restic_the_core_started_for_the_operation_gets_the_password() {
        let env = TestEnv::new();
        let store = store_with(&env, "STORED");
        let ops = Operations::new();
        let op = ops.open(DST, None);
        op.recorder().started(Started {
            pid: 100,
            created: 1_000,
        });
        let procs = FakeProcs::default()
            .with(100, Some(1), 1_000)
            .with(200, Some(100), 1_500);
        assert_eq!(
            ops.answer(DST, 200, &procs, &store).unwrap().expose(),
            "STORED"
        );
        // An add or a reconnect answers with the password it holds.
        let held = ops.open(DST, Some(Secret::new("HELD".into())));
        held.recorder().started(Started {
            pid: 300,
            created: 3_000,
        });
        let procs = procs.with(300, Some(1), 3_000).with(400, Some(300), 3_001);
        assert_eq!(
            ops.answer(DST, 400, &procs, &store).unwrap().expose(),
            "HELD"
        );
        // No entry and nothing held: the right restic, but no password on this PC.
        let empty = MemoryStore::for_env(&env.env);
        assert_eq!(
            ops.answer(DST, 200, &procs, &empty).unwrap_err(),
            Refusal::NoPassword
        );
    }

    /// Refusal 1: no operation that runs restic for the destination is open (none at all, one
    /// for another destination, one that has ended, one whose restic has exited).
    #[test] // spec: OPS-050
    fn no_open_operation_is_refused() {
        let env = TestEnv::new();
        let store = store_with(&env, "STORED");
        let ops = Operations::new();
        let procs = FakeProcs::default()
            .with(100, Some(1), 1_000)
            .with(200, Some(100), 1_500);
        let refused = |ops: &Operations| {
            matches!(
                ops.answer(DST, 200, &procs, &store),
                Err(Refusal::NotAllowed(_))
            )
        };
        assert!(refused(&ops), "nothing is open");
        let other = ops.open("dst_99999999", None);
        other.recorder().started(Started {
            pid: 100,
            created: 1_000,
        });
        assert!(refused(&ops), "an operation for another destination");
        drop(other);
        let op = ops.open(DST, None);
        let recorder = op.recorder();
        recorder.started(Started {
            pid: 100,
            created: 1_000,
        });
        assert!(!refused(&ops), "the control case is answered");
        recorder.ended(100);
        assert!(refused(&ops), "its restic has exited");
        recorder.started(Started {
            pid: 100,
            created: 1_000,
        });
        drop(op);
        assert!(refused(&ops), "the operation has ended");
        // A recorder of an ended operation records nothing.
        recorder.started(Started {
            pid: 100,
            created: 1_000,
        });
        assert!(refused(&ops));
    }

    /// Refusal 2: the client's parent isn't a restic the core started for that operation: a
    /// shell or an agent's script running the command, or a restic of another operation.
    #[test] // spec: OPS-050
    fn a_parent_that_isnt_the_cores_restic_is_refused() {
        let env = TestEnv::new();
        let store = store_with(&env, "STORED");
        let ops = Operations::new();
        let op = ops.open(DST, None);
        op.recorder().started(Started {
            pid: 100,
            created: 1_000,
        });
        let other = ops.open("dst_99999999", None);
        other.recorder().started(Started {
            pid: 500,
            created: 5_000,
        });
        let procs = FakeProcs::default()
            .with(100, Some(1), 1_000)
            .with(500, Some(1), 5_000)
            // A shell that the restic didn't start runs the command.
            .with(77, Some(1), 1_200)
            .with(200, Some(77), 1_500)
            // The other destination's restic runs it.
            .with(600, Some(500), 5_001)
            // The restic itself asks (its parent is the core).
            .with(1, None, 10)
            // A process with no parent.
            .with(700, None, 1_500);
        for client in [200, 600, 100, 700, 999, 0] {
            assert!(
                matches!(
                    ops.answer(DST, client, &procs, &store),
                    Err(Refusal::NotAllowed(_))
                ),
                "client {client}"
            );
        }
    }

    /// Refusal 3: a reused process id: the parent's id is a restic's, but the process that has
    /// it now was created at another time (that restic exited and another process took its
    /// id), or the client is older than that restic (its own parent exited and the restic
    /// later got its id).
    #[test] // spec: OPS-050
    fn a_reused_process_id_is_caught_by_its_creation_time() {
        let env = TestEnv::new();
        let store = store_with(&env, "STORED");
        let ops = Operations::new();
        let op = ops.open(DST, None);
        op.recorder().started(Started {
            pid: 100,
            created: 1_000,
        });
        let reused = FakeProcs::default()
            .with(100, Some(1), 9_000)
            .with(200, Some(100), 9_500);
        assert!(matches!(
            ops.answer(DST, 200, &reused, &store),
            Err(Refusal::NotAllowed(_))
        ));
        let older_client = FakeProcs::default()
            .with(100, Some(1), 1_000)
            .with(200, Some(100), 900);
        assert!(matches!(
            ops.answer(DST, 200, &older_client, &store),
            Err(Refusal::NotAllowed(_))
        ));
        let gone_parent = FakeProcs::default().with(200, Some(100), 1_500);
        assert!(matches!(
            ops.answer(DST, 200, &gone_parent, &store),
            Err(Refusal::NotAllowed(_))
        ));
    }
}
