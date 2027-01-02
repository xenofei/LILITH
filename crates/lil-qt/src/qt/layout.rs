//! `ShellState`, a QML singleton of module `Lilith.Core`: the shell's layout file and shortcut
//! map for QML (APP-002, APP-003, APP-011; P4a-R16). Every call names the folder it works in
//! (`dir`): the app's state folder, which `main.cpp` hands the shell (`app_state_dir`), the shared
//! panels' state folder for `browser.json`, `jobs.json` and `generate.json` (`shared_state_dir`), or
//! a test's own temporary folder, so a QML test never touches real state.
//!
//! - `loadLayout(dir)`: `{"status": "ok", "layout": {...}}`, `{"status": "missing"}` (no
//!   `layout.json`; its `.bak` is only `replace_file`'s backup and is never read), for a file
//!   that doesn't parse `{"status": "bad", "setAside": "<new file name>", "why"}` (the file is set
//!   aside first), or for one that can't be read (another program holds it, say)
//!   `{"status": "unreadable", "why"}`: the file is left alone and the shell doesn't save over it.
//! - `setLayoutAside(dir)`: sets `layout.json` aside (KDDockWidgets refused its blob); the new
//!   file name, or empty when it couldn't.
//! - `saveLayout(dir, layoutJson)`: writes `layout.json` through `replace_file`; empty, or why it
//!   couldn't.
//! - `clamp(windowJson, savedScreen, screensJson, marginsJson)`: `clamp_client` over JSON (the
//!   window's client area and its frame margins).
//! - `shortcuts()`: the plan FP map ([`ShortcutMap::plan_fp`]) as `[{"keys", "action", "scope"}]`,
//!   every scope's bindings: the shell makes the `global` ones shortcuts, and `ScopeKeys` takes a
//!   panel's scope from it.
//! - `lastSeen(dir, workspace)`: when Home was last seen in that workspace (RFC 3339), empty when
//!   never or when what is kept doesn't read; `setLastSeen(dir, workspace, at)`: writes it through
//!   `AppState`; empty, or why it couldn't (P4a-R16).
//! - `keptTime(dir, workspace)`: `{"at": <as lastSeen>, "lost": bool}` from one load of the file;
//!   `lost` says an empty `at` isn't a first run, because the file couldn't be read or was set aside
//!   as it didn't parse ([`crate::app_state::kept_time`]).
//! - `timeMs(text)`: [`crate::format::parse_utc_ms`], NaN when it doesn't read.
//! - `awayItems(pagesJson, pendingJson, lastSeen)`: [`crate::away::away_items_json`] as JSON;
//!   `nextCursor(resultJson)`: a `jobs.list` result's `next_cursor`, empty on the last page, so
//!   QML needn't parse the page.
//! - `isFirstStart(dir)`: whether this is the app's first start in `dir`, read only
//!   ([`crate::app_state::is_first_start`]); false with no `dir`.
//! - `recordFirstStart(dir)`: from now on it isn't ([`crate::app_state::record_first_start`]): never
//!   replaces a file. A record that can't be created is logged, and the next start offers again; one
//!   created but cut short leaves a `state.json`, so it counts as a start that has happened.
//! - `personalResourcesDir()`: the personal resources folder, `<data dir>\resources` (APP-078), as
//!   the core finds it from the same process environment ([`lil_platform::Env::from_process`]), so a
//!   test channel's folder is the core's too; empty when this process can't tell its LILITH folders.
//! - `clearedBefore(dir, workspace)`: the Jobs panel's "Clear inactive" time in that workspace
//!   (RFC 3339), empty when none ([`crate::jobs_state::cleared_before`]);
//!   `setClearedBefore(dir, workspace, utc)`: writes it to `jobs.json`; empty, or why it couldn't.
//! - `browserState(dir)`: the Asset browser's `browser.json` as `{"sources", "last_source",
//!   "loupe"}` ([`crate::browser_state::load`]); nothing kept with no `dir`.
//!   `setBrowserState(dir, json)`: writes `{"sources", "last_source"}` to it, keeping `loupe`,
//!   `review_tile_px`, `picture_window` and every key this build doesn't know
//!   ([`crate::browser_state::save_sources`]); empty, or why it couldn't.
//! - `loupeQuality(dir)`: the Loupe's Speed / Quality setting in `browser.json` (P4c-R27),
//!   `"quality"` or `"speed"`; `"quality"` for any other text kept, no file, or no `dir`.
//!   `setLoupeQuality(dir, value)`: writes that key alone ([`crate::browser_state::save_loupe`]);
//!   empty, or why it couldn't.
//! - `reviewTilePx(dir)`: the size of the pictures in Review's grid in `browser.json`, in pixels;
//!   256 with none kept, no file, or no `dir`. `setReviewTilePx(dir, px)`: writes that key alone
//!   ([`crate::browser_state::save_review_tile_px`]); empty, or why it couldn't.
//! - `pictureWindow(dir)`: where the picture window was last, from `browser.json`, as `{"x", "y",
//!   "width", "height", "screen", "maximized"}`; `null` with none kept, no file, or no `dir`.
//!   `setPictureWindow(dir, json)`: writes that key alone
//!   ([`crate::browser_state::save_picture_window`]); empty, or why it couldn't.
//! - `picturePlace(keptJson, here, screensJson, marginsJson)`: the client area `{"x", "y", "w", "h"}`
//!   it opens at ([`crate::picture_window::place`]), `keptJson` as `pictureWindow` gives it and
//!   `here` the name of the screen that the panel is on.
//! - `generateState(dir)`: the fields kept in the Generate panel's `generate.json`, as a JSON object
//!   ([`crate::generate_state::load`]); an empty one with no `dir`. `setGenerateState(dir, json)`:
//!   writes them ([`crate::generate_state::save`]); empty, or why it couldn't, which never says what
//!   they hold: one is your prompt.

use core::pin::Pin;
use std::path::{Path, PathBuf};

use cxx_qt_lib::QString;
use lil_protocol::codes::APP_STATE_UNUSABLE;
use serde_json::json;

use crate::app_state::AppState;
use crate::away::away_items_json;
use crate::diagnostics::{self, At};
use crate::format::parse_utc_ms;
use crate::layout_file::{LayoutError, LayoutFile, Margins, Rect, Screen, clamp_client, set_aside};
use crate::picture_window::PictureWindow;
use crate::shortcuts::ShortcutMap;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type ShellState = super::ShellStateRust;

        #[qinvokable]
        fn load_layout(self: Pin<&mut ShellState>, dir: &QString) -> QString;

        #[qinvokable]
        fn set_layout_aside(self: Pin<&mut ShellState>, dir: &QString) -> QString;

        #[qinvokable]
        fn save_layout(self: Pin<&mut ShellState>, dir: &QString, layout_json: &QString)
        -> QString;

        #[qinvokable]
        fn clamp(
            self: &ShellState,
            window_json: &QString,
            saved_screen: &QString,
            screens_json: &QString,
            margins_json: &QString,
        ) -> QString;

        #[qinvokable]
        fn shortcuts(self: &ShellState) -> QString;

        #[qinvokable]
        fn last_seen(self: Pin<&mut ShellState>, dir: &QString, workspace: &QString) -> QString;

        #[qinvokable]
        fn set_last_seen(
            self: Pin<&mut ShellState>,
            dir: &QString,
            workspace: &QString,
            at: &QString,
        ) -> QString;

        #[qinvokable]
        fn kept_time(self: Pin<&mut ShellState>, dir: &QString, workspace: &QString) -> QString;

        #[qinvokable]
        fn time_ms(self: &ShellState, text: &QString) -> f64;

        #[qinvokable]
        fn next_cursor(self: &ShellState, result_json: &QString) -> QString;

        #[qinvokable]
        fn away_items(
            self: &ShellState,
            pages_json: &QString,
            pending_json: &QString,
            last_seen: &QString,
        ) -> QString;

        #[qinvokable]
        fn is_first_start(self: &ShellState, dir: &QString) -> bool;

        #[qinvokable]
        fn record_first_start(self: &ShellState, dir: &QString);

        #[qinvokable]
        fn personal_resources_dir(self: &ShellState) -> QString;

        #[qinvokable]
        fn cleared_before(self: &ShellState, dir: &QString, workspace: &QString) -> QString;

        #[qinvokable]
        fn set_cleared_before(
            self: &ShellState,
            dir: &QString,
            workspace: &QString,
            utc: &QString,
        ) -> QString;

        #[qinvokable]
        fn browser_state(self: &ShellState, dir: &QString) -> QString;

        #[qinvokable]
        fn set_browser_state(self: &ShellState, dir: &QString, state_json: &QString) -> QString;

        #[qinvokable]
        fn loupe_quality(self: &ShellState, dir: &QString) -> QString;

        #[qinvokable]
        fn set_loupe_quality(self: &ShellState, dir: &QString, value: &QString) -> QString;

        #[qinvokable]
        fn review_tile_px(self: &ShellState, dir: &QString) -> i32;

        #[qinvokable]
        fn set_review_tile_px(self: &ShellState, dir: &QString, px: i32) -> QString;

        #[qinvokable]
        fn picture_window(self: &ShellState, dir: &QString) -> QString;

        #[qinvokable]
        fn set_picture_window(self: &ShellState, dir: &QString, window_json: &QString) -> QString;

        #[qinvokable]
        fn picture_place(
            self: &ShellState,
            kept_json: &QString,
            here: &QString,
            screens_json: &QString,
            margins_json: &QString,
        ) -> QString;

        #[qinvokable]
        fn generate_state(self: &ShellState, dir: &QString) -> QString;

        #[qinvokable]
        fn set_generate_state(self: &ShellState, dir: &QString, state_json: &QString) -> QString;
    }

    #[namespace = "lil_qt"]
    extern "Rust" {
        /// The app's state folder, `<local dir>\apps\image` (P4a-R16); empty when this process
        /// can't tell its LILITH folders.
        fn app_state_dir() -> String;

        /// The shared panels' state folder, `<local dir>\shell` (Appendix J "Shared panels keep
        /// one state"), once the files an earlier build kept in the app's folder are adopted
        /// ([`crate::shared_state::adopt`]); empty when this process can't tell its LILITH
        /// folders.
        fn shared_state_dir() -> String;
    }
}

#[derive(Default)]
pub struct ShellStateRust;

fn layout_path(dir: &QString) -> Option<PathBuf> {
    let dir = dir.to_string();
    (!dir.is_empty()).then(|| Path::new(&dir).join("layout.json"))
}

fn qs(value: serde_json::Value) -> QString {
    QString::from(&value.to_string())
}

impl qobject::ShellState {
    fn load_layout(self: Pin<&mut Self>, dir: &QString) -> QString {
        let Some(path) = layout_path(dir) else {
            return qs(json!({"status": "missing"}));
        };
        // Reported when a file that can't be used also can't be set aside; a load that leaves
        // a usable file, or none, passes.
        let at = At::file("layout.load", &path);
        match LayoutFile::load(&path) {
            Ok(layout) => {
                diagnostics::passed(&APP_STATE_UNUSABLE, &at);
                qs(json!({"status": "ok", "layout": layout}))
            }
            Err(LayoutError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                diagnostics::passed(&APP_STATE_UNUSABLE, &at);
                qs(json!({"status": "missing"}))
            }
            Err(LayoutError::Io(e)) => {
                tracing::warn!(error = %e, "the layout file can't be read: the Default layout opens, and the file is kept");
                qs(json!({"status": "unreadable", "why": e.to_string()}))
            }
            Err(e) => {
                let why = e.to_string();
                tracing::warn!(error = %why, "the layout file can't be used: the Default layout opens");
                let moved = set_aside(&path, &crate::app_state::utc_now());
                let name = match moved {
                    Ok(to) => {
                        diagnostics::passed(&APP_STATE_UNUSABLE, &at);
                        to.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "the layout file couldn't be set aside");
                        diagnostics::report(
                            &APP_STATE_UNUSABLE,
                            &at,
                            "The layout file can't be used and couldn't be set aside.",
                            diagnostics::io_data(&e),
                        );
                        String::new()
                    }
                };
                qs(json!({"status": "bad", "setAside": name, "why": why}))
            }
        }
    }

    fn set_layout_aside(self: Pin<&mut Self>, dir: &QString) -> QString {
        let Some(path) = layout_path(dir) else {
            return QString::default();
        };
        match set_aside(&path, &crate::app_state::utc_now()) {
            Ok(to) => QString::from(
                &to.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            Err(e) => {
                tracing::warn!(error = %e, "the layout file couldn't be set aside");
                QString::default()
            }
        }
    }

    fn save_layout(self: Pin<&mut Self>, dir: &QString, layout_json: &QString) -> QString {
        let Some(path) = layout_path(dir) else {
            return QString::from("no state folder");
        };
        let saved = LayoutFile::parse(&layout_json.to_string())
            .map_err(|e| e.to_string())
            .and_then(|layout| layout.save(&path).map_err(|e| e.to_string()));
        match saved {
            Ok(()) => QString::default(),
            Err(e) => {
                tracing::warn!(error = %e, "the layout wasn't saved");
                QString::from(&e)
            }
        }
    }

    fn clamp(
        &self,
        window_json: &QString,
        saved_screen: &QString,
        screens_json: &QString,
        margins_json: &QString,
    ) -> QString {
        let window: Result<Rect, _> = serde_json::from_str(&window_json.to_string());
        let screens: Result<Vec<Screen>, _> = serde_json::from_str(&screens_json.to_string());
        let margins: Margins = serde_json::from_str(&margins_json.to_string()).unwrap_or_default();
        match (window, screens) {
            (Ok(window), Ok(screens)) => qs(json!(clamp_client(
                window,
                margins,
                &saved_screen.to_string(),
                &screens
            ))),
            _ => qs(json!(null)),
        }
    }

    fn shortcuts(&self) -> QString {
        qs(json!(ShortcutMap::plan_fp().bindings()))
    }

    fn last_seen(self: Pin<&mut Self>, dir: &QString, workspace: &QString) -> QString {
        let dir = dir.to_string();
        if dir.is_empty() {
            return QString::default();
        }
        AppState::load_in(Path::new(&dir))
            .last_seen(&workspace.to_string())
            .filter(|at| parse_utc_ms(at).is_some())
            .map_or_else(QString::default, |at| QString::from(&at))
    }

    fn set_last_seen(
        self: Pin<&mut Self>,
        dir: &QString,
        workspace: &QString,
        at: &QString,
    ) -> QString {
        let dir = dir.to_string();
        if dir.is_empty() {
            return QString::from("no state folder");
        }
        let mut state = AppState::load_in(Path::new(&dir));
        match state.set_last_seen(&workspace.to_string(), &at.to_string()) {
            Ok(()) => QString::default(),
            Err(e) => {
                tracing::warn!(error = %e, "when Home was last seen wasn't saved");
                QString::from(&e.to_string())
            }
        }
    }

    fn kept_time(self: Pin<&mut Self>, dir: &QString, workspace: &QString) -> QString {
        let dir = dir.to_string();
        if dir.is_empty() {
            return qs(json!({"at": "", "lost": false}));
        }
        let (at, lost) = crate::app_state::kept_time(Path::new(&dir), &workspace.to_string());
        qs(json!({"at": at, "lost": lost}))
    }

    fn time_ms(&self, text: &QString) -> f64 {
        parse_utc_ms(&text.to_string()).map_or(f64::NAN, |ms| ms as f64)
    }

    fn next_cursor(&self, result_json: &QString) -> QString {
        let result: serde_json::Value =
            serde_json::from_str(&result_json.to_string()).unwrap_or_default();
        result["structured"]["next_cursor"]
            .as_str()
            .map_or_else(QString::default, QString::from)
    }

    fn away_items(
        &self,
        pages_json: &QString,
        pending_json: &QString,
        last_seen: &QString,
    ) -> QString {
        qs(away_items_json(
            &pages_json.to_string(),
            &pending_json.to_string(),
            &last_seen.to_string(),
        ))
    }

    fn is_first_start(&self, dir: &QString) -> bool {
        let dir = dir.to_string();
        !dir.is_empty() && crate::app_state::is_first_start(Path::new(&dir))
    }

    fn record_first_start(&self, dir: &QString) {
        let dir = dir.to_string();
        if dir.is_empty() {
            return;
        }
        let dir = Path::new(&dir);
        // It runs once for good: a failure is tried again at the next start, a success settles
        // it (Appendix M "App reports").
        let at = At::file("app_state.record_first_start", &dir.join("state.json"));
        if let Err(e) = crate::app_state::record_first_start(dir) {
            tracing::warn!(kind = ?e.kind(), "the app's first start couldn't be recorded");
            diagnostics::report(
                &APP_STATE_UNUSABLE,
                &at,
                "The app's first start couldn't be recorded in its state.",
                diagnostics::io_data(&e),
            );
        } else {
            diagnostics::settled(&APP_STATE_UNUSABLE, &at);
        }
    }

    fn personal_resources_dir(&self) -> QString {
        QString::from(&personal_resources_dir())
    }

    fn cleared_before(&self, dir: &QString, workspace: &QString) -> QString {
        let dir = dir.to_string();
        if dir.is_empty() {
            return QString::default();
        }
        crate::jobs_state::cleared_before(Path::new(&dir), &workspace.to_string())
            .map_or_else(QString::default, |utc| QString::from(&utc))
    }

    fn set_cleared_before(&self, dir: &QString, workspace: &QString, utc: &QString) -> QString {
        let dir = dir.to_string();
        if dir.is_empty() {
            return QString::from("no state folder");
        }
        match crate::jobs_state::set_cleared_before(
            Path::new(&dir),
            &workspace.to_string(),
            &utc.to_string(),
        ) {
            Ok(()) => QString::default(),
            Err(e) => {
                tracing::warn!(error = %e, "the jobs' cleared time wasn't saved");
                QString::from(&e.to_string())
            }
        }
    }

    fn browser_state(&self, dir: &QString) -> QString {
        let dir = dir.to_string();
        let state = if dir.is_empty() {
            crate::browser_state::BrowserState::default()
        } else {
            crate::browser_state::load(Path::new(&dir))
        };
        qs(state.to_json())
    }

    fn set_browser_state(&self, dir: &QString, state_json: &QString) -> QString {
        let dir = dir.to_string();
        if dir.is_empty() {
            return QString::from("no state folder");
        }
        let saved = serde_json::from_str::<serde_json::Value>(&state_json.to_string())
            .map_err(std::io::Error::other)
            .and_then(|update| crate::browser_state::save_sources(Path::new(&dir), &update));
        match saved {
            Ok(()) => QString::default(),
            Err(e) => {
                tracing::warn!(error = %e, "the browser's state wasn't saved");
                QString::from(&e.to_string())
            }
        }
    }

    fn loupe_quality(&self, dir: &QString) -> QString {
        let dir = dir.to_string();
        let kept = if dir.is_empty() {
            None
        } else {
            crate::browser_state::load(Path::new(&dir)).loupe
        };
        QString::from(if kept.as_deref() == Some("speed") {
            "speed"
        } else {
            "quality"
        })
    }

    fn set_loupe_quality(&self, dir: &QString, value: &QString) -> QString {
        set_browser_key(dir, "loupe", |dir| {
            crate::browser_state::save_loupe(dir, &value.to_string())
        })
    }

    fn review_tile_px(&self, dir: &QString) -> i32 {
        let dir = dir.to_string();
        let state = if dir.is_empty() {
            crate::browser_state::BrowserState::default()
        } else {
            crate::browser_state::load(Path::new(&dir))
        };
        state.review_tile_px().cast_signed()
    }

    fn set_review_tile_px(&self, dir: &QString, px: i32) -> QString {
        // A negative size is as little one as 0 is.
        let px = u32::try_from(px).unwrap_or(0);
        set_browser_key(dir, "review_tile_px", |dir| {
            crate::browser_state::save_review_tile_px(dir, px)
        })
    }

    fn picture_window(&self, dir: &QString) -> QString {
        let dir = dir.to_string();
        let kept = if dir.is_empty() {
            None
        } else {
            crate::browser_state::load(Path::new(&dir)).picture_window
        };
        qs(json!(kept))
    }

    fn set_picture_window(&self, dir: &QString, window_json: &QString) -> QString {
        // What doesn't parse is as little a place as null is.
        let window = serde_json::from_str(&window_json.to_string()).unwrap_or_default();
        set_browser_key(dir, "picture_window", |dir| {
            crate::browser_state::save_picture_window(dir, &window)
        })
    }

    fn picture_place(
        &self,
        kept_json: &QString,
        here: &QString,
        screens_json: &QString,
        margins_json: &QString,
    ) -> QString {
        let kept: serde_json::Value =
            serde_json::from_str(&kept_json.to_string()).unwrap_or_default();
        let screens: Vec<Screen> =
            serde_json::from_str(&screens_json.to_string()).unwrap_or_default();
        let margins: Margins = serde_json::from_str(&margins_json.to_string()).unwrap_or_default();
        qs(json!(crate::picture_window::place(
            PictureWindow::read(&kept).as_ref(),
            &here.to_string(),
            &screens,
            margins
        )))
    }

    fn generate_state(&self, dir: &QString) -> QString {
        let dir = dir.to_string();
        let kept = if dir.is_empty() {
            serde_json::Map::new()
        } else {
            crate::generate_state::load(Path::new(&dir))
        };
        qs(kept.into())
    }

    fn set_generate_state(&self, dir: &QString, state_json: &QString) -> QString {
        let dir = dir.to_string();
        if dir.is_empty() {
            return QString::from("no state folder");
        }
        match crate::generate_state::save(Path::new(&dir), &state_json.to_string()) {
            Ok(()) => QString::default(),
            Err(e) => QString::from(&e.to_string()),
        }
    }
}

/// Writes one setting of `browser.json` in `dir` with `write`: "", or why it wasn't written (logged
/// too, with the setting's `key`).
fn set_browser_key(
    dir: &QString,
    key: &str,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> QString {
    let dir = dir.to_string();
    if dir.is_empty() {
        return QString::from("no state folder");
    }
    match write(Path::new(&dir)) {
        Ok(()) => QString::default(),
        Err(e) => {
            tracing::warn!(key, error = %e, "a setting of the browser's state wasn't saved");
            QString::from(&e.to_string())
        }
    }
}

/// This process's LILITH folders; when it can't tell them, `lost` (what the app can't do without
/// them) goes to the log and it is reported (`app.state_unusable` at the app's process, Appendix
/// M "App reports"): the app keeps no state then. A read that tells them passes.
fn lilith_env(lost: &str) -> Option<lil_platform::Env> {
    let at = At::process("env.folders");
    match lil_platform::Env::from_process() {
        Ok(env) => {
            diagnostics::passed(&APP_STATE_UNUSABLE, &at);
            Some(env)
        }
        Err(e) => {
            tracing::warn!(error = %e, "no LILITH folders: {lost}");
            diagnostics::report(
                &APP_STATE_UNUSABLE,
                &at,
                "The app can't tell where its LILITH folders are, so it keeps no state.",
                json!({}),
            );
            None
        }
    }
}

/// The personal resources folder: the core's `Personal` root, `<data dir>\resources`
/// (lil-core's server and tool registry join `resources` to [`lil_platform::Env::data_dir`]);
/// empty when this process can't tell its LILITH folders.
fn personal_resources_dir() -> String {
    lilith_env("the personal resources can't be shown")
        .map(|env| env.data_dir().join("resources").display().to_string())
        .unwrap_or_default()
}

fn app_state_dir() -> String {
    lilith_env("the layout isn't kept")
        .map(|env| env.app_state_dir(crate::APP).display().to_string())
        .unwrap_or_default()
}

fn shared_state_dir() -> String {
    lilith_env("the shared panels' state isn't kept")
        .map(|env| {
            let shared = crate::shared_state::shared_state_dir(&env);
            crate::shared_state::adopt(&env.app_state_dir(crate::APP), &shared);
            shared.display().to_string()
        })
        .unwrap_or_default()
}
