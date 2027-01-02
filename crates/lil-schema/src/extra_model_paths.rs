//! ComfyUI's extra model paths file (`extra_model_paths.yaml`, and each file of
//! `--extra-model-paths-config`; CORE-130, PFP-R15), read as ComfyUI reads it:
//!
//! ```yaml
//! comfyui:                      # a section; its name says nothing
//!     base_path: D:\shared      # optional: the folders below count from it
//!     is_default: true          # optional: they come before ComfyUI's own
//!     checkpoints: models/checkpoints
//!     loras: |                  # one folder a line
//!         models/loras
//!         models/more_loras
//! ```
//!
//! Sections, keys and lines keep their order, and of two equal keys the later value counts, at
//! the place of the first. A scalar is text, or not, as in YAML 1.1, which ComfyUI's parser
//! follows (`no` is false; `"no"` is text).
//!
//! A file on which ComfyUI's own start fails is refused whole: not YAML, empty, a list, a
//! folder that isn't text. So are a few it would take, since nobody writes them there and a
//! wrong guess would name wrong folders: a key that is a number, a merge key (`<<`), a tag. The
//! file is somebody else's: at most two mappings stand in each other, an anchor's value is
//! shared and not copied, and the folders it names are at most [`MAX_BYTES`] of text.
//!
//! What the paths mean (`~`, variables, relative ones) is the reader's business.

use std::collections::HashMap;
use std::rc::Rc;
use std::str::Chars;

use yaml_rust2::Yaml;
use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

/// The largest file read; the folders a file names are no more text than that either.
pub const MAX_BYTES: usize = 256 * 1024;

/// One section of the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtraSection {
    /// `base_path` as written.
    pub base_path: Option<String>,
    pub is_default: bool,
    /// `(key, folder)`, both as written, one entry for each line that isn't empty.
    pub folders: Vec<(String, String)>,
}

/// A mapping's keys and values, in order.
type Entries = Vec<(Rc<str>, Node)>;

/// A value of the file. Text and mappings are shared, so an alias costs nothing.
#[derive(Clone)]
enum Node {
    Null,
    /// A boolean or a number: whether Python takes it for true.
    Flag(bool),
    Text(Rc<str>),
    Map(Rc<Entries>),
}

struct Reader<'a> {
    parser: Parser<Chars<'a>>,
    /// The finished values that have an anchor, by its id.
    anchors: HashMap<usize, Node>,
}

/// The sections of the file `text`, in order; one without a value is left out.
///
/// # Errors
/// Why the file can't be read (module docs).
pub fn read_extra_model_paths(text: &str) -> Result<Vec<ExtraSection>, String> {
    if text.len() > MAX_BYTES {
        return Err(format!("it is larger than {} KiB", MAX_BYTES / 1024));
    }
    // As Python opens a text file.
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut reader = Reader {
        parser: Parser::new_from_str(&text),
        anchors: HashMap::new(),
    };
    let mut left = MAX_BYTES;
    let mut sections = Vec::new();
    for (_, section) in reader.document()?.iter() {
        match section {
            Node::Null => {}
            Node::Map(entries) => sections.push(section_of(entries, &mut left)?),
            _ => return Err("a section isn't a mapping".to_string()),
        }
    }
    Ok(sections)
}

/// The section with these entries; its folders are taken off the `left` bytes.
fn section_of(entries: &[(Rc<str>, Node)], left: &mut usize) -> Result<ExtraSection, String> {
    let mut section = ExtraSection::default();
    for (key, value) in entries {
        match (&**key, value) {
            ("base_path", Node::Text(path)) => section.base_path = Some(path.to_string()),
            ("is_default", Node::Null) => {}
            ("is_default", Node::Flag(on)) => section.is_default = *on,
            ("is_default", Node::Text(text)) => section.is_default = !text.is_empty(),
            (_, Node::Text(lines)) => {
                for line in lines.split('\n').filter(|line| !line.is_empty()) {
                    *left = left
                        .checked_sub(key.len() + line.len())
                        .ok_or("it names too many folders")?;
                    section.folders.push((key.to_string(), line.to_string()));
                }
            }
            _ => return Err(format!("the value of {key:?} isn't text")),
        }
    }
    Ok(section)
}

impl Reader<'_> {
    fn next(&mut self) -> Result<Event, String> {
        self.parser
            .next_token()
            .map(|(event, _)| event)
            .map_err(|e| format!("it isn't YAML: {e}"))
    }

    /// The mapping that is the whole file.
    fn document(&mut self) -> Result<Rc<Entries>, String> {
        let mut event = self.next()?;
        if event == Event::StreamStart {
            event = self.next()?;
        }
        if event != Event::DocumentStart {
            return Err("it holds nothing".to_string());
        }
        let first = self.next()?;
        let Node::Map(sections) = self.node(first, 0)? else {
            return Err("it isn't a mapping of sections".to_string());
        };
        if self.next()? != Event::DocumentEnd || self.next()? != Event::StreamEnd {
            return Err("it holds more than one document".to_string());
        }
        Ok(sections)
    }

    /// The value that starts with `event`, `depth` mappings down.
    fn node(&mut self, event: Event, depth: usize) -> Result<Node, String> {
        let (node, anchor) = match event {
            Event::Alias(id) => {
                return self
                    .anchors
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| "a value holds itself".to_string());
            }
            Event::Scalar(text, style, anchor, None) => (scalar(&text, style), anchor),
            Event::MappingStart(anchor, None) if depth < 2 => (self.mapping(depth + 1)?, anchor),
            Event::MappingStart(_, None) => return Err("a folder is a mapping".to_string()),
            Event::SequenceStart(..) => return Err("it holds a list".to_string()),
            _ => return Err("it holds a tag".to_string()),
        };
        // 0: no anchor.
        if anchor != 0 {
            self.anchors.insert(anchor, node.clone());
        }
        Ok(node)
    }

    /// The rest of a mapping whose start was read.
    fn mapping(&mut self, depth: usize) -> Result<Node, String> {
        let mut entries = Entries::new();
        let mut places: HashMap<Rc<str>, usize> = HashMap::new();
        loop {
            let event = self.next()?;
            if event == Event::MappingEnd {
                return Ok(Node::Map(Rc::new(entries)));
            }
            if matches!(&event, Event::Scalar(key, TScalarStyle::Plain, ..) if key == "<<") {
                return Err("it holds a merge key".to_string());
            }
            let Node::Text(key) = self.node(event, depth)? else {
                return Err("a key isn't text".to_string());
            };
            let event = self.next()?;
            let value = self.node(event, depth)?;
            if let Some(&place) = places.get(&key) {
                entries[place].1 = value;
            } else {
                places.insert(key.clone(), entries.len());
                entries.push((key, value));
            }
        }
    }
}

/// A scalar's value (module docs).
fn scalar(text: &str, style: TScalarStyle) -> Node {
    if style != TScalarStyle::Plain {
        return Node::Text(text.into());
    }
    match text {
        "" | "~" | "null" | "Null" | "NULL" => Node::Null,
        "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => Node::Flag(true),
        "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => {
            Node::Flag(false)
        }
        _ => match Yaml::from_str(text) {
            Yaml::Integer(n) => Node::Flag(n != 0),
            Yaml::Real(n) => Node::Flag(n.parse::<f64>() != Ok(0.0)),
            _ => Node::Text(text.into()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<ExtraSection> {
        read_extra_model_paths(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    fn folders(section: &ExtraSection) -> Vec<(&str, &str)> {
        section
            .folders
            .iter()
            .map(|(k, f)| (k.as_str(), f.as_str()))
            .collect()
    }

    /// The order in the file is the order ComfyUI adds the folders in.
    #[test] // spec: CORE-130
    fn sections_keys_and_lines_keep_their_order() {
        let text = "\u{feff}# mine\r\nz:\r\n    loras: |\r\n        two\r\n\r\n        one\r\n    \
                    checkpoints: C:\\sd\\ck\r\n    base_path: D:/shared\r\nempty:\r\n\
                    a:\r\n    vae: 'v'\r\n    loras: x\r\n    vae: last\r\n";
        let got = read(text);
        assert_eq!(got.len(), 2, "a section without a value is skipped");
        assert_eq!(got[0].base_path.as_deref(), Some("D:/shared"));
        assert_eq!(
            folders(&got[0]),
            [
                ("loras", "two"),
                ("loras", "one"),
                ("checkpoints", r"C:\sd\ck")
            ]
        );
        assert_eq!(got[1].base_path, None);
        assert_eq!(
            folders(&got[1]),
            [("vae", "last"), ("loras", "x")],
            "of two equal keys the later value, at the first one's place"
        );
    }

    /// `is_default` is what Python takes for true, on YAML 1.1's words.
    #[test] // spec: CORE-130
    fn is_default_follows_yaml_1_1_and_python() {
        for (value, on) in [
            ("true", true),
            ("yes", true),
            ("On", true),
            ("1", true),
            ("\"no\"", true),
            ("maybe", true),
            ("false", false),
            ("no", false),
            ("off", false),
            ("0", false),
            ("\"\"", false),
            ("", false),
        ] {
            let got = read(&format!("a:\n  loras: x\n  is_default: {value}\n"));
            assert_eq!(got[0].is_default, on, "{value:?}");
        }
    }

    #[test] // spec: CORE-130
    fn an_anchor_is_read_where_it_is_used() {
        let got = read("a: &all\n  base_path: &here D:/x\n  loras: l\nb: *all\nc:\n  vae: *here\n");
        assert_eq!(got[0], got[1]);
        assert_eq!(folders(&got[2]), [("vae", "D:/x")]);
    }

    /// Each of these is refused whole, and none takes long or ends the process.
    #[test] // spec: CORE-130
    fn a_strange_file_is_refused() {
        let line = "x".repeat(1000);
        let copies = format!(
            "a: &a\n  loras: {line}\n{}",
            (0..1000).fold(String::new(), |all, n| all + &format!("s{n}: *a\n"))
        );
        for (what, text) in [
            ("empty", String::new()),
            ("only a comment", "# nothing\n".to_string()),
            ("text", "hello".to_string()),
            ("a list", "- loras: x\n".to_string()),
            ("a list of folders", "a:\n  loras: [x, y]\n".to_string()),
            ("a section that is text", "a: b\n".to_string()),
            ("a number as a section", "1:\n  loras: x\n".to_string()),
            ("a number as a kind", "a:\n  1: x\n".to_string()),
            ("a number as a folder", "a:\n  loras: 1\n".to_string()),
            ("no folder", "a:\n  loras:\n".to_string()),
            ("no base path", "a:\n  base_path:\n  loras: x\n".to_string()),
            ("too deep", "a:\n  loras:\n    b: x\n".to_string()),
            (
                "a merge key",
                "a: &a\n  loras: x\nb:\n  <<: *a\n".to_string(),
            ),
            ("a tag", "a:\n  loras: !!str x\n".to_string()),
            ("not closed", "a: {loras: x\n".to_string()),
            (
                "two documents",
                "a:\n  loras: x\n---\nb:\n  vae: y\n".to_string(),
            ),
            ("a section in itself", "a: &a\n  loras: *a\n".to_string()),
            ("an unknown anchor", "a: *b\n".to_string()),
            ("many copies of one section", copies),
            ("very deep lists", "[".repeat(200_000)),
            ("very deep mappings", "{a: ".repeat(60_000)),
            ("very large", format!("# {}\n", "x".repeat(MAX_BYTES))),
        ] {
            assert!(read_extra_model_paths(&text).is_err(), "{what}");
        }
    }
}
