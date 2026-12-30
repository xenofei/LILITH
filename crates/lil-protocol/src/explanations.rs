//! Explanation pages (QA-111, PDF-R13): one plain page per error code, in `explanations.toml`,
//! with three parts: what happened, why it matters and what to do. They ship with the suite and
//! are read with no network. The wording rules (Appendix M) are checked on every page by a test.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

/// The pages, compiled in.
const TEXT: &str = include_str!("explanations.toml");

/// One code's page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// What happened.
    pub happened: String,
    /// Why it matters.
    pub matters: String,
    /// What to do.
    pub todo: String,
}

static PAGES: LazyLock<BTreeMap<String, Page>> = LazyLock::new(|| {
    pages(TEXT).unwrap_or_else(|e| panic!("explanations.toml can't be read: {e}"))
});

/// The pages of an explanations file's text, by code: one table per code, its name the code
/// quoted (`["store.busy"]`), each with the strings `happened`, `matters` and `todo`.
///
/// # Errors
/// Text that isn't TOML, or a table without exactly those three strings.
pub fn pages(text: &str) -> Result<BTreeMap<String, Page>, toml::de::Error> {
    toml::from_str(text)
}

/// `code`'s page, or `None` when `explanations.toml` has none.
pub fn page(code: &str) -> Option<&'static Page> {
    PAGES.get(code)
}

/// Every page, by code.
pub fn all() -> &'static BTreeMap<String, Page> {
    &PAGES
}
