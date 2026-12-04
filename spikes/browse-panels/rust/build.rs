use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    // QML module "BrowseBridge": AssetModel, the grid's list model.
    CxxQtBuilder::new_qml_module(QmlModule::new("BrowseBridge"))
        .qt_module("Qml")
        .files(["src/model.rs"])
        .build();
}
