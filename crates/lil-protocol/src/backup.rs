//! The two core methods of protocol 1.5 that serve `lil`'s own backup commands (Appendix D,
//! "Methods and results"; Appendix L, "The password"): `backup/password`, which restic's
//! `--password-command` (`lil backup password-command <destination id>`) asks for the
//! repository password, and `backup/reconnect`, which `lil backup reconnect` hands a recovery
//! sheet's password. Neither is a tool: both are outside the registry, the call journal,
//! idempotency and every record, and neither the password nor an answer holding it is logged.
//!
//! Both are for `cli` sessions only, after the hello, and need [`BACKUPS_CAPABILITY`] in the
//! session's shared capabilities; any other call gets `caller.not_allowed`. Params are parsed
//! strictly: an unknown field is -32602. `Debug` never shows a password.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `backup/password` (protocol 1.5).
pub const PASSWORD: &str = "backup/password";
/// `backup/reconnect` (protocol 1.5).
pub const RECONNECT: &str = "backup/reconnect";
/// The capability both methods need (protocol 1.5).
pub const BACKUPS_CAPABILITY: &str = "backups.v1";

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

/// `backup/reconnect` params: the volume that holds the backups, and the password from the
/// recovery sheet, read from the console with no echo (never from an argument).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupReconnectParams {
    /// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`, as Windows names the volume.
    pub volume_guid: String,
    /// With or without its spaces, in any letter case.
    pub password: String,
}

impl fmt::Debug for BackupReconnectParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupReconnectParams")
            .field("volume_guid", &self.volume_guid)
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
                json!({"volume_guid": "{g}", "password": "p", "label": "x"})
            )
            .is_err()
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
                password: secret.into()
            }
        );
        assert!(!shown.contains(secret), "{shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
    }
}
