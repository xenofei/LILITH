# The Qt Quick Tests (QA-068): one executable, one CTest test per tst_*.qml (each in its own
# process), label qml. A new tst_*.qml, grab_*.qml or bench_*.qml in tests/ or ../bench needs no
# change here: the closing block at the end registers it by its file name (P4c-R33).
# Network: the runner counts the QML engine's network requests (tst_controls).
find_package(Qt6 REQUIRED COMPONENTS Network)
# CorePrivate: TestInput.appEventFilterCount reads the application's list of event filters
# (tst_note_picker).
find_package(Qt6 REQUIRED COMPONENTS CorePrivate)
qt_add_executable(tst_lil_ui_kit main.cpp)
# A console program (qt_standard_project_setup makes WIN32 executables), so it runs from a
# terminal like any test.
set_target_properties(tst_lil_ui_kit PROPERTIES WIN32_EXECUTABLE OFF)
# The worktree, which untrusted mode (LIL_UNTRUSTED_QML, main.cpp) lets the tests read.
target_compile_definitions(tst_lil_ui_kit PRIVATE LIL_SOURCE_DIR="${CMAKE_SOURCE_DIR}")
target_link_libraries(tst_lil_ui_kit PRIVATE
    Qt6::Gui Qt6::Qml Qt6::Quick Qt6::QuickTest Qt6::Network Qt6::CorePrivate
    KDAB::kddockwidgets
    lil-qt-shim
    lil-ui-kitplugin
    lil-qt-shim-qmlplugin
    lil_qt_qml)
# Lilith.Web is loaded at run time from bin/Lilith/Web.
add_dependencies(tst_lil_ui_kit lil-web)

# The tests run against the Qt pair's own DLLs.
set(LIL_QT_BIN_DIR "$<TARGET_FILE_DIR:Qt6::Core>")

function(lil_qml_test name file)
    add_test(NAME ${name} COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/${file})
    set_tests_properties(${name} PROPERTIES
        LABELS qml
        TIMEOUT 300
        # QtTest writes to the debugger, not stderr, when no console is attached (CTest, CI).
        ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1"
        ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
endfunction()

lil_qml_test(tst_boot tst_boot.qml)
lil_qml_test(lazy_web tst_lazy_web.qml)
lil_qml_test(tst_core_call tst_core_call.qml)
lil_qml_test(tst_json_list_model tst_json_list_model.qml)
lil_qml_test(tst_event_log tst_event_log.qml)
lil_qml_test(tst_preview tst_preview.qml)

# lil_qt's e2e tests (crates/lil-qt/tests/e2e.rs) against a real test-channel core. Corrosion
# builds no test targets, so cargo builds and runs them, with QMAKE naming the Qt pair's qmake
# for cxx-qt-build (about 4 minutes the first time). Label qml, so the qml presets run it. One
# test at a time: each starts a core and a Qt event loop, and the progress test measures arrival
# times, which parallel tests would load.
add_test(NAME lil_qt_e2e
    COMMAND cargo test --locked -p lil_qt --features qt --test e2e -- --test-threads=1
    WORKING_DIRECTORY ${CMAKE_SOURCE_DIR})
set_tests_properties(lil_qt_e2e PROPERTIES
    LABELS qml
    TIMEOUT 900
    ENVIRONMENT "QMAKE=$<TARGET_FILE:Qt6::qmake>"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# lil_qt's own unit tests behind the qt feature (crates/lil-qt/src/qt/runtime/tests.rs: the
# GUI fold and its outcomes, the refused-hello cause, the core build id). The default-feature build
# the other tiers run doesn't compile that module, so this is where they run. Label qml, so the qml
# presets run it. One test at a time, as lil_qt_e2e.
add_test(NAME lil_qt_runtime_unit
    COMMAND cargo test --locked -p lil_qt --features qt --lib -- --test-threads=1
    WORKING_DIRECTORY ${CMAKE_SOURCE_DIR})
set_tests_properties(lil_qt_runtime_unit PROPERTIES
    LABELS qml
    TIMEOUT 900
    ENVIRONMENT "QMAKE=$<TARGET_FILE:Qt6::qmake>"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Task 18: the shell's theme, controls, accessibility walk and layout.
lil_qml_test(tst_theme tst_theme.qml)
lil_qml_test(tst_controls tst_controls.qml)
lil_qml_test(tst_a11y tst_a11y.qml)
lil_qml_test(tst_layout tst_layout.qml)
# The offscreen grabs (label grabs): build/<preset>/grabs/<panel>-<state>.png, or LIL_GRAB_DIR.
# The offscreen platform reads fonts from QT_QPA_FONTDIR (else Qt's own lib/fonts, which Qt no
# longer ships): Windows' fonts, so the reviewer reads the text.
file(TO_CMAKE_PATH "$ENV{WINDIR}/Fonts" LIL_WINDOWS_FONTS)
add_test(NAME grab_shell COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_shell.qml)
set_tests_properties(grab_shell PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# The shell's tests and grabs run on one offscreen screen of 1280 x 800 (the offscreen platform's
# configfile, read from each test's working folder: a path with a drive letter would break the
# platform argument at its colon), so the shell isn't clamped below its 1280 x 800 and a
# maximized window differs from a normal one. The windows have no frame margins there, so the
# 1280 x 800 window fits the screen exactly; the frame clamp is lil_qt's own test's.
configure_file(offscreen-screen.json ${CMAKE_CURRENT_BINARY_DIR}/offscreen-screen.json COPYONLY)
set_property(TEST tst_boot tst_theme tst_controls tst_a11y tst_layout grab_shell APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")

# Task 19: the shell's open requests and the Opened card, on the same offscreen screen.
lil_qml_test(tst_open_card tst_open_card.qml)
add_test(NAME grab_open_card COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_open_card.qml)
set_tests_properties(grab_open_card PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
# lil-image's own launch path to the shell: this runner claims a test channel's pipe and starts
# itself again as the second launch (main.cpp's --forward-launch).
lil_qml_test(tst_launch tst_launch.qml)
set_property(TEST tst_open_card grab_open_card tst_launch APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")

# The stall watchdog's check: offscreen whatever the preset. It asserts behaviour (a 300 ms block
# gives at least one gui_stall and one gui_stall_stack), not a budget, so it is labelled qml and
# the pull request tier runs it; the name stays.
add_test(NAME bench_stall_watchdog COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/bench_stall_watchdog.qml)
set_tests_properties(bench_stall_watchdog PROPERTIES
    LABELS qml
    TIMEOUT 120
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_PLATFORM=offscreen"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# KDDockWidgets #757 on the windows platform (label onscreen): it shows and maximizes windows, so
# no preset runs it; run it in a hands-off stretch (tools/sandbox/hands-off.ps1).
add_test(NAME onscreen_layout COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/onscreen_layout.qml)
set_tests_properties(onscreen_layout PROPERTIES
    LABELS onscreen
    TIMEOUT 120
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Task 24: the Usage & spend panel; its float test makes a shell, so it runs on the 1280 x 800
# offscreen screen.
lil_qml_test(tst_usage tst_usage.qml)
set_property(TEST tst_usage APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
add_test(NAME grab_usage COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_usage.qml)
set_tests_properties(grab_usage PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
set_property(TEST grab_usage APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")

# Task 23: the Hardware panel, on the shell's 1280 x 800 offscreen screen (it floats the panel).
lil_qml_test(tst_hardware tst_hardware.qml)
set_property(TEST tst_hardware APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
# The Hardware panel's grabs (label grabs), as grab_shell's.
add_test(NAME grab_hardware COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_hardware.qml)
set_tests_properties(grab_hardware PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
# The Hardware panel's per-sample cost (label bench): offscreen, on the 1280 x 800 screen.
add_test(NAME bench_hardware COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/bench_hardware.qml)
set_tests_properties(bench_hardware PROPERTIES
    LABELS bench
    TIMEOUT 120
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Task 22: the Jobs panel and the cost and time chip; the panel tests make shells too, so they
# run on the 1280 x 800 offscreen screen.
lil_qml_test(tst_jobs_panel tst_jobs_panel.qml)
lil_qml_test(tst_cost_chip tst_cost_chip.qml)
set_property(TEST tst_jobs_panel APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
add_test(NAME grab_jobs COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_jobs.qml)
set_tests_properties(grab_jobs PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
set_property(TEST grab_jobs APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
# Task 20: the top bar and the banners, whose shells run on the 1280 x 800 offscreen screen.
lil_qml_test(tst_top_bar tst_top_bar.qml)
lil_qml_test(tst_banners tst_banners.qml)
set_property(TEST tst_top_bar tst_banners APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
add_test(NAME grab_top_bar COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_top_bar.qml)
set_tests_properties(grab_top_bar PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
# The top bar beside the Jobs panel (label bench), under the panel's limit.
add_test(NAME bench_top_bar COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/bench_top_bar.qml)
set_tests_properties(bench_top_bar PROPERTIES
    LABELS bench
    TIMEOUT 120
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
# The Jobs panel's GUI-thread cost (label bench): offscreen on the 1280 x 800 screen.
add_test(NAME bench_jobs_panel COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/bench_jobs_panel.qml)
set_tests_properties(bench_jobs_panel PROPERTIES
    LABELS bench
    TIMEOUT 120
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Task 25: the Diagnostics and Backups panels, on the shell's 1280 x 800 offscreen screen (the
# float test makes a shell).
lil_qml_test(tst_diagnostics tst_diagnostics.qml)
set_property(TEST tst_diagnostics APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
add_test(NAME grab_diagnostics COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_diagnostics.qml)
set_tests_properties(grab_diagnostics PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Task 21: the Confirmations panel, the cap prompt and the confirm window; the panel's test makes a
# shell, so they run on the 1280 x 800 offscreen screen.
lil_qml_test(tst_confirmations tst_confirmations.qml)
lil_qml_test(tst_cap_prompt tst_cap_prompt.qml)
lil_qml_test(tst_confirm_window tst_confirm_window.qml)
set_property(TEST tst_confirmations tst_cap_prompt tst_confirm_window APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
add_test(NAME grab_confirmations COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_confirmations.qml)
set_tests_properties(grab_confirmations PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
# Task 26: Home, which makes shells, on the 1280 x 800 offscreen screen.
lil_qml_test(tst_home tst_home.qml)
set_property(TEST tst_home APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
add_test(NAME grab_home COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_home.qml)
set_tests_properties(grab_home PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Task 27: the Settings panel and the first-start card, whose shells run on the 1280 x 800 offscreen
# screen.
lil_qml_test(tst_settings tst_settings.qml)
lil_qml_test(tst_first_start tst_first_start.qml)
set_property(TEST tst_settings tst_first_start APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
add_test(NAME grab_settings COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/grab_settings.qml)
set_tests_properties(grab_settings PROPERTIES
    LABELS grabs
    TIMEOUT 300
    ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Task 29: the whole shell's layout (it makes shells, so on the 1280 x 800 offscreen screen).
lil_qml_test(tst_layout_full tst_layout_full.qml)
set_property(TEST tst_layout_full APPEND PROPERTY
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
# Task 29: the whole shell under the fake feed (label bench), against test-params.toml's budgets
# (LIL_BUDGET_ENV, apps/lil-ui-kit/CMakeLists.txt): the GUI thread's stalls and an event's way to
# the screen. Offscreen on the 1280 x 800 screen; the QML files are in ../bench.
foreach(bench bench_gui_stalls bench_event_to_ui)
    add_test(NAME ${bench} COMMAND tst_lil_ui_kit -input ${CMAKE_CURRENT_SOURCE_DIR}/../bench/${bench}.qml)
    set_tests_properties(${bench} PROPERTIES
        LABELS bench
        TIMEOUT 300
        ENVIRONMENT "QT_FORCE_STDERR_LOGGING=1;QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS};QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json;${LIL_BUDGET_ENV}"
        ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
endforeach()
# Task 29: the shell's workspace paths against a real test-channel core, through the UI. Cargo runs
# the launcher (crates/lil-qt/tests/qml_real_core.rs), which runs this runner as lil-image.exe
# beside the core; label qml, so the qml presets run it. Plan 6c: the same launcher runs
# tst_real_core_backups.qml, the Backups panel's recovery sheet acknowledged to a real core, on a
# channel of its own. Plan FP: and tst_real_core_generate.qml, the Generate panel's requests, with a
# stand-in for ComfyUI.
add_test(NAME tst_real_core
    COMMAND cargo test --locked -p lil_qt --test qml_real_core -- --ignored --nocapture
    WORKING_DIRECTORY ${CMAKE_SOURCE_DIR})
set_tests_properties(tst_real_core PROPERTIES
    LABELS qml
    TIMEOUT 900
    ENVIRONMENT "LIL_QML_RUNNER=$<TARGET_FILE:tst_lil_ui_kit>;LIL_QML_REAL_CORE_TEST=${CMAKE_CURRENT_SOURCE_DIR}/tst_real_core.qml;LIL_QML_REAL_CORE_BACKUPS_TEST=${CMAKE_CURRENT_SOURCE_DIR}/tst_real_core_backups.qml;LIL_QML_REAL_CORE_GENERATE_TEST=${CMAKE_CURRENT_SOURCE_DIR}/tst_real_core_generate.qml"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")

# Plan 4e, Task 5: LilShim.describeItem, at a scale of 1.5 so its rect is checked in device pixels
# (spike 14: QT_SCALE_FACTOR scales offscreen windows, the offscreen config's "dpr" doesn't).
lil_qml_test(tst_note_source tst_note_source.qml)
set_property(TEST tst_note_source APPEND PROPERTY ENVIRONMENT "QT_SCALE_FACTOR=1.5")
# Plan 4e, Task 6: LilShim.picker, at a scale of 1.5 too, so a pick's rect is checked against the
# window's picture in device pixels.
lil_qml_test(tst_note_picker tst_note_picker.qml)
set_property(TEST tst_note_picker APPEND PROPERTY ENVIRONMENT "QT_SCALE_FACTOR=1.5")
# Plan 4e, Task 8: NotesBridge.capture, at a scale of 1.5 on a 3600 x 2025 offscreen screen, so
# its timing test's 2400 x 1350 window fits (a test size, not anyone's screen).
configure_file(offscreen-large-screen.json ${CMAKE_CURRENT_BINARY_DIR}/offscreen-large-screen.json COPYONLY)
lil_qml_test(tst_notes_capture tst_notes_capture.qml)
set_property(TEST tst_notes_capture APPEND PROPERTY ENVIRONMENT
    "QT_SCALE_FACTOR=1.5;QT_QPA_PLATFORM=offscreen:configfile=offscreen-large-screen.json")
# The runner's untrusted mode (LIL_UNTRUSTED_QML, which the note runner's checks and `lil dev notes
# land`'s suites set): always run with it, with the QML_XHR_ALLOW_FILE_* variables the mode takes
# away, a build output folder (LIL_GRAB_DIR) and, from the fixture, a file outside the worktree
# (LIL_UNTRUSTED_OUTSIDE, in the temporary folder) and a junction to it in that output folder.
file(TO_CMAKE_PATH "$ENV{TEMP}/lil-untrusted-qml" LIL_UNTRUSTED_OUTSIDE)
set(LIL_UNTRUSTED_GRABS ${CMAKE_CURRENT_BINARY_DIR}/untrusted-grabs)
add_test(NAME tst_untrusted_qml_setup
    COMMAND ${CMAKE_COMMAND} -DOUTSIDE=${LIL_UNTRUSTED_OUTSIDE} -DLINK=${LIL_UNTRUSTED_GRABS}/link
            -P ${CMAKE_CURRENT_SOURCE_DIR}/untrusted_setup.cmake)
set_tests_properties(tst_untrusted_qml_setup PROPERTIES FIXTURES_SETUP untrusted_qml)
lil_qml_test(tst_untrusted_qml tst_untrusted_qml.qml)
set_property(TEST tst_untrusted_qml APPEND PROPERTY ENVIRONMENT
    "LIL_UNTRUSTED_QML=1;QML_XHR_ALLOW_FILE_READ=1;QML_XHR_ALLOW_FILE_WRITE=1;QT_QPA_PLATFORM=offscreen;LIL_GRAB_DIR=${LIL_UNTRUSTED_GRABS};LIL_UNTRUSTED_OUTSIDE=${LIL_UNTRUSTED_OUTSIDE}")
set_property(TEST tst_untrusted_qml PROPERTY FIXTURES_REQUIRED untrusted_qml)

# The closing block (P4c-R33): every tst_*.qml, grab_*.qml and bench_*.qml of tests/ and ../bench
# whose file no line above names (told by its file name, outside comments, so a test named apart
# from its file, as lazy_web, or run by cargo, as tst_real_core, keeps its registration) is a test
# named after its file, on the 1280 x 800 offscreen screen: tst_ with label qml, as
# lil_qml_test's; grab_ with label grabs, the fonts folder and the grab folder, as grab_shell's;
# bench_ with label bench and the owner's budgets (LIL_BUDGET_ENV). It stays the last block of this
# file, so it sees every line above; the folders are read again at each build (CONFIGURE_DEPENDS).
# It takes out line comments only: bracket comments (#[[ ]]) aren't supported above it.
file(READ ${CMAKE_CURRENT_LIST_FILE} lil_tests_listed)
string(FIND "${lil_tests_listed}" "# The closing block (P4c-R33)" lil_tests_closing)
string(SUBSTRING "${lil_tests_listed}" 0 ${lil_tests_closing} lil_tests_listed)
string(REGEX REPLACE "#[^\n]*" "" lil_tests_listed "${lil_tests_listed}")
file(GLOB lil_tests_found CONFIGURE_DEPENDS
    ${CMAKE_CURRENT_SOURCE_DIR}/tst_*.qml ${CMAKE_CURRENT_SOURCE_DIR}/grab_*.qml
    ${CMAKE_CURRENT_SOURCE_DIR}/bench_*.qml ${CMAKE_CURRENT_SOURCE_DIR}/../bench/tst_*.qml
    ${CMAKE_CURRENT_SOURCE_DIR}/../bench/grab_*.qml ${CMAKE_CURRENT_SOURCE_DIR}/../bench/bench_*.qml)
set(lil_tests_left "")
foreach(lil_test_file IN LISTS lil_tests_found)
    get_filename_component(lil_test_name ${lil_test_file} NAME_WLE)
    # Named above: the file's name, or its stem as a whole word (the benches' foreach names stems).
    if(lil_tests_listed MATCHES "(^|[^A-Za-z0-9_])${lil_test_name}([^A-Za-z0-9_]|$)")
        list(APPEND lil_tests_left ${lil_test_name})
        continue()
    endif()
    add_test(NAME ${lil_test_name} COMMAND tst_lil_ui_kit -input ${lil_test_file})
    set(lil_test_env "QT_FORCE_STDERR_LOGGING=1;QT_QPA_PLATFORM=offscreen:configfile=offscreen-screen.json")
    if(lil_test_name MATCHES "^tst_")
        set(lil_test_label qml)
    elseif(lil_test_name MATCHES "^grab_")
        set(lil_test_label grabs)
        list(APPEND lil_test_env "QT_QPA_FONTDIR=${LIL_WINDOWS_FONTS}" "LIL_GRAB_DEFAULT_DIR=${CMAKE_BINARY_DIR}/grabs")
    else()
        set(lil_test_label bench)
        list(APPEND lil_test_env ${LIL_BUDGET_ENV})
    endif()
    set_tests_properties(${lil_test_name} PROPERTIES
        LABELS ${lil_test_label}
        TIMEOUT 300
        ENVIRONMENT "${lil_test_env}"
        ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${LIL_QT_BIN_DIR}")
endforeach()
# Said in one line, so a file left out because its stem is named above shows in the configure log.
list(JOIN lil_tests_left " " lil_tests_left)
message(STATUS "lil-ui-kit tests: left to the lines above that name them: ${lil_tests_left}")
