//! `InboxCount`, a QML singleton of module `Lilith.Core`: [`crate::inbox_count::inbox_count`] for
//! QML. `InboxCount.read(answerJson)` takes an `inbox.list` answer's JSON text, unparsed
//! (CoreCall's `raw`), and gives `{count, more}`, or `undefined` when the text isn't such an
//! answer (a failed read).

use cxx_qt_lib::{QMap, QMapPair_QString_QVariant, QString, QVariant};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type InboxCount = super::InboxCountRust;

        /// `{count, more}` of the answer `answer_json`, or an invalid QVariant (`undefined`).
        #[qinvokable]
        fn read(self: &InboxCount, answer_json: &QString) -> QVariant;
    }
}

#[derive(Default)]
pub struct InboxCountRust;

impl qobject::InboxCount {
    fn read(&self, answer_json: &QString) -> QVariant {
        let Some(n) = crate::inbox_count::inbox_count(&answer_json.to_string()) else {
            return QVariant::default();
        };
        let mut map = QMap::<QMapPair_QString_QVariant>::default();
        map.insert(
            QString::from("count"),
            QVariant::from(&i32::try_from(n.count).unwrap_or(i32::MAX)),
        );
        map.insert(QString::from("more"), QVariant::from(&n.more));
        QVariant::from(&map)
    }
}
