//! `Exports`, a QML singleton of module `Lilith.Core`: [`crate::exports`] for QML, the Rust side
//! of Copy and drag-out (APP-068, APP-070; P4c-R19, P4c-R35). The shim's `Clipboard` places what
//! this prepares; it builds no payload of its own (APP-032).
//!
//! - **`dir`**: the exports folder (the app's state folder's `exports`, set by the shell at start),
//!   or "" for none, when Copy isn't available.
//! - **`prepare(job)`** returns a ticket (rising from 1) and works on a thread of its own, never the
//!   GUI thread: the exports folder (made when missing), the source's place and attributes, its
//!   length, the exact bytes when the file offers them (hashed against `sha256`), and the copy at
//!   once for a file over 64 MiB ([`crate::exports::prepare`]). Then,
//!   on the GUI thread, `prepared(ticket, payload)` or `failed(ticket, words)`. `job` is a map
//!   `{root, project, asset_id, type, version, ref, path, sha256, media_kind, thumb}`; `words` is
//!   the reason's sentence ([`crate::exports::why_not`]), or "" for a failure with no words of its
//!   own. `payload` is a map: `refJson` (a `QByteArray`), `png` (a `QByteArray`, only when the file
//!   offers the exact bytes), `token` (names the file to [`crate::exports::export_file`], which the
//!   shim's export sink calls when a program asks for the file URL), `name`, `eager` (it was copied
//!   now) and `offers` (`{refJson, png, bitmap, url}`). Bytes never cross as text.
//! - **`whyNot(code)`** and **`offers(mediaKind, name)`**: the words and the formats, for QML.
//! - **`workspacePath(project, assetId, path)`**: an asset-relative path made workspace-relative
//!   ([`crate::asset_detail::workspace_path`]), as the thumbnail service names a file.
//! - **`cleanUp(uriList)`**: at start, the entries older than 7 days go, sparing the files named
//!   by the clipboard's `text/uri-list` bytes (on a thread of its own; nothing when `dir` is "").
//!
//! The threads go on [`crate::csv::WRITES`], which `main` waits for after its event loop, so a quit
//! waits for a copy in flight (and a copy cut short never has its final name anyway).

use core::pin::Pin;
use std::path::PathBuf;
use std::time::SystemTime;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QMap, QMapPair_QString_QVariant, QString, QVariant};

use lil_protocol::codes::APP_UPKEEP_FAILED;

use crate::diagnostics;
use crate::exports::{self, Failure, Job, Offers, Prepared, WhyNot};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qbytearray.h");
        type QByteArray = cxx_qt_lib::QByteArray;
        include!("cxx-qt-lib/qmap.h");
        type QMap_QString_QVariant = cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, dir)]
        type Exports = super::ExportsRust;

        /// Prepares a Copy or a drag of `job` off the GUI thread; its ticket.
        #[qinvokable]
        fn prepare(self: Pin<&mut Exports>, job: &QMap_QString_QVariant) -> i32;

        /// The words for a reason's code ("" for a code that isn't one).
        #[qinvokable]
        fn why_not(self: &Exports, code: &QString) -> QString;

        /// `{refJson, png, bitmap, url}` for a file of `media_kind` named `name`.
        #[qinvokable]
        fn offers(self: &Exports, media_kind: &QString, name: &QString) -> QVariant;

        /// `projects/<project>/assets/<asset_id>/<path>`.
        #[qinvokable]
        fn workspace_path(
            self: &Exports,
            project: &QString,
            asset_id: &QString,
            path: &QString,
        ) -> QString;

        /// The clean-up at start, sparing the files `uri_list` names.
        #[qinvokable]
        fn clean_up(self: Pin<&mut Exports>, uri_list: &QByteArray);

        #[qsignal]
        fn prepared(self: Pin<&mut Exports>, ticket: i32, payload: QVariant);

        #[qsignal]
        fn failed(self: Pin<&mut Exports>, ticket: i32, words: QString);
    }

    impl cxx_qt::Threading for Exports {}
}

#[derive(Default)]
pub struct ExportsRust {
    dir: QString,
    tickets: i32,
}

fn text(job: &QMap<QMapPair_QString_QVariant>, key: &str) -> String {
    job.get(&QString::from(key))
        .and_then(|v| v.value::<QString>())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn offers_map(o: Offers) -> QMap<QMapPair_QString_QVariant> {
    let mut map = QMap::<QMapPair_QString_QVariant>::default();
    map.insert(QString::from("refJson"), QVariant::from(&o.ref_json));
    map.insert(QString::from("png"), QVariant::from(&o.png));
    map.insert(QString::from("bitmap"), QVariant::from(&o.bitmap));
    map.insert(QString::from("url"), QVariant::from(&o.url));
    map
}

fn payload(p: &Prepared) -> QVariant {
    let mut map = QMap::<QMapPair_QString_QVariant>::default();
    map.insert(
        QString::from("refJson"),
        QVariant::from(&QByteArray::from(&p.ref_json[..])),
    );
    if let Some(png) = &p.png {
        map.insert(
            QString::from("png"),
            QVariant::from(&QByteArray::from(&png[..])),
        );
    }
    map.insert(
        QString::from("token"),
        QVariant::from(&QString::from(&p.token)),
    );
    map.insert(
        QString::from("name"),
        QVariant::from(&QString::from(&p.name)),
    );
    map.insert(QString::from("eager"), QVariant::from(&p.eager));
    map.insert(
        QString::from("offers"),
        QVariant::from(&offers_map(p.offers)),
    );
    QVariant::from(&map)
}

impl qobject::Exports {
    fn prepare(mut self: Pin<&mut Self>, job: &QMap<QMapPair_QString_QVariant>) -> i32 {
        let ticket = self.tickets.wrapping_add(1).max(1);
        self.as_mut().rust_mut().tickets = ticket;
        let job = Job {
            root: text(job, "root"),
            project: text(job, "project"),
            asset_id: text(job, "asset_id"),
            kind: text(job, "type"),
            version: text(job, "version"),
            r#ref: text(job, "ref"),
            path: text(job, "path"),
            sha256: text(job, "sha256"),
            media_kind: text(job, "media_kind"),
            thumb: text(job, "thumb"),
            exports: self.dir.to_string(),
        };
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("lil-export-prepare".to_string())
            .spawn(move || {
                let outcome = exports::prepare(&job);
                // An answer whose object is gone has nobody to tell.
                let _ = thread.queue(move |obj| finish(obj, ticket, outcome));
            });
        match spawned {
            Ok(worker) => crate::csv::WRITES.add(worker),
            Err(e) => {
                tracing::warn!(kind = ?e.kind(), "a copy wasn't prepared: no thread");
                let _ = self.qt_thread().queue(move |obj| {
                    finish(obj, ticket, Err(Failure::Other(e)));
                });
            }
        }
        ticket
    }

    fn why_not(&self, code: &QString) -> QString {
        WhyNot::from_code(&code.to_string())
            .map(exports::why_not)
            .map(QString::from)
            .unwrap_or_default()
    }

    fn offers(&self, media_kind: &QString, name: &QString) -> QVariant {
        QVariant::from(&offers_map(exports::offers(
            &media_kind.to_string(),
            &name.to_string(),
        )))
    }

    fn workspace_path(&self, project: &QString, asset_id: &QString, path: &QString) -> QString {
        QString::from(crate::asset_detail::workspace_path(
            &project.to_string(),
            &asset_id.to_string(),
            &path.to_string(),
        ))
    }

    fn clean_up(self: Pin<&mut Self>, uri_list: &QByteArray) {
        let dir = self.dir.to_string();
        if dir.is_empty() {
            return;
        }
        let bytes: Vec<u8> = uri_list.into();
        let spawned = std::thread::Builder::new()
            .name("lil-export-clean".to_string())
            .spawn(move || {
                let root = PathBuf::from(dir);
                let Some(in_use) = exports::in_use_from_uri_list(&bytes, &root) else {
                    tracing::info!(
                        "the exports aren't cleaned this start: the clipboard's list didn't read"
                    );
                    return;
                };
                match exports::evict(&root, SystemTime::now(), &in_use) {
                    Ok(removed) => tracing::info!(removed, "the exports were cleaned"),
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind(), "the exports weren't all cleaned");
                        diagnostics::report(
                            &APP_UPKEEP_FAILED,
                            &exports::evict_at(),
                            "The exports folder couldn't be read to remove old copies.",
                            diagnostics::io_data(&e),
                        );
                    }
                }
            });
        match spawned {
            Ok(worker) => crate::csv::WRITES.add(worker),
            Err(e) => {
                tracing::warn!(kind = ?e.kind(), "the exports weren't cleaned: no thread");
                diagnostics::report(
                    &APP_UPKEEP_FAILED,
                    &exports::evict_at(),
                    "The exports weren't cleaned: their task didn't start.",
                    diagnostics::io_data(&e),
                );
            }
        }
    }
}

fn finish(obj: Pin<&mut qobject::Exports>, ticket: i32, outcome: Result<Prepared, Failure>) {
    match outcome {
        Ok(p) => obj.prepared(ticket, payload(&p)),
        Err(Failure::Why(w)) => obj.failed(ticket, QString::from(exports::why_not(w))),
        Err(Failure::Other(e)) => {
            tracing::warn!(kind = ?e.kind(), "a copy wasn't prepared");
            obj.failed(ticket, QString::default());
        }
    }
}
