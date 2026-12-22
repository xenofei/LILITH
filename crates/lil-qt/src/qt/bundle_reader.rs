//! `BundleReader`, a QML element of module `Lilith.Core`: the redaction preview's reader
//! (QA-121; PDF-R17), over [`crate::bundle_preview`]. Each call reads on a thread of its own,
//! never the GUI thread (QA-026), and answers by a signal on the GUI thread with the number the
//! call returned, so the panel keeps only the newest answer.
//!
//! - `open(dir, name, marks)`: file `name` of the preview whose `files` folder is `dir`, with
//!   `marks` (the core's answer's, as JSON); `opened(request, lines, failed)`, `lines` a JSON
//!   array of `{text, marks: [{start, len, kind}], differs}` (UTF-16 units), `failed` why it
//!   couldn't be read, or "".
//! - `search(dir, names, full, text)`: every line of the preview's files `names` (JSON array) of
//!   the form (`full`) that holds `text`; `found(request, hits, more)`, `hits` a JSON array of
//!   `{file, line, text}`.
//!
//! The text searched for stays in this process: it is never logged, stored or sent, and the
//! answer holds only the lines found.

use core::pin::Pin;
use std::path::PathBuf;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;

use crate::bundle_preview::{self, Mark};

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
        type BundleReader = super::BundleReaderRust;

        /// Reads a preview file off the GUI thread (module docs); the request's number.
        #[qinvokable]
        fn open(
            self: Pin<&mut BundleReader>,
            dir: &QString,
            name: &QString,
            marks: &QString,
        ) -> i32;

        /// Searches the preview's files off the GUI thread (module docs); the request's number.
        #[qinvokable]
        fn search(
            self: Pin<&mut BundleReader>,
            dir: &QString,
            names: &QString,
            full: bool,
            text: &QString,
        ) -> i32;

        #[qsignal]
        fn opened(self: Pin<&mut BundleReader>, request: i32, lines: QString, failed: QString);

        #[qsignal]
        fn found(self: Pin<&mut BundleReader>, request: i32, hits: QString, more: i32);
    }

    impl cxx_qt::Threading for BundleReader {}
}

#[derive(Default)]
pub struct BundleReaderRust {
    last: i32,
}

impl qobject::BundleReader {
    /// The next request's number.
    fn next(self: Pin<&mut Self>) -> i32 {
        let mut this = self.rust_mut();
        this.last = this.last.wrapping_add(1);
        this.last
    }

    fn open(mut self: Pin<&mut Self>, dir: &QString, name: &QString, marks: &QString) -> i32 {
        let request = self.as_mut().next();
        let (dir, name) = (PathBuf::from(dir.to_string()), name.to_string());
        let marks: Vec<Mark> = serde_json::from_str(&marks.to_string()).unwrap_or_default();
        let thread = self.qt_thread();
        let read = move || {
            let (lines, failed) = match bundle_preview::file_lines(&dir, &name, &marks) {
                Ok(lines) => (
                    serde_json::to_string(&lines).unwrap_or_default(),
                    String::new(),
                ),
                Err(e) => ("[]".to_string(), e.to_string()),
            };
            // A reader that is gone has nobody to tell.
            let _ = thread.queue(move |obj| {
                obj.opened(request, QString::from(&lines), QString::from(&failed));
            });
        };
        spawn(read);
        request
    }

    fn search(
        mut self: Pin<&mut Self>,
        dir: &QString,
        names: &QString,
        full: bool,
        text: &QString,
    ) -> i32 {
        let request = self.as_mut().next();
        let dir = PathBuf::from(dir.to_string());
        let names: Vec<String> = serde_json::from_str(&names.to_string()).unwrap_or_default();
        let text = text.to_string();
        let thread = self.qt_thread();
        spawn(move || {
            let found = bundle_preview::search(&dir, &names, full, &text);
            let more = i32::try_from(found.more).unwrap_or(i32::MAX);
            let hits = serde_json::to_string(&found.hits).unwrap_or_default();
            let _ = thread.queue(move |obj| obj.found(request, QString::from(&hits), more));
        });
        request
    }
}

/// Runs `work` on a thread of its own; when no thread can start, here (a read never writes).
fn spawn(work: impl FnOnce() + Send + 'static) {
    let work = std::sync::Arc::new(std::sync::Mutex::new(Some(work)));
    let theirs = work.clone();
    let started = std::thread::Builder::new()
        .name("lil-bundle-reader".to_string())
        .spawn(move || {
            if let Some(work) = theirs.lock().ok().and_then(|mut w| w.take()) {
                work();
            }
        });
    if started.is_err()
        && let Some(work) = work.lock().ok().and_then(|mut w| w.take())
    {
        work();
    }
}
