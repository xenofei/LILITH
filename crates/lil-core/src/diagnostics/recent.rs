//! The recent errors (ARCH-121, QA-083; Appendix G "Diagnostics"): the core's last
//! [`RECENT_CAPACITY`] error outcomes, read from the store's `errors` table (so they outlast a
//! restart; QA-105), grouped by code for `diagnostics.recent`.

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::Serialize;

use super::store::ErrorRow;
use crate::telemetry::format_ts;

/// How many of the newest error outcomes `diagnostics.recent` groups.
pub const RECENT_CAPACITY: usize = 1000;
/// The longest `last_message` shown, in characters; a longer one is cut ([`cut_message`]),
/// in a bundle only after it was redacted.
pub const MAX_MESSAGE_CHARS: usize = 2000;
/// The longest message kept in the store, in characters (cut as [`cut_message`] cuts).
pub const STORED_MESSAGE_CHARS: usize = 16 * 1024;
/// `diagnostics.recent`'s largest and default `limit`.
pub const MAX_RECENT: u32 = 200;
pub const DEFAULT_RECENT: u32 = 50;

/// One code's errors among the kept ones. Times are RFC 3339 UTC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ErrorGroup {
    pub code: String,
    pub count: u32,
    pub first_at: String,
    pub last_at: String,
    pub last_message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tool: Option<String>,
    /// The job whose final failure the last error was (its `last_tool` is the job's kind).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_job_id: Option<String>,
}

/// `message` at most `max` characters long: a longer one is cut back to the last space or
/// separator before the limit, so no word is cut in two (a token or a path the redaction
/// would no longer know), and ends `…`.
pub fn cut_message(message: &str, max: usize) -> String {
    if message.chars().count() <= max {
        return message.to_string();
    }
    let head: String = message.chars().take(max.saturating_sub(1)).collect();
    let boundary = head
        .char_indices()
        .rev()
        .find(|(_, c)| {
            c.is_whitespace()
                || matches!(
                    c,
                    '\\' | '/'
                        | ','
                        | ';'
                        | ':'
                        | '='
                        | '"'
                        | '\''
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                )
        })
        .map_or(0, |(i, c)| i + c.len_utf8());
    let mut cut = head[..boundary].to_string();
    cut.push('…');
    cut
}

/// `records` (error outcomes, oldest first) as one group per code, the one whose last error
/// is newest first, at most `limit`.
pub(crate) fn groups(records: &[ErrorRow], limit: u32) -> Vec<ErrorGroup> {
    // code → (count, first_at_ms, index of its newest record)
    let mut by_code: HashMap<&str, (u32, i64, usize)> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        let entry = by_code.entry(&r.code).or_insert((0, r.at_ms, i));
        entry.0 += 1;
        entry.1 = entry.1.min(r.at_ms);
        entry.2 = i;
    }
    let mut groups: Vec<(i64, usize, ErrorGroup)> = by_code
        .into_iter()
        .map(|(code, (count, first, newest))| {
            let last = &records[newest];
            let group = ErrorGroup {
                code: code.to_string(),
                count,
                first_at: format_ts(first),
                last_at: format_ts(last.at_ms),
                last_message: last.message.clone(),
                last_tool: last.tool.clone(),
                last_job_id: last.job_id.clone(),
            };
            (last.at_ms, newest, group)
        })
        .collect();
    groups.sort_by_key(|g| std::cmp::Reverse((g.0, g.1)));
    groups
        .into_iter()
        .take(limit as usize)
        .map(|(_, _, g)| g)
        .collect()
}
