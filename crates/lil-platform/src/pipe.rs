//! User-only named pipe instances and pipe peers (ARCH-024, ARCH-026, ARCH-027, ARCH-045).
//!
//! Every instance carries the security descriptor [`pipe_sddl`] for the current user's real
//! SID (never the fixed test SID that test channels put in the pipe *name*), so only that user
//! and SYSTEM can open it, and, from a process at Medium or above, only a process at Medium or
//! above (the label has no write, read or execute up; a process below Medium makes its pipes
//! without it, see [`create_instance`]). Remote clients are rejected. The core's first instance
//! uses `FILE_FLAG_FIRST_PIPE_INSTANCE` as its singleton check.

use std::ffi::c_void;
use std::fmt;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GetLastError,
    HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES,
};
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE};
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
    WaitForSingleObject,
};
use windows::core::{HSTRING, PWSTR};

use crate::process::{current_user_sid, io_error, own_integrity_rid};

/// `D:P(A;;GA;;;<user_sid>)(A;;GA;;;SY)S:(ML;;NWNRNX;;;ME)`: a protected DACL granting all access
/// to the user and to SYSTEM, and to nobody else (ARCH-026), and an explicit Medium label with no
/// write up, no read up and no execute up, so a same-user process below Medium can't open the pipe
/// with any access. The implicit label only has no write up: a Low process could still open with
/// read, execute or no access, and connect.
pub fn pipe_sddl(user_sid: &str) -> String {
    sddl(user_sid, true)
}

/// [`pipe_sddl`] for a pipe a process at the level `own_integrity` makes. A process below Medium
/// can't label an object above its own level, so it makes the pipe without the label, and the
/// kernel gives it the process's own level. What holds such a pipe is vetted by the client, as
/// before: by the pipe server's token on the apps' path, and by the proof event on the core's
/// (ARCH-027).
fn instance_sddl(user_sid: &str, own_integrity: u32) -> String {
    sddl(user_sid, own_integrity >= MEDIUM_RID)
}

/// The pipe's descriptor for `user_sid`, with the Medium label if `labelled`.
fn sddl(user_sid: &str, labelled: bool) -> String {
    let label = if labelled { "S:(ML;;NWNRNX;;;ME)" } else { "" };
    format!("D:P(A;;GA;;;{user_sid})(A;;GA;;;SY){label}")
}

/// Why [`create_instance`] failed.
#[derive(Debug)]
pub enum CreateError {
    /// A first instance was asked for, but the pipe already exists (another core owns it).
    AlreadyOwned,
    Io(io::Error),
}

impl fmt::Display for CreateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CreateError::AlreadyOwned => f.write_str("the pipe is already owned by another server"),
            CreateError::Io(e) => write!(f, "the pipe instance could not be created: {e}"),
        }
    }
}

impl std::error::Error for CreateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CreateError::AlreadyOwned => None,
            CreateError::Io(e) => Some(e),
        }
    }
}

/// A security descriptor allocated by `ConvertStringSecurityDescriptorToSecurityDescriptorW`,
/// freed on drop.
struct LocalDescriptor(PSECURITY_DESCRIPTOR);

impl LocalDescriptor {
    fn from_sddl(sddl: &str) -> io::Result<LocalDescriptor> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the SDDL string is NUL-terminated (`HSTRING`) and `sd` is a valid out-pointer.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(|e| io_error(&e))?;
        Ok(LocalDescriptor(sd))
    }
}

impl Drop for LocalDescriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated with `LocalAlloc` by Windows and is freed once.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// Creates one server instance of the pipe `name` (a full `\\.\pipe\...` path) with the
/// user-only descriptor ([`pipe_sddl`], without its label when this process is below Medium: it
/// can't label an object above its own level), rejecting remote clients. With `first`, the pipe must not exist yet:
/// `ERROR_ACCESS_DENIED` then means another server owns it ([`CreateError::AlreadyOwned`]).
/// Must be called inside a tokio runtime.
pub fn create_instance(name: &str, first: bool) -> Result<NamedPipeServer, CreateError> {
    let sid = current_user_sid().map_err(CreateError::Io)?;
    let own_integrity = own_integrity_rid().map_err(CreateError::Io)?;
    let descriptor =
        LocalDescriptor::from_sddl(&instance_sddl(&sid, own_integrity)).map_err(CreateError::Io)?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0.0,
        bInheritHandle: false.into(),
    };
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    // SAFETY: `attributes` is a valid SECURITY_ATTRIBUTES whose descriptor (`descriptor`)
    // outlives the call.
    let created = unsafe {
        options.create_with_security_attributes_raw(name, (&raw mut attributes).cast::<c_void>())
    };
    match created {
        Ok(server) => Ok(server),
        Err(e) if first && e.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) => {
            Err(CreateError::AlreadyOwned)
        }
        Err(e) => Err(CreateError::Io(e)),
    }
}

/// Why [`open_client`] failed.
#[derive(Debug)]
pub enum ConnectError {
    /// No pipe of this name exists.
    NotFound,
    /// The pipe exists but no instance is free right now.
    Busy,
    Io(io::Error),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::NotFound => f.write_str("the pipe does not exist"),
            ConnectError::Busy => f.write_str("every instance of the pipe is busy"),
            ConnectError::Io(e) => write!(f, "the pipe could not be opened: {e}"),
        }
    }
}

impl std::error::Error for ConnectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConnectError::Io(e) => Some(e),
            _ => None,
        }
    }
}

/// Opens the pipe `name` once, without waiting for a free instance. Must be called inside a
/// tokio runtime.
pub fn open_client(name: &str) -> Result<NamedPipeClient, ConnectError> {
    match ClientOptions::new().open(name) {
        Ok(client) => Ok(client),
        Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => {
            Err(ConnectError::NotFound)
        }
        Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => Err(ConnectError::Busy),
        Err(e) => Err(ConnectError::Io(e)),
    }
}

/// The PID of the connected client (`GetNamedPipeClientProcessId`, ARCH-045).
pub fn client_pid(server: &NamedPipeServer) -> io::Result<u32> {
    let mut pid = 0u32;
    // SAFETY: the handle is the server's open pipe handle; `pid` is a valid out-pointer.
    unsafe { GetNamedPipeClientProcessId(HANDLE(server.as_raw_handle()), &mut pid) }
        .map_err(|e| io_error(&e))?;
    Ok(pid)
}

/// The PID of the server process (`GetNamedPipeServerProcessId`, ARCH-027).
pub fn server_pid(client: &NamedPipeClient) -> io::Result<u32> {
    let mut pid = 0u32;
    // SAFETY: the handle is the client's open pipe handle; `pid` is a valid out-pointer.
    unsafe { GetNamedPipeServerProcessId(HANDLE(client.as_raw_handle()), &mut pid) }
        .map_err(|e| io_error(&e))?;
    Ok(pid)
}

/// Every proof event's name, then 32 hex digits: the session's `Local\` namespace.
const PROOF_PREFIX: &str = r"Local\lil-launch-proof-";

/// The integrity level Medium, as a token's RID.
const MEDIUM_RID: u32 = 0x2000;

/// The security of a proof event a process at the level `own_integrity` makes for the user:
/// `D:P(A;;<rights>;;;<user_sid>)`, a protected DACL granting what the server's set and the
/// client's wait need, and nobody else anything. The default DACL won't do: an elevated token's
/// leaves the user's SID out, and so would shut out a server at Medium.
///
/// Above Medium it also has an explicit Medium no-write-up label, `S:(ML;;NW;;;ME)`, so a server
/// at Medium can always set the event, whatever an elevated process's objects get by default. At
/// Medium or below it has none: at Medium the event is Medium by default, and below Medium the
/// kernel gives it the process's own level. CI runs elevated, so there [`ProofEvent::new`] makes
/// the labelled event for real. What no test covers is a server at Medium that sets an elevated
/// client's event.
fn proof_sddl(user_sid: &str, own_integrity: u32) -> String {
    let rights = EVENT_MODIFY_STATE.0 | SYNCHRONIZATION_SYNCHRONIZE.0;
    let label = if own_integrity > MEDIUM_RID {
        "S:(ML;;NW;;;ME)"
    } else {
        ""
    };
    format!("D:P(A;;{rights:#x};;;{user_sid}){label}")
}

/// A pipe server's proof of who it is (Appendix G "Apps"), for when its PID can't vouch for it:
/// `GetNamedPipeServerProcessId` names the pipe's creator, even after that process has died and
/// the handle has passed to another. A fresh unsignalled event with a random 128-bit name and the
/// security of [`proof_sddl`], which the server must open with `EVENT_MODIFY_STATE` and set
/// ([`set_proof_event`]). A process below Medium can't get that right (no write up), and an
/// AppContainer can't reach the name; a same-user process at Medium or above can.
#[derive(Debug)]
pub struct ProofEvent {
    name: String,
    event: OwnedHandle,
}

impl ProofEvent {
    /// # Errors
    /// When there's no randomness, this process's token can't be read, the event can't be made,
    /// or its name already exists.
    pub fn new() -> io::Result<ProofEvent> {
        ProofEvent::with_sddl(&proof_sddl(&current_user_sid()?, own_integrity_rid()?))
    }

    fn with_sddl(sddl: &str) -> io::Result<ProofEvent> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
        let mut name = PROOF_PREFIX.to_string();
        for b in random {
            name.push_str(&format!("{b:02x}"));
        }
        let descriptor = LocalDescriptor::from_sddl(sddl)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0.0,
            bInheritHandle: false.into(),
        };
        // SAFETY: the name, `attributes` and its descriptor outlive the call, and the handle it
        // returns is owned from here on.
        let event = unsafe {
            let handle = CreateEventW(
                Some(&raw const attributes),
                true,
                false,
                &HSTRING::from(name.as_str()),
            )
            .map_err(|e| io_error(&e))?;
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let event = OwnedHandle::from_raw_handle(handle.0);
            if existed {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            }
            event
        };
        Ok(ProofEvent { name, event })
    }

    /// The name the server is sent, and all it is sent.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the server has set it.
    pub fn is_set(&self) -> bool {
        // SAFETY: the handle is open while `self` lives.
        unsafe { WaitForSingleObject(HANDLE(self.event.as_raw_handle()), 0) == WAIT_OBJECT_0 }
    }

    /// The access-allowed and access-denied entries of its DACL. Errors as [`instance_dacl`].
    pub fn dacl(&self) -> io::Result<Vec<DaclEntry>> {
        handle_dacl(HANDLE(self.event.as_raw_handle()))
    }
}

/// The server's side of a [`ProofEvent`]: opens the event `name` and sets it, for a name of the
/// proof's own shape only, so a client can't have any other event set.
///
/// # Errors
/// When the name isn't a proof's, or the event can't be opened or set.
pub fn set_proof_event(name: &str) -> io::Result<()> {
    let hex = name.strip_prefix(PROOF_PREFIX).unwrap_or_default();
    if hex.len() != 32 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a proof event's name",
        ));
    }
    // SAFETY: the name outlives the call, and the handle it returns is owned from here on.
    let event = unsafe {
        let handle = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(name))
            .map_err(|e| io_error(&e))?;
        OwnedHandle::from_raw_handle(handle.0)
    };
    // SAFETY: the handle is open for the call.
    unsafe { SetEvent(HANDLE(event.as_raw_handle())) }.map_err(|e| io_error(&e))
}

/// The SID strings of the access-allowed and access-denied entries in the instance's DACL, in
/// order. A missing (NULL) DACL, which would allow everyone, is an error, as is any other kind
/// of entry.
pub fn instance_dacl_sids(server: &NamedPipeServer) -> io::Result<Vec<String>> {
    Ok(instance_dacl(server)?.into_iter().map(|e| e.sid).collect())
}

/// One entry of a pipe instance's DACL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaclEntry {
    /// The SID string the entry applies to.
    pub sid: String,
    /// `true` for an access-allowed entry, `false` for access-denied.
    pub allowed: bool,
    /// The entry's access mask, as stored.
    pub mask: u32,
}

/// The access-allowed and access-denied entries of the instance's DACL, in order, with their
/// access masks. Errors as [`instance_dacl_sids`].
pub fn instance_dacl(server: &NamedPipeServer) -> io::Result<Vec<DaclEntry>> {
    handle_dacl(HANDLE(server.as_raw_handle()))
}

/// The entries of the DACL of the kernel object `handle`, which was opened with READ_CONTROL.
fn handle_dacl(handle: HANDLE) -> io::Result<Vec<DaclEntry>> {
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the caller's handle is open with READ_CONTROL (a pipe server's as part of its read
    // access, an event's by making it); the out-pointers are valid. `sd` owns the memory `dacl`
    // points into.
    unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut dacl),
            None,
            Some(&mut sd),
        )
    }
    .ok()
    .map_err(|e| io_error(&e))?;
    let _descriptor = LocalDescriptor(sd);
    if dacl.is_null() {
        return Err(io::Error::other(
            "the pipe has no DACL, which grants everyone access",
        ));
    }

    let mut size = ACL_SIZE_INFORMATION::default();
    // SAFETY: `dacl` points into the live descriptor; `size` is a valid buffer of the size
    // passed.
    unsafe {
        GetAclInformation(
            dacl,
            (&raw mut size).cast::<c_void>(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    }
    .map_err(|e| io_error(&e))?;

    let mut sids = Vec::with_capacity(size.AceCount as usize);
    for index in 0..size.AceCount {
        let mut ace: *mut c_void = std::ptr::null_mut();
        // SAFETY: `index` is below the ACE count; `ace` receives a pointer into the DACL.
        unsafe { GetAce(dacl, index, &mut ace) }.map_err(|e| io_error(&e))?;
        // SAFETY: every ACE starts with an ACE_HEADER.
        let header = unsafe { &*ace.cast::<ACE_HEADER>() };
        let kind = u32::from(header.AceType);
        if kind != ACCESS_ALLOWED_ACE_TYPE && kind != ACCESS_DENIED_ACE_TYPE {
            return Err(io::Error::other(format!(
                "the pipe's DACL has an unexpected entry type {kind}"
            )));
        }
        // SAFETY: allowed and denied ACEs share the ACCESS_ALLOWED_ACE layout, whose `Mask`
        // follows the header and whose SID starts at `SidStart`.
        let (mask, sid) = unsafe {
            let entry = ace.cast::<ACCESS_ALLOWED_ACE>();
            ((*entry).Mask, (&raw mut (*entry).SidStart).cast())
        };
        sids.push(DaclEntry {
            sid: sid_string(PSID(sid))?,
            allowed: kind == ACCESS_ALLOWED_ACE_TYPE,
            mask,
        });
    }
    Ok(sids)
}

fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: `sid` points at a valid SID inside a live DACL; the returned string is copied and
    // then freed once with `LocalFree`.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text).map_err(|e| io_error(&e))?;
        let s = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.as_ptr().cast())));
        s.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOW: u32 = 0x1000;
    const HIGH: u32 = 0x3000;
    const USER: &str = "S-1-5-21-1-2-3-1001";

    #[test] // spec: ARCH-026
    fn only_a_process_at_medium_or_above_labels_its_pipe() {
        let plain = format!("D:P(A;;GA;;;{USER})(A;;GA;;;SY)");
        assert_eq!(instance_sddl(USER, LOW), plain);
        let labelled = format!("{plain}S:(ML;;NWNRNX;;;ME)");
        assert_eq!(instance_sddl(USER, MEDIUM_RID), labelled);
        assert_eq!(instance_sddl(USER, HIGH), labelled);
        assert_eq!(pipe_sddl(USER), labelled);
    }

    #[test] // spec: ARCH-027
    fn only_a_process_above_medium_labels_its_proof_event() {
        let plain = format!("D:P(A;;0x100002;;;{USER})");
        assert_eq!(proof_sddl(USER, LOW), plain);
        assert_eq!(proof_sddl(USER, MEDIUM_RID), plain);
        let labelled = format!("{plain}S:(ML;;NW;;;ME)");
        assert_eq!(
            proof_sddl(USER, MEDIUM_RID + 0x100),
            labelled,
            "Medium Plus"
        );
        assert_eq!(proof_sddl(USER, HIGH), labelled);
    }

    /// Windows takes the labelled form from a process at Medium too, and the event works the same.
    #[test] // spec: ARCH-027
    fn a_labelled_proof_event_is_made_and_set() {
        let sid = current_user_sid().unwrap();
        let proof = ProofEvent::with_sddl(&proof_sddl(&sid, HIGH)).unwrap();
        assert!(!proof.is_set());
        set_proof_event(proof.name()).unwrap();
        assert!(proof.is_set());
    }
}
