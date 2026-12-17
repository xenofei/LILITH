//! The change the Point and note panel shows (QA-096; P4e-R13; Appendix K, "In the app"): the
//! code that will run, read whole from git each time it is shown, with every hidden character
//! shown by its code.
//!
//! No code the model wrote runs before the owner has read the change, so what the owner reads is
//! exactly the change: `git diff` of the note's `build.commit` and the commit the runner recorded
//! ([`VIEW_DIFF`]), with the runner's pinned config. It is never `run/diff.patch` and never goes
//! through the scrub (the scrub stays for what reaches the model, the logs and anything that
//! leaves the PC); it is only displayed. Control and format characters, which could hide code or
//! reorder how it reads, are shown as `⟨U+XXXX⟩` ([`visible`]). A change larger than
//! [`CHANGE_VIEW_MAX`] is never shown in part: the runner escalates such a run, and the view says
//! it is too large.

use std::path::Path;

use crate::limits::{CHANGE_VIEW_MAX, Escalate};
use crate::runner::{RunnerPaths, reading_git};
use crate::{NoteError, NoteId, Store};

/// The diff the panel shows, before its two commits (the runner checks the size of the staged
/// change with `--cached` and the note's commit): no external diff or text conversion runs, no
/// colour codes, a renamed file shown whole, and every file as text.
pub const VIEW_DIFF: [&str; 6] = [
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-renames",
    "--text",
];

/// A change as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeView {
    /// The whole diff, each hidden character shown by its code.
    pub text: String,
    /// Whether it holds any hidden or direction-changing character.
    pub hidden: bool,
}

/// Whether `c` is shown by its code: a control character (Unicode category Cc) other than tab
/// and line feed, a format character (Cf: the bidi controls, zero-width characters and the soft
/// hyphen among them), or a character that looks blank or like nothing ([`is_blank_looking`]).
pub fn is_hidden(c: char) -> bool {
    let cc = matches!(c, '\u{0}'..='\u{1F}' | '\u{7F}'..='\u{9F}') && c != '\t' && c != '\n';
    cc || is_format(c) || is_blank_looking(c)
}

/// The line and paragraph separators (Zl, Zp), the Hangul fillers and the variation selectors.
fn is_blank_looking(c: char) -> bool {
    matches!(
        c,
        '\u{2028}'
            | '\u{2029}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{3164}'
            | '\u{FFA0}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

/// Unicode's format characters (General_Category Cf, Unicode 16.0).
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{600}'..='\u{605}'
            | '\u{61C}'
            | '\u{6DD}'
            | '\u{70F}'
            | '\u{890}'..='\u{891}'
            | '\u{8E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

/// `raw` as the panel shows it: each hidden character ([`is_hidden`]) as `⟨U+XXXX⟩`, everything
/// else as it is.
pub fn visible(raw: &str) -> ChangeView {
    let mut text = String::with_capacity(raw.len());
    let mut hidden = false;
    for c in raw.chars() {
        if is_hidden(c) {
            hidden = true;
            text.push_str(&format!("\u{27E8}U+{:04X}\u{27E9}", u32::from(c)));
        } else {
            text.push(c);
        }
    }
    ChangeView { text, hidden }
}

/// Whether `commit` is a commit id of `min` to 40 hex digits (so never an option git reads).
fn is_commit(commit: &str, min: usize) -> bool {
    (min..=40).contains(&commit.len()) && commit.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The change of the note `id` as the panel shows it, read now from git in `checkout` (the
/// checkout the note runner works on): the note's `build.commit` to the commit in its
/// `commit.json`, which must be one commit on that build (as `land` takes it: a build commit a
/// run moved would hide part of the change). Why it can't be shown, in words: no change
/// recorded, not one commit on its build, git failed, or larger than [`CHANGE_VIEW_MAX`] (never
/// shown in part).
pub fn change_view(
    store: &Store,
    id: &NoteId,
    checkout: &Path,
) -> std::result::Result<ChangeView, String> {
    let (note, _) = store.get(id).map_err(|e| e.to_string())?;
    let Some(commit) = store.commit(id).filter(|c| is_commit(c, 40)) else {
        return Err("The runner has recorded no change for this note.".into());
    };
    let Some(base) = note.build.commit.filter(|c| is_commit(c, 7)) else {
        return Err("This note has no build commit to compare its change with.".into());
    };
    let git = reading_git(&RunnerPaths::of(store.dir()));
    let unread = |e: NoteError| format!("The change can't be read: {e}");
    let head_of = |rev: &str| {
        git.run(
            checkout,
            &["rev-parse", "--verify", "--quiet", "--end-of-options", rev],
        )
        .map(|out| out.trim().to_string())
    };
    let base_head = head_of(&format!("{base}^{{commit}}")).map_err(unread)?;
    let parent = head_of(&format!("{commit}^")).map_err(unread)?;
    if parent != base_head {
        return Err(format!(
            "This change isn't one commit on its build {base}, so it can't be shown whole."
        ));
    }
    let mut args = VIEW_DIFF.to_vec();
    args.extend([base_head.as_str(), commit.as_str()]);
    let raw = git.run(checkout, &args).map_err(unread)?;
    let view = visible(&raw);
    if view.text.len() > CHANGE_VIEW_MAX {
        let mut words = Escalate::TooLargeToRead(view.text.len()).to_string();
        if let Some(first) = words.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        return Err(format!("{words}."));
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-096
    fn hidden_characters_are_shown_by_their_code() {
        let view = visible("a\u{202E}b\tc\nd\u{200B}e\u{0}\r\u{7F}\u{FEFF}\u{E0041}");
        assert_eq!(
            view.text,
            "a\u{27E8}U+202E\u{27E9}b\tc\nd\u{27E8}U+200B\u{27E9}e\u{27E8}U+0000\u{27E9}\
             \u{27E8}U+000D\u{27E9}\u{27E8}U+007F\u{27E9}\u{27E8}U+FEFF\u{27E9}\
             \u{27E8}U+E0041\u{27E9}"
        );
        assert!(view.hidden);
        // Line and paragraph separators (Zl, Zp), the soft hyphen, the Hangul fillers and the
        // variation selectors (each range's ends) look blank or like nothing: shown by code too.
        for c in [
            '\u{2028}',
            '\u{2029}',
            '\u{AD}',
            '\u{115F}',
            '\u{1160}',
            '\u{3164}',
            '\u{FFA0}',
            '\u{FE00}',
            '\u{FE0F}',
            '\u{E0100}',
            '\u{E01EF}',
        ] {
            let view = visible(&format!("a{c}b"));
            let code = format!("a\u{27E8}U+{:04X}\u{27E9}b", u32::from(c));
            assert_eq!(view.text, code, "U+{:04X}", u32::from(c));
            assert!(view.hidden, "U+{:04X}", u32::from(c));
        }
        // Their neighbours are letters and punctuation, and stay as they are.
        for c in [
            '\u{2027}', '\u{115E}', '\u{1161}', '\u{3165}', '\u{FFA1}', '\u{FE10}',
        ] {
            assert!(!is_hidden(c), "U+{:04X}", u32::from(c));
        }
        // Letters, symbols and spaces of any script stay as they are.
        let plain = "Item { text: \"caf\u{E9} \u{203A} \u{4E2D} \u{1F600}\" }\n\t// \u{A0}x\n";
        assert_eq!(
            visible(plain),
            ChangeView {
                text: plain.into(),
                hidden: false
            }
        );
    }

    #[test] // spec: QA-096
    fn the_format_characters_are_unicodes_cf() {
        // Each range's ends, and a character either side of a range.
        for c in [
            '\u{AD}',
            '\u{600}',
            '\u{605}',
            '\u{61C}',
            '\u{6DD}',
            '\u{70F}',
            '\u{890}',
            '\u{891}',
            '\u{8E2}',
            '\u{180E}',
            '\u{200B}',
            '\u{200F}',
            '\u{202A}',
            '\u{202E}',
            '\u{2060}',
            '\u{2064}',
            '\u{2066}',
            '\u{206F}',
            '\u{FEFF}',
            '\u{FFF9}',
            '\u{FFFB}',
            '\u{110BD}',
            '\u{110CD}',
            '\u{13430}',
            '\u{1343F}',
            '\u{1BCA0}',
            '\u{1BCA3}',
            '\u{1D173}',
            '\u{1D17A}',
            '\u{E0001}',
            '\u{E0020}',
            '\u{E007F}',
        ] {
            assert!(is_hidden(c), "{:04X}", u32::from(c));
        }
        for c in [
            '\t',
            '\n',
            ' ',
            '\u{A0}',
            '\u{606}',
            '\u{200A}',
            '\u{2010}',
            '\u{2065}',
            '\u{FFFC}',
            '\u{E0080}',
        ] {
            assert!(!is_hidden(c), "{:04X}", u32::from(c));
        }
    }
}
