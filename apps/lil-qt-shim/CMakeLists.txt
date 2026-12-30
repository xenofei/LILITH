# The C++ shim (APP-030): window activation, the dock factory, the live-preview image provider and
# the Qt log bridge, as a DLL beside the exe. GuiPrivate stays private to it; KDDockWidgets' Qt
# Quick frontend uses QuickPrivate. Both bind to the exact Qt build, which QA-077's pair check
# pins.
find_package(Qt6 REQUIRED COMPONENTS GuiPrivate)

qt_add_library(lil-qt-shim SHARED
    include/lilshim/shim_global.h
    include/lilshim/Activation.h src/Activation.cpp
    include/lilshim/DockFactory.h src/DockFactory.cpp
    include/lilshim/LogBridge.h src/LogBridge.cpp
    include/lilshim/PreviewProvider.h src/PreviewProvider.cpp)
target_compile_definitions(lil-qt-shim PRIVATE LILSHIM_BUILD)
target_include_directories(lil-qt-shim PUBLIC ${CMAKE_CURRENT_SOURCE_DIR}/include)
target_link_libraries(lil-qt-shim
    PUBLIC Qt6::Core Qt6::Gui Qt6::Quick KDAB::kddockwidgets
    PRIVATE Qt6::GuiPrivate)

# Lilith.Shim: the LilShim singleton for QML. A static module (backing library and plugin),
# linked into lil-image.exe and the test executable, so nothing of it is deployed (Ruling Q8).
qt_add_qml_module(lil-qt-shim-qml
    URI Lilith.Shim
    VERSION 1.0
    STATIC
    SOURCES src/LilShim.h src/LilShim.cpp)
target_link_libraries(lil-qt-shim-qml PRIVATE lil-qt-shim Qt6::Qml)
target_include_directories(lil-qt-shim-qml PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/src)
# Task 18: the GUI-thread stall watchdog and the font warm-up (in the DLL), and DockLayout,
# KDDockWidgets' LayoutSaver for QML (APP-003), in Lilith.Shim; it reads the platform's normal
# window geometry (GuiPrivate).
target_sources(lil-qt-shim PRIVATE include/lilshim/StallWatchdog.h src/StallWatchdog.cpp)
target_sources(lil-qt-shim-qml PRIVATE src/LayoutBridge.h src/LayoutBridge.cpp)
target_link_libraries(lil-qt-shim-qml PRIVATE Qt6::GuiPrivate KDAB::kddockwidgets)
# Plan 4c: Copy and drag-out (APP-068 to APP-070): the export sink, which the app's main points at
# lil_qt's exports (in the DLL), and Clipboard, the MIME data and the drag (in Lilith.Shim).
target_sources(lil-qt-shim PRIVATE include/lilshim/ExportSink.h src/ExportSink.cpp)
target_sources(lil-qt-shim-qml PRIVATE src/ClipboardBridge.h src/ClipboardBridge.cpp)
# Task 18, fix round 2: the bundled UI face (Inter 4.1, OFL-1.1; NOTICE section 7), as a Qt
# resource of the DLL, and the call that loads it (lilshim::applyThemeFont).
target_sources(lil-qt-shim PRIVATE include/lilshim/Fonts.h src/Fonts.cpp)
qt_add_resources(lil-qt-shim lil-fonts
    PREFIX /lilith/fonts
    BASE fonts
    FILES fonts/inter/Inter-Regular.ttf fonts/inter/Inter-Bold.ttf)
# Plan 4c close-out: Shift+F10, which Windows sends as a keyboard context menu event, as the Menu key
# (in the DLL; lil-image's main and the QML test runner install it).
target_sources(lil-qt-shim PRIVATE include/lilshim/ContextMenuKey.h src/ContextMenuKey.cpp)
# Task 38, part 5 (log-only): a 1 s C++ heartbeat that logs when the shell's 1 s QML Timer falls
# more than 3 s behind it (in the DLL; it reads the render loop, QuickPrivate), and QmlTimerWatch,
# the same decision on a test's clock (in Lilith.Shim).
find_package(Qt6 REQUIRED COMPONENTS QuickPrivate)
target_sources(lil-qt-shim PRIVATE include/lilshim/QmlTimerWatch.h src/QmlTimerWatch.cpp)
target_link_libraries(lil-qt-shim PRIVATE Qt6::QuickPrivate)
target_sources(lil-qt-shim-qml PRIVATE src/QmlTimerWatchBridge.h src/QmlTimerWatchBridge.cpp)
# Plan DF: a session's first input and the QML files it loaded, for the good runs of an app's own
# findings (in the DLL).
target_sources(lil-qt-shim PRIVATE include/lilshim/SessionWatch.h src/SessionWatch.cpp)
# Task 25: KDDockWidgets' version for LilShim.componentVersions (it has no version constant of its
# own to include); apps/lil-web gives the WebEngine version beside it.
file(STRINGS ${kddockwidgets_SOURCE_DIR}/version.txt LIL_KDDW_VERSION LIMIT_COUNT 1)
target_compile_definitions(lil-qt-shim-qml PRIVATE LIL_KDDW_VERSION="${LIL_KDDW_VERSION}")
# Plan 4e, Task 5: NoteSource, LilShim.describeItem (QA-091, QA-093). It reads QQmlData and the QML
# type registry (spike 14), so Lilith.Shim links QmlPrivate; NoteSource.cpp is the only file that
# includes its headers.
find_package(Qt6 REQUIRED COMPONENTS QmlPrivate)
target_sources(lil-qt-shim-qml PRIVATE src/NoteSource.h src/NoteSource.cpp)
target_link_libraries(lil-qt-shim-qml PRIVATE Qt6::QmlPrivate)
# Plan 4e, Task 6: NotePicker, LilShim.picker (QA-091): one application-wide event filter while
# picking, and an overlay item in the hovered window.
target_sources(lil-qt-shim-qml PRIVATE src/NotePicker.h src/NotePicker.cpp)
# Plan 4e, Task 8: NoteGrab, LilShim.grabWindow and maskPicture (QA-093): a note's pictures.
target_sources(lil-qt-shim-qml PRIVATE src/NoteGrab.h src/NoteGrab.cpp)
# Plan 6c, Task 11: SheetOut (in Lilith.Shim), the Backups panel's recovery sheet written to the file
# its FileDialog picked, or printed through the system's print dialog and GDI (SheetPrint.cpp), so
# the app needs neither Qt Widgets nor Qt PrintSupport.
target_sources(lil-qt-shim-qml PRIVATE src/SheetOut.h src/SheetOut.cpp src/SheetPrint.h src/SheetPrint.cpp)
target_link_libraries(lil-qt-shim-qml PRIVATE comdlg32 gdi32)
