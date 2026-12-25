//! The five core methods of protocol 1.5 for backups (Appendix D, "Methods and results";
//! Appendix L, "The password", "The recovery sheet", "`lil backup`"): `backup/password`, which
//! restic's `--password-command` (`lil backup password-command <destination id>`) asks for the
//! repository password; `backup/reconnectable`, which lists the repositories `lil backup
//! reconnect` can offer; `backup/reconnect`, which `lil backup reconnect` hands a recovery
//! sheet's password; and `backup/sheet_shown`, with which the app that asked for an add that
//! made the password says its recovery sheet is on screen (the add stands only then); and
//! `backup/add_state`, with which that app, when the acknowledgement got no answer, reads
//! whether the add stood, never changing it. None is a
//! tool: each is outside the registry, the call journal, idempotency and every record, and
//! neither the password nor an answer holding it is logged.
//!
//! Each needs [`BACKUPS_CAPABILITY`] in the session's shared capabilities, after the hello. The
//! first three are for `cli` sessions only (the two reconnect methods also a hello with
//! `non_interactive: false`); `backup/sheet_shown` is for the `ui:*` session that got the add's
//! answer (only the app adds a drive), for that add only; `backup/add_state` for any `ui:*` or
//! `cli` session. Any other call gets `caller.not_allowed` (or, for
//! `backup/sheet_shown` naming no drive being added, `params.invalid`). Params are parsed
//! strictly: an unknown field is -32602. `Debug` never shows a password.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `backup/password` (protocol 1.5).
pub const PASSWORD: &str = "backup/password";
/// `backup/reconnect` (protocol 1.5).
pub const RECONNECT: &str = "backup/reconnect";
/// `backup/reconnectable` (protocol 1.5).
pub const RECONNECTABLE: &str = "backup/reconnectable";
/// `backup/sheet_shown` (protocol 1.5).
pub const SHEET_SHOWN: &str = "backup/sheet_shown";
/// `backup/add_state` (protocol 1.5).
pub const ADD_STATE: &str = "backup/add_state";
/// The capability the methods need (protocol 1.5).
pub const BACKUPS_CAPABILITY: &str = "backups.v1";

/// The longest, in seconds, one restic call may run when it opens a drive's backups only to
/// check them: the `snapshots` probe of `lil doctor`'s drive checks, of `backup/reconnectable`
/// and of `backup/reconnect`, and the `unlock` a stale lock gets between two of them
/// (Appendix L).
pub const PROBE_SECS: u64 = 120;

/// The most restic calls one such check makes: `snapshots`, then on a stale lock `unlock` and
/// `snapshots` once more (OPS-081). One drive's check may so run [`PROBE_CALLS`] times
/// [`PROBE_SECS`], which `lil doctor` states before its backup checks (Appendix L "`lil
/// doctor`'s backup checks").
pub const PROBE_CALLS: u64 = 3;

/// `backup/password` params: the destination whose repository restic is opening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupPasswordParams {
    /// `dst_` and 8 lowercase hex characters.
    pub destination: String,
}

/// `backup/password` result, inside the `Outcome`: the repository password, which
/// `lil backup password-command` writes to its standard output for restic and nowhere else.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackupPasswordResult {
    pub password: String,
}

impl fmt::Debug for BackupPasswordResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupPasswordResult")
            .field("password", &"<redacted>")
            .finish()
    }
}

/// `backup/sheet_shown` params: the new drive whose recovery sheet the app shows now, as the
/// add's answer named it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupSheetShownParams {
    /// `dst_` and 8 lowercase hex characters.
    pub destination: String,
}

/// `backup/sheet_shown` result, inside the `Outcome`: none; `ok` says the add stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackupSheetShownResult {}

/// `backup/add_state` params: the new drive, as the add's answer named it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupAddStateParams {
    /// `dst_` and 8 lowercase hex characters.
    pub destination: String,
}

/// Where an add that made the password is (Appendix L "The recovery sheet").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddState {
    /// Its sheet isn't acknowledged yet, and it isn't being undone.
    Waiting,
    /// It is being undone.
    Undoing,
    /// It stands: its sheet was acknowledged, or the core lists its drive.
    Stood,
    /// It was undone, or the core holds no such drive.
    Undone,
}

/// Why an add that isn't decided yet waits, when the core knows (Appendix L "The recovery
/// sheet").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddStateReason {
    /// Its drive isn't connected.
    DriveAway,
    /// Its drive is here, but its backups can't be read.
    Unreadable,
}

/// `backup/add_state` result, inside the `Outcome`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackupAddStateResult {
    pub state: AddState,
    /// With `undoing` only, when the core knows why it isn't decided yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<AddStateReason>,
}

/// `backup/reconnectable` params: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupReconnectableParams {}

/// One repository `lil backup reconnect` can offer: on a connected volume, its marker named by
/// no destination here, or named by one whose password on this PC doesn't open it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReconnectableDrive {
    /// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`, as Windows names the volume.
    pub volume_guid: String,
    /// restic's repository id, as the marker holds it.
    pub repo_id: String,
    /// The volume's label, "Backup drive" when it has none.
    pub label: String,
    /// Where the volume is mounted now, for this answer only.
    pub root: String,
    /// When the repository was made: the marker's `created`, RFC 3339 in UTC.
    pub made: String,
}

/// `backup/reconnectable` result, inside the `Outcome`: one entry per repository, a volume
/// that holds several giving several.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackupReconnectableResult {
    pub drives: Vec<ReconnectableDrive>,
}

/// `backup/reconnect` params: the volume and repository that hold the backups, and the
/// password from the recovery sheet, read from the console with no echo (never from an
/// argument).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupReconnectParams {
    /// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`, as Windows names the volume.
    pub volume_guid: String,
    /// restic's repository id, as `backup/reconnectable` gave it.
    pub repo_id: String,
    /// With or without its spaces, in any letter case.
    pub password: String,
}

impl fmt::Debug for BackupReconnectParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupReconnectParams")
            .field("volume_guid", &self.volume_guid)
            .field("repo_id", &self.repo_id)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// `backup/reconnect` result, inside the `Outcome`. `added` is `false` when the drive was a
/// destination already and kept its record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackupReconnectResult {
    pub destination: String,
    pub label: String,
    pub added: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Outcome;

    #[test] // spec: ARCH-029, OPS-050
    fn the_methods_and_their_capability_have_their_names() {
        assert_eq!(PASSWORD, "backup/password");
        assert_eq!(RECONNECT, "backup/reconnect");
        assert_eq!(RECONNECTABLE, "backup/reconnectable");
        assert_eq!(SHEET_SHOWN, "backup/sheet_shown");
        assert_eq!(ADD_STATE, "backup/add_state");
        assert_eq!(BACKUPS_CAPABILITY, "backups.v1");
    }

    #[test] // spec: ARCH-029, OPS-050
    fn params_are_strict_and_results_have_their_wire_shape() {
        let p: BackupPasswordParams =
            serde_json::from_value(json!({"destination": "dst_0123abcd"})).unwrap();
        assert_eq!(p.destination, "dst_0123abcd");
        assert!(
            serde_json::from_value::<BackupPasswordParams>(
                json!({"destination": "dst_0123abcd", "x": 1})
            )
            .is_err()
        );
        assert!(serde_json::from_value::<BackupPasswordParams>(json!({})).is_err());
        assert!(
            serde_json::from_value::<BackupReconnectParams>(
                json!({"volume_guid": "{g}", "repo_id": "r", "password": "p", "label": "x"})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<BackupReconnectParams>(
                json!({"volume_guid": "{g}", "password": "p"})
            )
            .is_err(),
            "repo_id is required"
        );
        assert!(serde_json::from_value::<BackupReconnectableParams>(json!({"x": 1})).is_err());
        let p: BackupSheetShownParams =
            serde_json::from_value(json!({"destination": "dst_0123abcd"})).unwrap();
        assert_eq!(p.destination, "dst_0123abcd");
        assert!(
            serde_json::from_value::<BackupSheetShownParams>(
                json!({"destination": "dst_0123abcd", "text": "x"})
            )
            .is_err()
        );
        assert_eq!(
            serde_json::to_value(Outcome::Ok(BackupSheetShownResult {})).unwrap(),
            json!({"status": "ok"})
        );
        assert!(
            serde_json::from_value::<BackupAddStateParams>(
                json!({"destination": "dst_0123abcd", "x": 1})
            )
            .is_err()
        );
        for (state, wire) in [
            (AddState::Waiting, "waiting"),
            (AddState::Undoing, "undoing"),
            (AddState::Stood, "stood"),
            (AddState::Undone, "undone"),
        ] {
            assert_eq!(
                serde_json::to_value(Outcome::Ok(BackupAddStateResult {
                    state,
                    reason: None
                }))
                .unwrap(),
                json!({"status": "ok", "state": wire})
            );
        }
        for (reason, wire) in [
            (AddStateReason::DriveAway, "drive_away"),
            (AddStateReason::Unreadable, "unreadable"),
        ] {
            let read = BackupAddStateResult {
                state: AddState::Undoing,
                reason: Some(reason),
            };
            let value = serde_json::to_value(Outcome::Ok(read.clone())).unwrap();
            assert_eq!(
                value,
                json!({"status": "ok", "state": "undoing", "reason": wire})
            );
            assert_eq!(
                serde_json::from_value::<BackupAddStateResult>(
                    json!({"state": "undoing", "reason": wire})
                )
                .unwrap(),
                read
            );
        }
        // Without a reason, as a core before it answers.
        assert_eq!(
            serde_json::from_value::<BackupAddStateResult>(json!({"state": "waiting"}))
                .unwrap()
                .reason,
            None
        );
        let listed = Outcome::Ok(BackupReconnectableResult {
            drives: vec![ReconnectableDrive {
                volume_guid: "{g}".into(),
                repo_id: "5f1e00aa".into(),
                label: "BLUE".into(),
                root: "E:\\".into(),
                made: "2026-12-01T10:00:00Z".into(),
            }],
        });
        assert_eq!(
            serde_json::to_value(&listed).unwrap(),
            json!({"status": "ok", "drives": [{"volume_guid": "{g}", "repo_id": "5f1e00aa",
                "label": "BLUE", "root": "E:\\", "made": "2026-12-01T10:00:00Z"}]})
        );
        let ok = Outcome::Ok(BackupPasswordResult {
            password: "P".into(),
        });
        assert_eq!(
            serde_json::to_value(&ok).unwrap(),
            json!({"status": "ok", "password": "P"})
        );
        let ok = Outcome::Ok(BackupReconnectResult {
            destination: "dst_0123abcd".into(),
            label: "Drive".into(),
            added: true,
        });
        assert_eq!(
            serde_json::to_value(&ok).unwrap(),
            json!({"status": "ok", "destination": "dst_0123abcd", "label": "Drive", "added": true})
        );
    }

    #[test] // spec: OPS-050
    fn debug_never_shows_a_password() {
        let secret = "SECRETSECRETSECRET";
        let shown = format!(
            "{:?} {:?}",
            BackupPasswordResult {
                password: secret.into()
            },
            BackupReconnectParams {
                volume_guid: "{g}".into(),
                repo_id: "r".into(),
                password: secret.into()
            }
        );
        assert!(!shown.contains(secret), "{shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
    }
}
