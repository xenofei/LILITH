//! How a text of the graph may stand in a message of ComfyUI's, so that it can be found there and
//! hidden ([`super::errors::without_texts`]).

use std::fmt::Write as _;

use serde_json::Value;

/// The forms of `text`, each once: as it is; as JSON has it, also in ASCII only; and as Python's
/// `repr` writes it, which leaves `"` alone and escapes `'` only in a text that has both.
pub(super) fn written(text: &str) -> Vec<String> {
    let json = Value::from(text).to_string();
    let json = &json[1..json.len() - 1];
    let repr = python_repr(text);
    let mut forms = vec![
        text.to_string(),
        json.to_string(),
        in_ascii(json),
        repr.replace('\'', r"\'"),
        repr,
    ];
    forms.sort();
    forms.dedup();
    forms
}

/// `json` as Python's `json.dumps` writes it by default: `\uXXXX` for each UTF-16 unit of a
/// character outside ASCII, and for DEL.
fn in_ascii(json: &str) -> String {
    let mut out = String::new();
    for c in json.chars() {
        if c < '\x7f' {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            let _ = write!(out, r"\u{unit:04x}");
        }
    }
    out
}

/// `text` as Python's `repr` writes it, without the quotes around it and with every quote as it is.
fn python_repr(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let _ = match (c, u32::from(c)) {
            ('\\', _) => write!(out, r"\\"),
            ('\n', _) => write!(out, r"\n"),
            ('\r', _) => write!(out, r"\r"),
            ('\t', _) => write!(out, r"\t"),
            (_, _) if printable(c) => write!(out, "{c}"),
            (_, code @ ..=0xff) => write!(out, r"\x{code:02x}"),
            (_, code @ ..=0xffff) => write!(out, r"\u{code:04x}"),
            (_, code) => write!(out, r"\U{code:08x}"),
        };
    }
    out
}

/// Whether Python writes `c` as it is. It escapes the control and format characters, every space
/// but U+0020, and the private and unassigned ones. The standard library has no table of these, so
/// the format characters that come with a pasted text are listed here. The rare ones are left out,
/// and so are the private and unassigned ones.
fn printable(c: char) -> bool {
    let format = matches!(c,
        '\u{ad}' // soft hyphen
        | '\u{61c}' | '\u{200b}'..='\u{200f}' // zero width, joiners, direction marks
        | '\u{202a}'..='\u{202e}' // direction
        | '\u{2060}'..='\u{206f}' // word joiner, invisible operators, direction
        | '\u{feff}' // byte order mark
        | '\u{e0000}'..='\u{e007f}' // tags, as in some flags
    );
    c == ' ' || !(format || c.is_control() || c.is_whitespace())
}
