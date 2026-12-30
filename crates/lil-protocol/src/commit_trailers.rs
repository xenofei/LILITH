//! The trailer lines of a commit message (QA-114, QA-122; PDF-R2, PDF-R12; Appendix M "Commit
//! trailers"), one reading for both readers: `lil dev fix-check` (`lil-cli`) and the build's
//! claims (`lil-core`'s `build.rs`, which includes this file by path, so it names nothing outside
//! `std`).
//!
//! Every line of the message shaped `<Key>: <value>` for one of [`KEYS`], the key at the line's
//! start in any letter case, is read wherever it stands, not only in git's trailer block (the
//! last paragraph): agents' commits end with a `Co-Authored-By` paragraph, and a `Fixes:` line
//! followed by prose still counts.

/// The keys read from a commit message.
pub const KEYS: [&str; 4] = ["Fixes", "Regression-test", "Detector", "No-detector"];

/// `F-` and 6 lowercase hex digits (QA-113).
pub fn is_finding_id(v: &str) -> bool {
    v.strip_prefix("F-")
        .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// Every line of `body` shaped `<Key>: <value>` for one of [`KEYS`] (module docs):
/// `(key as in KEYS, value trimmed)`, in order.
pub fn message_trailers(body: &str) -> Vec<(String, String)> {
    body.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            let key = KEYS.iter().find(|k| k.eq_ignore_ascii_case(key))?;
            Some((key.to_string(), value.trim().to_string()))
        })
        .collect()
}

/// The finding ids of `body`'s `Fixes:` lines, in order; a value that is no finding id is
/// skipped.
pub fn fixes_in_message(body: &str) -> Vec<String> {
    message_trailers(body)
        .into_iter()
        .filter(|(key, value)| key == "Fixes" && is_finding_id(value))
        .map(|(_, value)| value)
        .collect()
}
