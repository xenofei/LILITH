# Browse-panels spike (plan 4c, Task 0; docs/spikes/13-browse-panels.md): a GridView of 10,000
# rows fed by a Rust list model (cxx-qt), OD-16's tiles drawn with the UI kit's own files, a key
# check inside a KDDockWidgets dock, and a drag through a shim that runs the app's own stall
# watchdog. Outside the `dev` preset, as spikes/app-shell is.
#
#   . spikes/toolchain/env.ps1
#   cmake -S spikes/browse-panels -B spikes/browse-panels/build/cmake -G Ninja -DCMAKE_BUILD_TYPE=RelWithDebInfo
#   cmake --build spikes/browse-panels/build/cmake
#
# run-spike.ps1 does both.
cmake_minimum_required(VERSION 3.24)
project(browse_panels_spike LANGUAGES CXX)

# Rust always links the release MSVC runtime, so everything else does too.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreadedDLL")
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/bin)
# Each QML module's qmldir in a folder of its own (qml/Lilith/UiKit, qml/BrowseSpike).
set(QT_QML_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/qml)

find_package(Qt6 6.12.0 EXACT REQUIRED COMPONENTS Core Gui Qml Quick QuickTemplates2 Test)
message(STATUS "Qt ${Qt6_VERSION} at ${Qt6_DIR}")
qt_standard_project_setup(REQUIRES 6.12)

# The repository's apps, whose files the spike compiles unchanged (the shim's watchdog and log
# bridge, the UI kit's theme and controls).
get_filename_component(LIL_REPO "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)

include(FetchContent)

# The root build's pins: Corrosion v0.5.2, cxx-qt-cmake 0.10.0, KDDockWidgets v2.5.0.
FetchContent_Declare(Corrosion
    GIT_REPOSITORY https://github.com/corrosion-rs/corrosion.git
    GIT_TAG a1a1aaa057a5da656c06c3d8505b767a4e941709) # v0.5.2
FetchContent_MakeAvailable(Corrosion)
FetchContent_Declare(CxxQt
    GIT_REPOSITORY https://github.com/KDAB/cxx-qt-cmake.git
    GIT_TAG 64e63f560737b3b7f85ef8267c5918e4b8176d5a) # 0.10.0
FetchContent_MakeAvailable(CxxQt)
set(KDDockWidgets_QT6 ON CACHE BOOL "" FORCE)
set(KDDockWidgets_FRONTENDS "qtquick" CACHE STRING "" FORCE)
set(KDDockWidgets_NO_SPDLOG ON CACHE BOOL "" FORCE)
set(KDDockWidgets_EXAMPLES OFF CACHE BOOL "" FORCE)
set(KDDockWidgets_TESTS OFF CACHE BOOL "" FORCE)
FetchContent_Declare(KDDockWidgets
    GIT_REPOSITORY https://github.com/KDAB/KDDockWidgets.git
    GIT_TAG 884b00a36528552060aae01ee80cbb6e0df4b5ef) # v2.5.0
FetchContent_MakeAvailable(KDDockWidgets)

# The Rust crate (AssetModel) and its QML module BrowseBridge.
cxx_qt_import_crate(
    MANIFEST_PATH rust/Cargo.toml
    CRATES browse_panels_bridge
    LOCKED
    QT_MODULES Qt6::Core Qt6::Gui Qt6::Qml)
cxx_qt_import_qml_module(browse_panels_bridge_qml
    URI "BrowseBridge"
    SOURCE_CRATE browse_panels_bridge)

# The spike's shim DLL: the app's StallWatchdog.cpp, LogBridge.cpp and Fonts.cpp (with the bundled
# Inter faces as the same resource), unchanged, and the drag.
qt_add_library(browse_spike_shim SHARED
    ${LIL_REPO}/apps/lil-qt-shim/include/lilshim/shim_global.h
    ${LIL_REPO}/apps/lil-qt-shim/include/lilshim/LogBridge.h
    ${LIL_REPO}/apps/lil-qt-shim/src/LogBridge.cpp
    ${LIL_REPO}/apps/lil-qt-shim/include/lilshim/StallWatchdog.h
    ${LIL_REPO}/apps/lil-qt-shim/src/StallWatchdog.cpp
    ${LIL_REPO}/apps/lil-qt-shim/include/lilshim/Fonts.h
    ${LIL_REPO}/apps/lil-qt-shim/src/Fonts.cpp
    shim/SpikeDrag.h shim/SpikeDrag.cpp)
qt_add_resources(browse_spike_shim lil-fonts
    PREFIX /lilith/fonts
    BASE ${LIL_REPO}/apps/lil-qt-shim/fonts
    FILES ${LIL_REPO}/apps/lil-qt-shim/fonts/inter/Inter-Regular.ttf ${LIL_REPO}/apps/lil-qt-shim/fonts/inter/Inter-Bold.ttf)
target_compile_definitions(browse_spike_shim PRIVATE LILSHIM_BUILD BROWSE_SHIM_BUILD)
target_include_directories(browse_spike_shim PUBLIC ${LIL_REPO}/apps/lil-qt-shim/include ${CMAKE_CURRENT_SOURCE_DIR}/shim)
target_link_libraries(browse_spike_shim PUBLIC Qt6::Core Qt6::Gui Qt6::Quick)

# Lilith.UiKit, the files the tiles and the key check use, from apps/lil-ui-kit/qml unchanged
# (same paths inside the module, so LButton's "../core/CoreGate.js" resolves).
set(UIKIT ${LIL_REPO}/apps/lil-ui-kit/qml)
set(UIKIT_FILES Theme.qml controls/LBadge.qml controls/LButton.qml controls/LTextField.qml core/CoreGate.js)
set(UIKIT_PATHS "")
foreach(f ${UIKIT_FILES})
    set_source_files_properties(${UIKIT}/${f} PROPERTIES QT_RESOURCE_ALIAS ${f})
    list(APPEND UIKIT_PATHS ${UIKIT}/${f})
endforeach()
set_source_files_properties(${UIKIT}/Theme.qml PROPERTIES QT_QML_SINGLETON_TYPE TRUE)
qt_add_qml_module(spike_uikit
    URI Lilith.UiKit
    VERSION 1.0
    STATIC
    QML_FILES ${UIKIT_PATHS})
target_link_libraries(spike_uikit PRIVATE Qt6::Quick Qt6::QuickTemplates2)

# The program and its QML module BrowseSpike.
qt_add_executable(browse_panels_spike main.cpp Probe.h Probe.cpp DragDriver.h DragDriver.cpp)
# A console program, so run-spike.ps1 reads what it prints.
set_target_properties(browse_panels_spike PROPERTIES WIN32_EXECUTABLE OFF)
qt_add_qml_module(browse_panels_spike
    URI BrowseSpike
    VERSION 1.0
    QML_FILES qml/GridSpike.qml qml/Tile.qml qml/KeysSpike.qml qml/DragSpike.qml)
target_link_libraries(browse_panels_spike PRIVATE
    Qt6::Gui Qt6::Qml Qt6::Quick Qt6::Test
    KDAB::kddockwidgets
    browse_spike_shim
    spike_uikitplugin
    browse_panels_bridge_qml
    winmm psapi)
