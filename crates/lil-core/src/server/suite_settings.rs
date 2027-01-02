//! What the core reads from `suite.toml` once, at its start.

use lil_platform::Env;
use lil_protocol::codes;
use serde_json::json;

use crate::engines::ComfyConfig;
use crate::events::{DiagnosticsSink, Op, PlaceComponent};
use crate::telemetry::PowerSettings;

/// `suite.toml`'s `[engines.comfyui] watch_output` (default on), read at core start; a file
/// that can't be read or parsed leaves it on (the engines report the error).
pub(super) fn watch_output(env: &Env) -> bool {
    env.read_suite_toml()
        .ok()
        .and_then(|text| ComfyConfig::from_suite_toml(&text).ok().flatten())
        .is_none_or(|c| c.watch_output)
}

/// `suite.toml`, read for its `section`: `None` for no file, or one that can't be read or
/// doesn't parse (reported to `diagnostics`; the section's defaults apply).
fn read_suite_toml(
    env: &Env,
    section: &str,
    diagnostics: &DiagnosticsSink,
) -> Option<lil_schema::SuiteToml> {
    let path = env.suite_toml_to_read();
    let text = match env.read_suite_toml() {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            diagnostics.passed(
                &codes::STORE_FILE_UNUSABLE,
                PlaceComponent::File,
                "suite.toml",
                Op::of("settings.read_suite_toml"),
            );
            return None;
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, section, "suite.toml can't be read; the section's defaults apply");
            diagnostics.report(
                &codes::STORE_FILE_UNUSABLE,
                PlaceComponent::File,
                "suite.toml",
                Op::of("settings.read_suite_toml"),
                &format!(
                    "suite.toml can't be read, so the defaults of its {section} section apply: {e}"
                ),
                json!({"file": "suite.toml", "section": section}),
            );
            return None;
        }
    };
    match lil_schema::SuiteToml::parse(&text) {
        Ok(suite) => {
            diagnostics.passed(
                &codes::STORE_FILE_UNUSABLE,
                PlaceComponent::File,
                "suite.toml",
                Op::of("settings.read_suite_toml"),
            );
            Some(suite)
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, section, "suite.toml doesn't parse; the section's defaults apply");
            diagnostics.report(
                &codes::STORE_FILE_UNUSABLE,
                PlaceComponent::File,
                "suite.toml",
                Op::of("settings.read_suite_toml"),
                &format!(
                    "suite.toml doesn't parse, so the defaults of its {section} section apply: {e}"
                ),
                json!({"file": "suite.toml", "section": section}),
            );
            None
        }
    }
}

/// `[jobs] preempt_agent_batches` of `suite.toml` (CORE-125): `false` for no file, a file that
/// doesn't parse (logged), or no such key. Read once, at start.
pub(super) fn preempt_agent_batches(env: &Env, diagnostics: &DiagnosticsSink) -> bool {
    read_suite_toml(env, "[jobs]", diagnostics).is_some_and(|suite| suite.preempt_agent_batches())
}

/// `[thumbnails] cache_cap_mib` of `suite.toml` (APP-038): `None` (the default cap) for no
/// file, a file that doesn't parse (logged), or no such whole number. Read once, at start.
pub(super) fn thumbnail_cache_cap_mib(env: &Env, diagnostics: &DiagnosticsSink) -> Option<u64> {
    read_suite_toml(env, "[thumbnails]", diagnostics)
        .and_then(|suite| suite.thumbnail_cache_cap_mib())
}

/// The `[power]` settings of `suite.toml` (CORE-064); the defaults where there are none.
pub(super) fn power_settings(env: &Env, diagnostics: &DiagnosticsSink) -> PowerSettings {
    read_suite_toml(env, "[power]", diagnostics).map_or_else(PowerSettings::default, |suite| {
        PowerSettings::from_toml(&suite.power(), diagnostics)
    })
}
