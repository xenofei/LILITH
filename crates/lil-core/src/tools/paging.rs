//! Offset pages for the list tools whose rows have no order key of their own (ARCH-025,
//! "bounded in bytes"): `collections.list`, `doc.list_open`, `projects.list`, `resource.list`,
//! `trash.list` and `workspaces.list` take an optional `cursor`, the `next_cursor` of the page
//! before, and a page ends before its rows' JSON passes `LIST_ROWS_BYTES` (always at least one
//! row), with a `next_cursor` when rows are left. The cursor is the count of rows the earlier
//! pages listed, as `app/confirmations.list`'s: a row added or removed between two pages shifts
//! the rows after it by one. Callers treat it as opaque. A row whose JSON passes
//! `ROW_LISTED_BYTES` is listed as a stub of its identifying fields (`listed_row`, ARCH-025).

use lil_protocol::codes::PARAMS_INVALID;
use lil_protocol::{ErrorBody, LIST_ROWS_BYTES, Listed, listed_row, rows_within};
use serde::Serialize;

/// The rows `cursor` skips: none without one. `params.invalid` for a cursor that isn't a
/// `next_cursor` `tool` gave.
///
/// # Errors
/// `params.invalid`.
pub fn offset_of(cursor: Option<&str>, tool: &str, trace_id: &str) -> Result<usize, ErrorBody> {
    match cursor {
        None => Ok(0),
        Some(c) => c.parse::<usize>().map_err(|_| {
            ErrorBody::new(
                &PARAMS_INVALID,
                format!("cursor {c:?} is not a next_cursor {tool} gave"),
                trace_id,
            )
        }),
    }
}

/// The page of `rows` after the first `skip`, each through [`listed_row`] with the row's
/// identifying fields `ids`, ending before their JSON passes `LIST_ROWS_BYTES`, and the cursor
/// of the rest (`None` on the last page).
pub fn offset_page<T: Serialize>(
    rows: Vec<T>,
    skip: usize,
    ids: &[&str],
) -> (Vec<Listed<T>>, Option<String>) {
    let rest = rows
        .into_iter()
        .skip(skip)
        .map(|row| listed_row(row, ids))
        .collect();
    page_within(rest, skip, LIST_ROWS_BYTES)
}

/// The page of `rest`, the rows after the first `skip`, with a budget of `budget` bytes.
fn page_within<T: Serialize>(
    mut rest: Vec<T>,
    skip: usize,
    budget: usize,
) -> (Vec<T>, Option<String>) {
    let take = rows_within(&rest, budget);
    let next_cursor = (rest.len() > take).then(|| (skip + take).to_string());
    rest.truncate(take);
    (rest, next_cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page ends by bytes, keeps its first row, and the cursors reach every row once, in
    /// order; without a cursor the first page is the whole list when it fits.
    #[test] // spec: ARCH-025
    fn offset_pages_end_by_bytes_and_reach_every_row_once() {
        // Each row is 100 bytes of JSON plus its comma: three fit 303 bytes.
        let rows: Vec<String> = (0..7).map(|n| format!("{n}{}", "a".repeat(97))).collect();
        let (page, next) = page_within(rows.clone(), 0, 303);
        assert_eq!(page, rows[..3]);
        assert_eq!(next.as_deref(), Some("3"));

        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let skip = offset_of(cursor.as_deref(), "x.list", "t").unwrap();
            let (page, next) = page_within(rows[skip..].to_vec(), skip, 303);
            assert!(!page.is_empty() && page.len() <= 3);
            seen.extend(page);
            match next {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        assert_eq!(seen, rows);

        // A row larger than the budget is a page of its own.
        let (page, next) = page_within(rows[2..].to_vec(), 2, 10);
        assert_eq!((page, next.as_deref()), (vec![rows[2].clone()], Some("3")));
        // Everything fits: one page, no cursor; past the end: none.
        let whole: Vec<Listed<String>> = rows.iter().cloned().map(Listed::Row).collect();
        assert_eq!(offset_page(rows.clone(), 0, &[]), (whole, None));
        assert_eq!(offset_page(rows, 9, &[]), (Vec::new(), None));
    }

    /// A cursor no page gave is `params.invalid`.
    #[test] // spec: ARCH-025
    fn a_bad_cursor_is_params_invalid() {
        for bad in ["", "x", "-1", "1.5"] {
            let e = offset_of(Some(bad), "trash.list", "t_1").unwrap_err();
            assert_eq!(e.code, "params.invalid", "{bad:?}");
            assert!(e.message.contains("trash.list"), "{}", e.message);
        }
        assert_eq!(offset_of(None, "trash.list", "t").unwrap(), 0);
        assert_eq!(offset_of(Some("12"), "trash.list", "t").unwrap(), 12);
    }
}
