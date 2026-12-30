//! Machine-specific values behind one provider (ARCH-095, ARCH-097, QA-038).
//!
//! `lil-platform` is the only crate allowed to call Windows APIs (ARCH-111). Every other crate
//! asks [`Env`] for data folders, per-workspace local data, the registry root, the credential
//! prefix, the core pipe name, the notification identity and the Claude Code profile folders.
//! It also owns the process environment variables, the clock and id traits, the harness
//! guard, the file layer (`fs`, `paths`) every file write goes through, the hardware and
//! engine-process layer (`hw`, `job_object`, `engine_spawn`), the desktop (`desktop`: toasts,
//! the AUMID shortcut, the handlers, fullscreen, the foreground and the power request; and its
//! fake, `desktop_fake`), Windows Hello for the reviewer key (`hello`), the shared log setup
//! (`logs`), the start of a program that outlives its starter (`launch`), the timing lines a
//! failed test prints (`timing`), the ComfyUI inbox's output-folder scan and watch
//! (`output_watch`), and the one rule that takes the profile folder and every local path out of
//! a line (`path_text`).

mod classes;
pub mod clock;
pub mod credentials;
pub mod desktop;
pub mod desktop_fake;
pub mod engine_spawn;
pub mod env;
pub mod fs;
pub mod guard;
pub mod hello;
pub mod hw;
pub mod hw_fake;
mod hw_nvml;
mod hw_pdh;
pub mod ids;
pub mod input_source;
pub mod interrupt;
pub mod job_object;
pub mod known_folders;
pub mod launch;
pub mod logs;
pub mod named_mutex;
pub mod names;
pub mod output_watch;
pub mod path_text;
pub mod paths;
pub mod pipe;
mod power;
pub mod process;
pub mod process_env;
pub mod session_end;
mod shortcut;
pub mod sid;
pub mod sockets;
pub mod sqlite_files;
pub mod timing;
mod toast;
pub mod volume;
pub mod watcher;

pub use clock::{Clock, SystemClock};
pub use credentials::{
    Credential, CredentialError, CredentialStore, MemoryCredentialStore, WindowsCredentialStore,
};
pub use env::{
    Channel, Env, EnvError, PINNED_TOOLS, Roots, TEST_MACHINE_ID, dev_tool_path, machine_id_from,
};
pub use fs::{FileIdentity, Probe, SystemProbe, VolumeInfo};
pub use guard::{RealLocations, arm_test_guard, check_workspace, parse_registered_workspaces};
pub use ids::{IdSource, RandomIds};
pub use process_env::{
    BUILD_CHANNEL, ENV_CHANNEL, ENV_TEST_DOCTOR_STDIN, ENV_TEST_GIT_VERSIONS, ENV_TEST_IDLE_SECS,
    ENV_TEST_PARENT_PID, ENV_TEST_ROOT, TEST_PIPE_SID, TestOverrides,
};
pub use volume::{SystemVolumeResolver, VolumeResolver, volume_root};
