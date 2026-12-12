fn main() {
    // The Qt bridge is generated only with the `qt` feature. Without it this does nothing, so the
    // workspace builds and tests with no Qt installed (P4a-R1).
    #[cfg(feature = "qt")]
    cxx_qt_build::CxxQtBuilder::new_qml_module(cxx_qt_build::QmlModule::new("Lilith.Core"))
        .file("src/qt/mod.rs")
        .file("src/qt/core_object.rs")
        .file("src/qt/layout.rs")
        .cpp_file("src/qt/core_helpers.cpp")
        .file("src/qt/json_list_model.rs")
        .file("src/qt/preview_feed.rs")
        .cpp_file("src/qt/core_link.cpp")
        .cpp_file("src/qt/preview_sink.cpp")
        .file("src/qt/csv_export.rs")
        .file("src/qt/money_text.rs")
        .file("src/qt/hardware.rs")
        .file("src/qt/job_text.rs")
        .file("src/qt/inbox_count.rs")
        .file("src/qt/live_jobs_model.rs")
        .file("src/qt/boot.rs")
        .cpp_file("src/qt/launch_sink.cpp")
        .file("src/qt/bundle_export.rs")
        .file("src/qt/confirm_input.rs")
        .cpp_file("src/qt/pointer_filter.cpp")
        .qt_module("Gui")
        .qt_module("Quick")
        .file("src/qt/setup_bridge.rs")
        .file("src/qt/thumb_client.rs")
        .file("src/qt/asset_list_model.rs")
        .file("src/qt/asset_detail.rs")
        .file("src/qt/exports_bridge.rs")
        .build();
}
