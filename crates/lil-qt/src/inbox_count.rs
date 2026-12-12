//! The Asset browser's Inbox count (APP-157, CORE-179), Qt-free: [`inbox_count`] reads an
//! `inbox.list {state: "new", limit: 500}` answer as Core hands it over (`{structured, ...}`) and
//! gives how many entries it holds and whether there is more, without building the entries: the
//! source list asks up to 500 of them only to count them. Served to QML by the bridge's
//! `InboxCount`.

use serde::Deserialize;
use serde::de::IgnoredAny;

/// What an `inbox.list` answer says of its new entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InboxCount {
    /// The entries in this page.
    pub count: usize,
    /// A next page exists (`next_cursor` is set).
    pub more: bool,
}

#[derive(Deserialize)]
struct Answer {
    structured: Page,
}

#[derive(Deserialize)]
struct Page {
    entries: Vec<IgnoredAny>,
    next_cursor: Option<String>,
}

/// The count of `answer`, the call's JSON text; `None` when it isn't an `inbox.list` answer (not
/// JSON, or no `structured.entries` list): a failed read.
pub fn inbox_count(answer: &str) -> Option<InboxCount> {
    let a: Answer = serde_json::from_str(answer).ok()?;
    Some(InboxCount {
        count: a.structured.entries.len(),
        more: a.structured.next_cursor.is_some_and(|c| !c.is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(entries: usize, cursor: serde_json::Value) -> String {
        let entries: Vec<_> = (0..entries)
            .map(|i| json!({"import_id": format!("imp_{i}"), "name": format!("f{i}.png"), "state": "new"}))
            .collect();
        json!({"status": "ok", "structured": {"entries": entries, "next_cursor": cursor, "watch": {"state": "on"}},
               "artifacts": [], "summary_text": ""})
        .to_string()
    }

    #[test] // spec: APP-157, CORE-179
    fn no_entries_is_zero() {
        assert_eq!(
            inbox_count(&answer(0, json!(null))),
            Some(InboxCount {
                count: 0,
                more: false
            })
        );
    }

    #[test] // spec: APP-157, CORE-179
    fn a_full_page_with_a_cursor_has_more() {
        assert_eq!(
            inbox_count(&answer(500, json!("c500"))),
            Some(InboxCount {
                count: 500,
                more: true
            })
        );
    }

    #[test] // spec: APP-157, CORE-179
    fn a_null_cursor_has_no_more() {
        assert_eq!(
            inbox_count(&answer(3, json!(null))),
            Some(InboxCount {
                count: 3,
                more: false
            })
        );
    }

    #[test] // spec: APP-157, CORE-179
    fn text_not_of_the_shape_is_a_failed_read() {
        for text in [
            "not JSON",
            "",
            "{}",
            r#"{"structured": {}}"#,
            r#"{"structured": {"entries": "x", "next_cursor": null}}"#,
            r#"{"structured": {"entries": [], "next_cursor": 5}}"#,
            r#"{"code": "store.io", "message": "The disk is busy."}"#,
        ] {
            assert_eq!(inbox_count(text), None, "{text}");
        }
    }
}
