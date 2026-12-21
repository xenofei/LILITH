//! Point and note's capture (QA-093; Appendix K), Qt-free: a finished pick becomes a saved draft.
//! The bridge's `NotesBridge` (`qt/notes_bridge.rs`) serves it to QML.
//!
//! [`capture`] takes `describeItem`'s maps of the pointed parts (camelCase, `LilShim`), the
//! shell's `noteContext()`, the note's kind, the newest event-log rows, the app log's tail and the
//! build stamp, and:
//! - makes `note.json`'s picks (snake_case): sources mapped to repo-relative paths (P4e-R4,
//!   [`lil_notes::repo_path`]), `props.selectedText` moved to `selected_text`, the windows
//!   numbered 1, 2… in the order their parts were pointed at;
//! - puts every string read from the app through ARCH-121's substitution ([`Scrubber`]):
//!   labels, visible and selected text, `props` strings, the context, the event-log rows, the
//!   diagnostics rows and the app-log lines. The owner's text ([`save`]) is never touched;
//! - saves the draft through `lil-notes` (the store makes the note's folder), then has each
//!   window grabbed into it ([`Grabber`]: `LilShim.grabWindow` writes `window-<n>.png`, each
//!   crop `pick-<n>.png` and gives the window's `picture_rects`), then saves it again.
//!
//! A capture that fails in part (a window gone, a grab error, a store error) still gives the note:
//! `capture_failed` is `true`, what was captured is kept, and the text saved later is never lost
//! ([`save`] works on the caller's copy, so a note the store refused is saved once it can be).
//! Pictures are kept as they are, whatever they show (OD-3): nothing here looks at them.
//!
//! `recent` holds the newest [`EVENTS`] event-log rows, [`EVENTS_BROKEN`] for `broken`; the
//! newest [`DIAGNOSTICS`] rows of `diagnostics.recent` ([`add_diagnostics`], when its answer
//! comes); and for `broken` only the last [`LOG_LINES`] lines of today's app log ([`log_tail`]).
//!
//! A note of a build with no source stamp is always big (QA-097): [`capture`] suggests it and
//! [`save`] keeps it, whatever size the panel asks for.
//!
//! "Resend with pictures masked" blacks out each window's `picture_rects` in a copy of its
//! picture, and in each crop as far as they fall inside it ([`mask_plan`]).

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use lil_notes::{
    BuildStamp, Kind, Note, NoteError, NoteId, Pick, Recent, RectPx, Scrubber, Size, SourceLoc,
    Store, WindowShot,
};
use serde_json::{Map, Value, json};

/// The event-log rows a note keeps (Appendix K's Recent).
pub const EVENTS: usize = 50;
/// The event-log rows a `broken` note keeps.
pub const EVENTS_BROKEN: usize = 200;
/// The `diagnostics.recent` rows a note keeps.
pub const DIAGNOSTICS: usize = 20;
/// The app-log lines a `broken` note keeps.
pub const LOG_LINES: usize = 200;
/// How much of the app log's end is read for its last lines.
const LOG_TAIL_BYTES: u64 = 512 * 1024;

/// One window to grab: `describeItem`'s `windowId`, its number in the note (`window-<n>.png`)
/// and the crop of each of its pointed parts (`pick-<n>.png`, the rect in device pixels).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowAsk {
    pub window_id: i64,
    pub n: u32,
    pub crops: Vec<(u32, RectPx)>,
}

/// What a grab wrote: the window's file, each crop's file by pick number, and the rects of the
/// pictures the window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grabbed {
    pub file: String,
    pub crops: Vec<(u32, String)>,
    pub picture_rects: Vec<RectPx>,
}

/// Takes a window's picture and its crops into the note's folder (`LilShim.grabWindow`).
pub trait Grabber {
    /// Why it failed, in words, on an error.
    fn grab(&mut self, folder: &Path, ask: &WindowAsk) -> Result<Grabbed, String>;
}

/// What [`capture`] is given.
pub struct Input<'a> {
    /// `describeItem`'s maps (or the picker's Region picks), in the order pointed at.
    pub picks: &'a Value,
    /// `ShellWindow.noteContext()`.
    pub context: &'a Value,
    pub kind: Kind,
    /// The event log's rows, oldest first.
    pub events: &'a [Value],
    /// Today's app log's last lines, for `broken` (`None` when it wasn't read).
    pub log: Option<Vec<String>>,
    pub build: BuildStamp,
    /// The app, such as `lil-image`.
    pub app: &'a str,
    pub now_utc: String,
}

/// One picture of a masked resend: `src` copied to `dst` with `rects` blacked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskJob {
    pub src: String,
    pub dst: String,
    pub rects: Vec<RectPx>,
}

/// The note made from `input`, saved as a draft in `store` with its pictures (module docs).
/// Always a note: `capture_failed` says whether any of it failed.
pub fn capture(
    store: &Store,
    id: NoteId,
    input: Input<'_>,
    scrub: &Scrubber,
    grabber: &mut dyn Grabber,
) -> Note {
    let (picks, asks) = picks(input.picks, scrub);
    let (size, reason) = sized(picks.len(), input.kind, &input.build);
    let mut note = Note {
        schema: Note::SCHEMA,
        id,
        created_utc: input.now_utc,
        sent_utc: None,
        app: input.app.to_string(),
        kind: input.kind,
        size,
        size_reason: reason.to_string(),
        text: String::new(),
        picks,
        windows: Vec::new(),
        context: context(input.context, scrub),
        recent: recent(input.kind, input.events, input.log, scrub),
        build: input.build,
        // Until the pictures are in: a capture cut short says so.
        capture_failed: true,
    };
    if let Err(e) = store.save_draft(&note) {
        tracing::warn!(error = %e, "a note's draft couldn't be saved: no pictures taken");
        return note;
    }
    let folder = store.dir().join(note.id.as_str());
    let mut failed = false;
    for ask in &asks {
        match grabber.grab(&folder, ask) {
            Ok(grabbed) => {
                for (n, file) in grabbed.crops {
                    if let Some(pick) = note.picks.get_mut(n as usize - 1) {
                        pick.crop = Some(file);
                    }
                }
                note.windows.push(WindowShot {
                    file: grabbed.file,
                    picture_rects: grabbed.picture_rects,
                });
            }
            Err(why) => {
                tracing::warn!(
                    window = ask.n,
                    why,
                    "a window of a note couldn't be grabbed"
                );
                failed = true;
                note.windows.push(WindowShot {
                    file: String::new(),
                    picture_rects: Vec::new(),
                });
            }
        }
    }
    failed |= note.picks.iter().any(|p| p.crop.is_none());
    note.capture_failed = failed;
    if let Err(e) = store.save_draft(&note) {
        tracing::warn!(error = %e, "a note's pictures couldn't be recorded");
        note.capture_failed = true;
    }
    note
}

/// "Save for later" or before "Send": the owner's `text` (as written, never substituted), kind
/// and size into `note`, the caller's copy, then into the store. On a store error the copy keeps
/// them, so a later save writes them. A kind other than `broken` keeps [`EVENTS`] rows and no app
/// log; a note made `broken` after its capture keeps what was captured (the caller may add the
/// log first).
pub fn save(
    store: &Store,
    note: &mut Note,
    text: &str,
    kind: Kind,
    size: Size,
) -> lil_notes::Result<()> {
    note.text = text.to_string();
    note.kind = kind;
    let (suggested, reason) = sized(note.picks.len(), kind, &note.build);
    // An unstamped build makes every note big, whatever the panel asks for (QA-097).
    note.size = if note.build.commit.is_none() {
        suggested
    } else {
        size
    };
    note.size_reason = reason.to_string();
    if kind != Kind::Broken {
        note.recent.log = None;
        let extra = note.recent.events.len().saturating_sub(EVENTS);
        note.recent.events.drain(..extra);
    }
    store.save_draft(note)
}

/// `diagnostics.recent`'s `answer` (the call's result, `{structured: {errors}}`) into the draft:
/// its first [`DIAGNOSTICS`] rows, substituted. A note sent meanwhile is left as it was.
pub fn add_diagnostics(
    store: &Store,
    note: &mut Note,
    answer: &Value,
    scrub: &Scrubber,
) -> lil_notes::Result<()> {
    let rows = answer
        .pointer("/structured/errors")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().take(DIAGNOSTICS).cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let mut updated = note.clone();
    updated.recent.diagnostics = rows;
    updated
        .recent
        .diagnostics
        .iter_mut()
        .for_each(|v| scrub.value(v));
    match store.save_draft(&updated) {
        Ok(()) => {
            *note = updated;
            Ok(())
        }
        Err(NoteError::Locked(_)) => Ok(()),
        Err(e) => Err(e),
    }
}

/// `describeItem`'s maps as note.json's picks, and the windows to grab (module docs).
fn picks(described: &Value, scrub: &Scrubber) -> (Vec<Pick>, Vec<WindowAsk>) {
    let mut asks: Vec<WindowAsk> = Vec::new();
    let mut picks = Vec::new();
    for (i, d) in described.as_array().into_iter().flatten().enumerate() {
        let number = u32::try_from(i + 1).unwrap_or(u32::MAX);
        let window_id = d["windowId"].as_i64().unwrap_or(0);
        let n = match asks.iter().position(|a| a.window_id == window_id) {
            Some(at) => at,
            None => {
                asks.push(WindowAsk {
                    window_id,
                    n: u32::try_from(asks.len() + 1).unwrap_or(u32::MAX),
                    crops: Vec::new(),
                });
                asks.len() - 1
            }
        };
        let rect = rect(&d["rect"]);
        asks[n].crops.push((number, rect));
        let chain: Vec<SourceLoc> = d["chain"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| source(c, c["qmlType"].as_str().unwrap_or_default()))
            .collect();
        let qml_type = text(&d["qmlType"]).unwrap_or_default();
        // The source is the chain's first entry, the part's own or its nearest ancestor's.
        let source_type = chain
            .first()
            .map_or(qml_type.as_str(), |c| c.qml_type.as_str())
            .to_string();
        let mut props = d["props"].as_object().cloned().unwrap_or_default();
        let selected = props.remove("selectedText");
        let mut props = Value::Object(props);
        scrub.value(&mut props);
        let scrubbed = |v: &Value| text(v).map(|s| scrub.text(&s));
        picks.push(Pick {
            label_path: d["labelPath"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|s| scrub.text(s))
                .collect(),
            qml_type: scrub.text(&qml_type),
            object_name: scrubbed(&d["objectName"]),
            note_name: scrubbed(&d["noteName"]),
            source: source(&d["source"], &source_type),
            chain,
            rect,
            window: asks[n].n,
            visible_text: scrubbed(&d["visibleText"]),
            selected_text: selected.as_ref().and_then(scrubbed),
            props: match props {
                Value::Object(map) => map,
                _ => Map::new(),
            },
            crop: None,
        });
    }
    (picks, asks)
}

/// A non-empty string.
fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn rect(v: &Value) -> RectPx {
    let int = |k: &str| v[k].as_f64().unwrap_or(0.0).round();
    let size = |k: &str| int(k).clamp(0.0, f64::from(u32::MAX)) as u32;
    RectPx {
        x: int("x").clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
        y: int("y").clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
        width: size("width"),
        height: size("height"),
    }
}

/// `{url, line, column}` as a SourceLoc mapped by P4e-R4; `None` for null.
fn source(v: &Value, qml_type: &str) -> Option<SourceLoc> {
    let url = v["url"].as_str()?;
    let mut loc = lil_notes::repo_path(url);
    let number = |k: &str| {
        v[k].as_u64()
            .filter(|n| *n > 0)
            .and_then(|n| u32::try_from(n).ok())
    };
    loc.line = number("line");
    loc.column = number("column");
    loc.qml_type = qml_type.to_string();
    Some(loc)
}

/// `noteContext()` (camelCase) as Appendix K's Context, every string substituted.
fn context(v: &Value, scrub: &Scrubber) -> Value {
    let or_null = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    let selection = match v.get("selection") {
        Some(Value::Object(s)) => json!({
            "asset_id": s.get("assetId").cloned().unwrap_or(Value::Null),
            "version": s.get("version").cloned().unwrap_or(Value::Null),
        }),
        _ => Value::Null,
    };
    let mut context = json!({
        "visible_panels": v.get("visiblePanels").filter(|p| p.is_array()).cloned()
            .unwrap_or_else(|| json!([])),
        "workspace_id": or_null("workspaceId"),
        "selection": selection,
        "review_view": or_null("reviewView"),
        "filter": or_null("filter"),
        "theme": v.get("theme").cloned().unwrap_or_else(|| json!("")),
        "window": or_null("window"),
    });
    scrub.value(&mut context);
    context
}

/// What happened just before: the newest event-log rows (oldest first), and the app log's last
/// lines for `broken` (empty when there was none). Diagnostics come later ([`add_diagnostics`]).
pub fn recent(kind: Kind, events: &[Value], log: Option<Vec<String>>, scrub: &Scrubber) -> Recent {
    let keep = if kind == Kind::Broken {
        EVENTS_BROKEN
    } else {
        EVENTS
    };
    let mut events = events[events.len().saturating_sub(keep)..].to_vec();
    events.iter_mut().for_each(|v| scrub.value(v));
    let log = (kind == Kind::Broken).then(|| {
        let lines = log.unwrap_or_default();
        lines[lines.len().saturating_sub(LOG_LINES)..]
            .iter()
            .map(|l| scrub.text(l))
            .collect()
    });
    Recent {
        events,
        diagnostics: Vec::new(),
        log,
    }
}

/// The masked resend's pictures (module docs): each window that has a picture, with its
/// `picture_rects`; each crop, with the parts of its window's rects that fall inside it, moved to
/// the crop's own corner. A picture that wasn't taken is left out.
pub fn mask_plan(note: &Note) -> Vec<MaskJob> {
    let mut jobs = Vec::new();
    for shot in note.windows.iter().filter(|w| !w.file.is_empty()) {
        jobs.push(MaskJob {
            src: shot.file.clone(),
            dst: masked_name(&shot.file),
            rects: shot.picture_rects.clone(),
        });
    }
    for pick in &note.picks {
        let (Some(crop), Some(shot)) = (
            pick.crop.as_deref(),
            note.windows.get(pick.window as usize - 1),
        ) else {
            continue;
        };
        let cut = in_window(&pick.rect);
        let rects = shot
            .picture_rects
            .iter()
            .filter_map(|r| inside(r, &cut))
            .collect();
        jobs.push(MaskJob {
            src: crop.to_string(),
            dst: masked_name(crop),
            rects,
        });
    }
    jobs
}

/// `pick` cut to its window, as the shim cuts its crop: the window starts at (0, 0). Its right
/// and bottom edges don't move a crop's mask, as every picture rect lies inside the window.
fn in_window(pick: &RectPx) -> RectPx {
    let cut = |at: i32, size: u32| (at.max(0), size.saturating_sub(at.min(0).unsigned_abs()));
    let (x, width) = cut(pick.x, pick.width);
    let (y, height) = cut(pick.y, pick.height);
    RectPx {
        x,
        y,
        width,
        height,
    }
}

/// The part of `r` inside `crop`, relative to `crop`'s corner; `None` when nothing of it is.
fn inside(r: &RectPx, crop: &RectPx) -> Option<RectPx> {
    let right = |x: i32, w: u32| i64::from(x) + i64::from(w);
    let left = i64::from(r.x.max(crop.x));
    let top = i64::from(r.y.max(crop.y));
    let end_x = right(r.x, r.width).min(right(crop.x, crop.width));
    let end_y = right(r.y, r.height).min(right(crop.y, crop.height));
    (end_x > left && end_y > top).then(|| RectPx {
        x: i32::try_from(left - i64::from(crop.x)).unwrap_or(0),
        y: i32::try_from(top - i64::from(crop.y)).unwrap_or(0),
        width: u32::try_from(end_x - left).unwrap_or(0),
        height: u32::try_from(end_y - top).unwrap_or(0),
    })
}

/// `window-1.png` → `window-1.masked.png` (Appendix K).
pub fn masked_name(file: &str) -> String {
    match file.strip_suffix(".png") {
        Some(stem) => format!("{stem}.masked.png"),
        None => format!("{file}.masked.png"),
    }
}

/// Today's app log, `<logs dir>\<process>.<YYYY-MM-DD>.log`, the date in UTC (ARCH-117).
pub fn app_log_path(logs_dir: &Path, process: &str, unix_secs: i64) -> PathBuf {
    logs_dir.join(format!(
        "{process}.{}.log",
        lil_schema::time::date(unix_secs)
    ))
}

/// The last `lines` lines of the log at `path`, read from its last [`LOG_TAIL_BYTES`] while the
/// app goes on writing it (Rust opens it with read, write and delete sharing, so the writer and
/// the log's rotation are never held up; spike 14, Q4); `None` when it can't be read.
pub fn log_tail(path: &Path, lines: usize) -> Option<Vec<String>> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(LOG_TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(len - start).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut all: Vec<&str> = text.lines().collect();
    if start > 0 && !all.is_empty() {
        // The first line read is cut.
        all.remove(0);
    }
    Some(
        all[all.len().saturating_sub(lines)..]
            .iter()
            .map(|l| l.trim_end_matches('\r').to_string())
            .collect(),
    )
}

/// Why every note of an unstamped build is big (QA-097).
const UNSTAMPED: &str = "This build has no source stamp: every note goes to the orchestrator.";

/// The size of a note of `build` with `picks` pointed parts, with the reason in words: big when
/// the build has no source stamp (QA-097), else [`lil_notes::suggest_size`].
pub fn sized(picks: usize, kind: Kind, build: &BuildStamp) -> (Size, &'static str) {
    if build.commit.is_none() {
        (Size::Big, UNSTAMPED)
    } else {
        lil_notes::suggest_size(picks, kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_notes::State;
    use serde_json::json;

    const HOME: &str = r"C:\Users\Fake";
    const MACHINE_NAME: &str = "PC-SAMPLE";
    const NOW: &str = "2026-12-14T10:00:00Z";

    fn scrubber() -> Scrubber {
        Scrubber::new(
            &lil_notes::Terms {
                profile_dir: Some(HOME.to_string()),
                machine: Some(MACHINE_NAME.to_string()),
                ..lil_notes::Terms::default()
            },
            None,
        )
    }

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("dev-notes"));
        (tmp, store)
    }

    fn build() -> BuildStamp {
        BuildStamp {
            commit: Some("25b76c09a1f3e5d7b9c2e4f6a8b0c1d3e5f7a9b2".into()),
            dirty: false,
            channel: "dev".into(),
            plan_branch: Some("plan-4e".into()),
        }
    }

    /// describeItem's map of one part.
    fn part(window: i64, label: &[&str], text: &str, rect: [i64; 4]) -> Value {
        json!({
            "labelPath": label,
            "qmlType": "LButton",
            "objectName": "saveButton",
            "noteName": "",
            "source": {"url": "qrc:/qt/qml/Lilith/UiKit/qml/shell/TopBar.qml", "line": 42,
                       "column": 9},
            "chain": [
                {"url": "qrc:/qt/qml/Lilith/UiKit/qml/shell/TopBar.qml", "line": 42,
                 "column": 9, "qmlType": "LButton"},
                {"url": "qrc:/qt/qml/Lilith/UiKit/qml/shell/ShellWindow.qml", "line": 300,
                 "column": 5, "qmlType": "TopBar"}
            ],
            "rect": {"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]},
            "windowId": window,
            "visibleText": text,
            "props": {"enabled": true, "visible": true, "text": text}
        })
    }

    /// A grabber that writes nothing and names what it would write; the windows in `gone` fail.
    struct FakeGrabber {
        gone: Vec<i64>,
        asked: Vec<WindowAsk>,
        pictures: Vec<RectPx>,
    }

    impl FakeGrabber {
        fn new(gone: &[i64]) -> Self {
            FakeGrabber {
                gone: gone.to_vec(),
                asked: Vec::new(),
                pictures: vec![RectPx {
                    x: 0,
                    y: 100,
                    width: 400,
                    height: 300,
                }],
            }
        }
    }

    impl Grabber for FakeGrabber {
        fn grab(&mut self, folder: &Path, ask: &WindowAsk) -> Result<Grabbed, String> {
            assert!(folder.is_dir(), "the draft's folder is there before a grab");
            self.asked.push(ask.clone());
            if self.gone.contains(&ask.window_id) {
                return Err("the window is gone".into());
            }
            Ok(Grabbed {
                file: format!("window-{}.png", ask.n),
                crops: ask
                    .crops
                    .iter()
                    .map(|(n, _)| (*n, format!("pick-{n}.png")))
                    .collect(),
                picture_rects: self.pictures.clone(),
            })
        }
    }

    fn input<'a>(
        picks: &'a Value,
        context: &'a Value,
        kind: Kind,
        events: &'a [Value],
    ) -> Input<'a> {
        Input {
            picks,
            context,
            kind,
            events,
            log: (kind == Kind::Broken).then(|| vec!["a log line".to_string()]),
            build: build(),
            app: "lil-image",
            now_utc: NOW.to_string(),
        }
    }

    fn context() -> Value {
        json!({"visiblePanels": ["browse", "inspector"], "workspaceId": "ws_1",
               "selection": {"assetId": "a_1", "version": 3}, "theme": "dark",
               "window": {"w": 2400, "h": 1350, "scale": 1.5}})
    }

    #[test] // spec: QA-093
    fn capture_converts_picks_and_numbers_windows() {
        let (_tmp, store) = store();
        let picks = json!([
            part(
                7,
                &["Shell", "TopBar", "saveButton"],
                "Save",
                [10, -4, 120, 32]
            ),
            part(9, &["Dock", "Hint"], "Floating", [5, 5, 50, 20]),
            part(7, &["Shell", "Browse"], "", [0, 0, 300, 200]),
        ]);
        let ctx = context();
        let mut grabber = FakeGrabber::new(&[]);
        let note = capture(
            &store,
            NoteId::new(),
            input(&picks, &ctx, Kind::Change, &[]),
            &scrubber(),
            &mut grabber,
        );
        assert!(!note.capture_failed);
        let r = |x, y, width, height| RectPx {
            x,
            y,
            width,
            height,
        };
        // Windows are numbered in the order their parts were pointed at.
        assert_eq!(
            grabber.asked,
            vec![
                WindowAsk {
                    window_id: 7,
                    n: 1,
                    crops: vec![(1, r(10, -4, 120, 32)), (3, r(0, 0, 300, 200))],
                },
                WindowAsk {
                    window_id: 9,
                    n: 2,
                    crops: vec![(2, r(5, 5, 50, 20))],
                },
            ]
        );
        let windows: Vec<u32> = note.picks.iter().map(|p| p.window).collect();
        assert_eq!(windows, [1, 2, 1]);
        let crops: Vec<Option<&str>> = note.picks.iter().map(|p| p.crop.as_deref()).collect();
        assert_eq!(
            crops,
            [Some("pick-1.png"), Some("pick-2.png"), Some("pick-3.png")]
        );
        assert_eq!(note.windows.len(), 2);
        assert_eq!(note.windows[1].file, "window-2.png");
        assert_eq!(note.windows[0].picture_rects.len(), 1);
        // describeItem's camelCase becomes note.json's snake_case; sources map (P4e-R4).
        let p = &note.picks[0];
        assert_eq!(p.label_path, ["Shell", "TopBar", "saveButton"]);
        assert_eq!(p.qml_type, "LButton");
        assert_eq!(p.object_name.as_deref(), Some("saveButton"));
        assert_eq!(p.note_name, None);
        let source = p.source.as_ref().unwrap();
        assert_eq!(
            (
                source.file.as_str(),
                source.line,
                source.column,
                source.qml_type.as_str(),
                source.unmapped
            ),
            (
                "apps/lil-ui-kit/qml/shell/TopBar.qml",
                Some(42),
                Some(9),
                "LButton",
                false
            )
        );
        assert_eq!(p.chain[1].file, "apps/lil-ui-kit/qml/shell/ShellWindow.qml");
        assert_eq!(p.chain[1].qml_type, "TopBar");
        assert_eq!(p.visible_text.as_deref(), Some("Save"));
        assert_eq!(note.picks[2].visible_text, None, "no text is null");
        assert_eq!(p.props["text"], "Save");
        assert_eq!(
            note.context,
            json!({"visible_panels": ["browse", "inspector"], "workspace_id": "ws_1",
                   "selection": {"asset_id": "a_1", "version": 3}, "review_view": null,
                   "filter": null, "theme": "dark",
                   "window": {"w": 2400, "h": 1350, "scale": 1.5}})
        );
        assert_eq!(note.build, build());
        assert_eq!((note.size, note.text.as_str()), (Size::Big, ""));
        // Saved as a draft, as captured.
        let (saved, record) = store.get(&note.id).unwrap();
        assert_eq!(saved, note);
        assert_eq!(record.state, State::Draft);
    }

    #[test] // spec: QA-093
    fn recent_takes_more_for_broken() {
        let events: Vec<Value> = (0..300).map(|i| json!({"seq": i})).collect();
        let scrub = scrubber();
        let change = recent(Kind::Change, &events, None, &scrub);
        assert_eq!(change.events.len(), EVENTS);
        assert_eq!(change.events[0]["seq"], 250, "the newest 50, oldest first");
        assert_eq!(change.events[49]["seq"], 299);
        assert_eq!(change.log, None);
        let idea = recent(Kind::Idea, &events, Some(vec!["x".into()]), &scrub);
        assert_eq!(idea.events.len(), EVENTS);
        assert_eq!(idea.log, None, "only broken keeps the app log");

        let lines: Vec<String> = (0..300).map(|i| format!("line {i}")).collect();
        let broken = recent(Kind::Broken, &events, Some(lines), &scrub);
        assert_eq!(broken.events.len(), EVENTS_BROKEN);
        assert_eq!(broken.events[0]["seq"], 100);
        let log = broken.log.unwrap();
        assert_eq!(log.len(), LOG_LINES);
        assert_eq!(log[0], "line 100");
        assert_eq!(log[199], "line 299");
        // Fewer than the limit: all of them.
        assert_eq!(
            recent(Kind::Broken, &events[..10], None, &scrub)
                .events
                .len(),
            10
        );
        assert_eq!(
            recent(Kind::Broken, &events[..10], None, &scrub).log,
            Some(Vec::new())
        );

        // diagnostics.recent's answer, its newest 20.
        let (_tmp, store) = store();
        let picks = json!([]);
        let ctx = json!({});
        let mut note = capture(
            &store,
            NoteId::new(),
            input(&picks, &ctx, Kind::Broken, &events),
            &scrub,
            &mut FakeGrabber::new(&[]),
        );
        assert_eq!(note.recent.diagnostics, Vec::<Value>::new());
        let rows: Vec<Value> = (0..30).map(|i| json!({"code": format!("e.{i}")})).collect();
        let answer = json!({"structured": {"errors": rows}, "summary_text": ""});
        add_diagnostics(&store, &mut note, &answer, &scrub).unwrap();
        assert_eq!(note.recent.diagnostics.len(), DIAGNOSTICS);
        assert_eq!(note.recent.diagnostics[0]["code"], "e.0");
        assert_eq!(
            store.get(&note.id).unwrap().0.recent.diagnostics.len(),
            DIAGNOSTICS
        );
        // A note sent meanwhile is left as it was.
        store.send(&note.id).unwrap();
        let sent = store.get(&note.id).unwrap().0;
        add_diagnostics(
            &store,
            &mut note,
            &json!({"structured": {"errors": []}}),
            &scrub,
        )
        .unwrap();
        assert_eq!(store.get(&note.id).unwrap().0, sent);
    }

    #[test] // spec: QA-093
    fn a_failed_capture_keeps_the_text() {
        // A window that is gone: the rest is captured, the note says the capture failed.
        let (_tmp, store) = store();
        let picks = json!([
            part(7, &["Shell", "Save"], "Save", [10, 10, 20, 20]),
            part(9, &["Dock", "Gone"], "Gone", [5, 5, 50, 20]),
        ]);
        let ctx = context();
        let mut note = capture(
            &store,
            NoteId::new(),
            input(&picks, &ctx, Kind::Change, &[]),
            &scrubber(),
            &mut FakeGrabber::new(&[9]),
        );
        assert!(note.capture_failed);
        assert_eq!(note.windows[0].file, "window-1.png");
        assert_eq!(
            note.windows[1].file, "",
            "no picture for the window that is gone"
        );
        assert_eq!(note.picks[1].crop, None);
        assert_eq!(note.picks[1].window, 2);
        save(
            &store,
            &mut note,
            "Make Save bold.",
            Kind::Change,
            Size::Small,
        )
        .unwrap();
        store.send(&note.id).unwrap();
        let (sent, record) = store.get(&note.id).unwrap();
        assert_eq!(sent.text, "Make Save bold.");
        assert!(sent.capture_failed);
        assert_eq!(record.state, State::Queued);

        // A store error on the pictures (the notes folder can't be made): nothing is grabbed, the
        // draft is kept in memory with its text, and is saved and sent once the store is back.
        let tmp = tempfile::tempdir().unwrap();
        let blocked = tmp.path().join("dev-notes");
        std::fs::write(&blocked, b"a file where the folder goes").unwrap();
        let store = Store::open(blocked.clone());
        let mut grabber = FakeGrabber::new(&[]);
        let mut note = capture(
            &store,
            NoteId::new(),
            input(&picks, &ctx, Kind::Change, &[]),
            &scrubber(),
            &mut grabber,
        );
        assert!(note.capture_failed);
        assert!(grabber.asked.is_empty());
        assert!(note.windows.is_empty() || note.windows.iter().all(|w| w.file.is_empty()));
        assert!(save(&store, &mut note, "Keep this text.", Kind::Idea, Size::Big).is_err());
        assert_eq!(note.text, "Keep this text.");
        std::fs::remove_file(&blocked).unwrap();
        save(&store, &mut note, "Keep this text.", Kind::Idea, Size::Big).unwrap();
        store.send(&note.id).unwrap();
        let (sent, record) = store.get(&note.id).unwrap();
        assert_eq!(
            (sent.text.as_str(), sent.kind, sent.capture_failed),
            ("Keep this text.", Kind::Idea, true)
        );
        assert_eq!(record.state, State::Queued);
    }

    #[test] // spec: QA-093
    fn masked_resend_blacks_only_picture_rects() {
        let (_tmp, store) = store();
        let picks = json!([
            part(7, &["A"], "a", [50, 150, 100, 100]),
            part(7, &["B"], "b", [500, 0, 40, 40]),
            part(9, &["C"], "c", [0, 0, 10, 10]),
        ]);
        let ctx = json!({});
        let mut grabber = FakeGrabber::new(&[9]);
        grabber.pictures = vec![
            RectPx {
                x: 0,
                y: 100,
                width: 400,
                height: 300,
            },
            RectPx {
                x: 120,
                y: 120,
                width: 10,
                height: 10,
            },
        ];
        let note = capture(
            &store,
            NoteId::new(),
            input(&picks, &ctx, Kind::Change, &[]),
            &scrubber(),
            &mut grabber,
        );
        let plan = mask_plan(&note);
        let r = |x, y, width, height| RectPx {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            plan,
            vec![
                MaskJob {
                    src: "window-1.png".into(),
                    dst: "window-1.masked.png".into(),
                    rects: vec![r(0, 100, 400, 300), r(120, 120, 10, 10)],
                },
                // Pick A at (50, 150) 100 x 100: the first picture covers it from (0, 0) on, the
                // second falls inside it at (70, -30), cut to its own part (70, 0) 10 x 0: gone.
                MaskJob {
                    src: "pick-1.png".into(),
                    dst: "pick-1.masked.png".into(),
                    rects: vec![r(0, 0, 100, 100)],
                },
                // Pick B is outside every picture: copied as it is.
                MaskJob {
                    src: "pick-2.png".into(),
                    dst: "pick-2.masked.png".into(),
                    rects: vec![],
                },
            ],
            "window 2 failed, so pick 3 has no picture to mask"
        );
        assert_eq!(masked_name("pick-12.png"), "pick-12.masked.png");
    }

    #[test] // spec: QA-093
    fn a_pick_partly_outside_its_window_masks_its_cut_crop() {
        let (_tmp, store) = store();
        // The shim cuts the crop to the window: this pick's crop starts at the window's (0, 0).
        let picks = json!([part(7, &["A"], "a", [-50, -20, 200, 100])]);
        let ctx = json!({});
        let mut grabber = FakeGrabber::new(&[]);
        grabber.pictures = vec![RectPx {
            x: 0,
            y: 0,
            width: 100,
            height: 50,
        }];
        let note = capture(
            &store,
            NoteId::new(),
            input(&picks, &ctx, Kind::Change, &[]),
            &scrubber(),
            &mut grabber,
        );
        let crop = mask_plan(&note).pop().unwrap();
        assert_eq!(crop.src, "pick-1.png");
        assert_eq!(
            crop.rects,
            vec![RectPx {
                x: 0,
                y: 0,
                width: 100,
                height: 50
            }]
        );
    }

    #[test] // spec: QA-093
    fn no_local_path_in_note_md() {
        // note.md is made from note.json's fields (Appendix K): checked on note.json, the
        // only text a capture writes, and on every string of the note.
        let (tmp, store) = store();
        let mut first = part(
            7,
            &["Shell", "PC-SAMPLE's panel"],
            r"Watching C:\Users\Fake\Pictures",
            [0, 0, 10, 10],
        );
        first["source"]["url"] =
            json!("file:///C:/Users/Fake/src/LILITH/apps/lil-ui-kit/qml/shell/Inbox.qml");
        first["chain"] = json!([
            {"url": "file:///C:/Users/Fake/src/LILITH/apps/lil-ui-kit/qml/shell/Inbox.qml",
             "line": 3, "column": 1, "qmlType": "Inbox"},
            {"url": "file:///C:/Users/Fake/elsewhere/Outside.qml", "line": 1, "column": 1,
             "qmlType": "Outside"}
        ]);
        first["props"]["selectedText"] = json!("C:/Users/Fake/AppData/Local/x.log");
        let picks = json!([first]);
        let ctx = json!({"visiblePanels": ["browse"], "theme": "dark",
                         "filter": {"text": r"C:\Users\Fake\Pictures"},
                         "window": {"w": 10, "h": 10, "scale": 1}});
        let events = [json!({"topic": "jobs", "text": r#"{"path":"C:\\Users\\Fake\\a.png"}"#})];
        let mut inp = input(&picks, &ctx, Kind::Broken, &events);
        inp.log = Some(vec![
            r#"{"msg":"opened C:\\Users\\Fake\\x on PC-SAMPLE"}"#.to_string(),
        ]);
        let note = capture(
            &store,
            NoteId::new(),
            inp,
            &scrubber(),
            &mut FakeGrabber::new(&[]),
        );
        let p = &note.picks[0];
        assert_eq!(
            p.source.as_ref().unwrap().file,
            "apps/lil-ui-kit/qml/shell/Inbox.qml"
        );
        assert_eq!(p.chain[1].file, "Outside.qml");
        assert!(p.chain[1].unmapped);
        let json =
            std::fs::read_to_string(store.dir().join(note.id.as_str()).join("note.json")).unwrap();
        let lower = json.to_lowercase();
        for leak in [
            "users/fake",
            r"users\\fake",
            "pc-sample",
            "file:",
            &tmp.path().to_string_lossy().to_lowercase(),
        ] {
            assert!(!lower.contains(leak), "{leak} in {json}");
        }
        assert!(json.contains("%USERPROFILE%"), "{json}");
        assert!(json.contains("<machine>"), "{json}");
    }

    #[test] // spec: ARCH-121
    fn captured_strings_are_substituted() {
        let (_tmp, store) = store();
        let mut one = part(
            7,
            &["Shell", "Inbox"],
            r"Watching C:\Users\Fake\Inbox on PC-SAMPLE, mail someone@example.invalid",
            [0, 0, 10, 10],
        );
        one["props"]["selectedText"] = json!("pc-sample");
        let picks = json!([one]);
        let ctx = json!({});
        let events = [json!({"text": "PC-SAMPLE"})];
        let note = capture(
            &store,
            NoteId::new(),
            input(&picks, &ctx, Kind::Change, &events),
            &scrubber(),
            &mut FakeGrabber::new(&[]),
        );
        let p = &note.picks[0];
        assert_eq!(
            p.visible_text.as_deref(),
            Some(r"Watching %USERPROFILE%\Inbox on <machine>, mail <redacted>")
        );
        assert_eq!(p.props["text"], p.visible_text.as_deref().unwrap());
        assert_eq!(p.selected_text.as_deref(), Some("<machine>"));
        assert!(
            p.props.get("selectedText").is_none(),
            "selected text has a field of its own"
        );
        assert_eq!(note.recent.events[0]["text"], "<machine>");
    }

    #[test] // spec: ARCH-121
    fn the_owners_text_is_untouched() {
        let (_tmp, store) = store();
        let picks = json!([part(7, &["Shell"], "x", [0, 0, 1, 1])]);
        let ctx = json!({});
        // What the scrubber would change, and slash words and paths a path rule would cut.
        for text in [
            r"Open C:\Users\Fake\Pictures on PC-SAMPLE and mail someone@example.invalid",
            r"Swap and/or on 12/20, see models\loras\x.safetensors and C:\Users\Fake\Pictures",
        ] {
            let mut note = capture(
                &store,
                NoteId::new(),
                input(&picks, &ctx, Kind::Change, &[]),
                &scrubber(),
                &mut FakeGrabber::new(&[]),
            );
            save(&store, &mut note, text, Kind::Change, Size::Small).unwrap();
            store.send(&note.id).unwrap();
            store.reply(&note.id, text).unwrap();
            let dir = store.dir().join(note.id.as_str());
            let (sent, _) = store.get(&note.id).unwrap();
            assert_eq!(sent.text, text);
            let note_json: Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join("note.json")).unwrap())
                    .unwrap();
            assert_eq!(note_json["text"], text);
            let replies = std::fs::read_to_string(dir.join("replies.jsonl")).unwrap();
            let reply: Value = serde_json::from_str(replies.trim()).unwrap();
            assert_eq!(reply["text"], text);
            // The run's prompt (`note.md`, as the runner writes it) holds it as written: the
            // text has no `<`, `>` or `&`, so the note data's escaping leaves it as it is.
            let replies = store.replies(&note.id).unwrap();
            let md = lil_notes::runner::note_md(&sent, &replies, &[]);
            assert!(md.contains(&format!("):\n{text}\n")), "the note in {md}");
            assert!(
                md.contains(&format!("- {}: {text}\n", replies[0].utc)),
                "the reply in {md}"
            );
        }
    }

    #[test] // spec: QA-093
    fn log_tail_reads_the_last_lines_of_todays_log() {
        let tmp = tempfile::tempdir().unwrap();
        let path = app_log_path(tmp.path(), "lil-image", 1_797_242_400);
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            "lil-image.2026-12-14.log"
        );
        assert_eq!(log_tail(&path, LOG_LINES), None, "no log today");
        let text: String = (0..1000).map(|i| format!("line {i}\r\n")).collect();
        std::fs::write(&path, text).unwrap();
        // Held open for writing, as the app's own log is.
        let _writer = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let tail = log_tail(&path, LOG_LINES).unwrap();
        assert_eq!(tail.len(), LOG_LINES);
        assert_eq!(tail[0], "line 800");
        assert_eq!(tail[199], "line 999");
    }

    #[test] // spec: QA-092
    fn the_size_follows_picks_and_kind() {
        assert_eq!(lil_notes::suggest_size(1, Kind::Change).0, Size::Small);
        assert_eq!(lil_notes::suggest_size(2, Kind::Change).0, Size::Small);
        assert_eq!(lil_notes::suggest_size(3, Kind::Change).0, Size::Big);
        assert_eq!(lil_notes::suggest_size(0, Kind::Change).0, Size::Big);
        assert_eq!(lil_notes::suggest_size(1, Kind::Broken).0, Size::Big);
        assert_eq!(lil_notes::suggest_size(1, Kind::Idea).0, Size::Big);
        assert!(!lil_notes::suggest_size(1, Kind::Idea).1.is_empty());
    }

    #[test] // spec: QA-097
    fn an_unstamped_build_makes_every_note_big() {
        let (_tmp, store) = store();
        let picks = json!([part(7, &["Save"], "Save", [0, 0, 10, 10])]);
        let ctx = context();
        let mut unstamped = input(&picks, &ctx, Kind::Change, &[]);
        unstamped.build.commit = None;
        let mut note = capture(
            &store,
            NoteId::new(),
            unstamped,
            &scrubber(),
            &mut FakeGrabber::new(&[]),
        );
        assert_eq!(note.size, Size::Big);
        assert!(
            note.size_reason.contains("no source stamp"),
            "{}",
            note.size_reason
        );
        // Whatever the panel asks for.
        save(&store, &mut note, "Keep it", Kind::Change, Size::Small).unwrap();
        let (saved, state) = store.get(&note.id).unwrap();
        assert_eq!((saved.size, state.size), (Size::Big, Size::Big));
        assert!(
            saved.size_reason.contains("no source stamp"),
            "{}",
            saved.size_reason
        );
        // A stamped build keeps the suggestion and the owner's choice.
        let stamped = input(&picks, &ctx, Kind::Change, &[]);
        let mut note = capture(
            &store,
            NoteId::new(),
            stamped,
            &scrubber(),
            &mut FakeGrabber::new(&[]),
        );
        assert_eq!(note.size, Size::Small);
        save(&store, &mut note, "Keep it", Kind::Change, Size::Small).unwrap();
        assert_eq!(store.get(&note.id).unwrap().0.size, Size::Small);
    }
}
