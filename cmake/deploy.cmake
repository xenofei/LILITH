# Makes the deploy folder (OPS-094, ARCH-114), run by the `deploy` target:
#   cmake -DDEPLOY_DIR=... -DBIN_DIR=... -DSOURCE_DIR=... -DWINDEPLOYQT=... -DKDDW_DLL=...
#         -DSHIM_DLL=... -DWEB_DLL=... -DKDDW_QML_DIR=... -DVC_INSTALL_DIR=... -P deploy.cmake
#
# The order is spike 10's (§7; Ruling Q8):
#   1. our files: the four programs, apps\image.toml, qt.conf, the shim DLL, the KDDockWidgets
#      DLL (windeployqt doesn't copy it), the dynamic Lilith.Web module as Lilith\Web\, and
#      licenses\Inter-OFL.txt, the licence of the fonts the shim DLL carries;
#   2. windeployqt with Task 0's flags plus --no-compiler-runtime (no vc_redist.x64.exe), then
#      qtwebengine_devtools_resources.pak removed (no DevTools in the suite), and the Qt Quick
#      Controls styles nothing here loads removed: their folders and DLLs. Our QML imports Basic;
#      Qt's dialogs, WebEngine's pop-ups and one KDDockWidgets view (the app has its own in its
#      place) import plain QtQuick.Controls, which takes the platform's default, Windows on every
#      Windows (Qt 6.12's QQuickStyleSpec); lil-image clears every QT_* variable, so a user's
#      setting can't pick another. Windows imports Fusion, which imports Basic. So Basic, Fusion,
#      Windows, impl and Native stay; FluentWinUI3, Imagine, Material and Universal go
#      (windeployqt's --no-quickcontrols2<style> leaves the DLLs out but not the QML folders).
#      The deploy fails when a removed style isn't there or a style folder is on neither list.
#      It can't see a changed default: check the default style again when Qt is updated. The
#      dialogs' +<Style> files stay: their qmldir names them;
#   3. the whole Microsoft.VC14*.CRT folder of the newest <VCINSTALLDIR>\Redist\MSVC\14.* whose
#      version is at least 14.44, the toolset that built our binaries (tools/dev-shell.ps1):
#      Microsoft's rule is only that the app-local runtime is never older than that toolset (M-3
#      ruling). deps_walk checks every runtime DLL has one version, at least 14.44. Without such a
#      redist the deploy fails.
foreach(var DEPLOY_DIR BIN_DIR SOURCE_DIR WINDEPLOYQT KDDW_DLL SHIM_DLL WEB_DLL KDDW_QML_DIR VC_INSTALL_DIR)
    if(NOT ${var})
        message(FATAL_ERROR "deploy.cmake: ${var} isn't set")
    endif()
endforeach()
file(TO_CMAKE_PATH "${VC_INSTALL_DIR}" VC_INSTALL_DIR)
file(GLOB redist_candidates LIST_DIRECTORIES true "${VC_INSTALL_DIR}/Redist/MSVC/14.*")
set(redist_dir "")
set(redist_version "")
foreach(candidate ${redist_candidates})
    get_filename_component(version "${candidate}" NAME)
    if(IS_DIRECTORY "${candidate}" AND version MATCHES "^14\\.[0-9]+\\.[0-9]+$"
       AND version VERSION_GREATER_EQUAL "14.44"
       AND (redist_version STREQUAL "" OR version VERSION_GREATER redist_version))
        set(redist_dir "${candidate}")
        set(redist_version "${version}")
    endif()
endforeach()
if(NOT redist_dir)
    message(FATAL_ERROR "deploy.cmake: no VC++ redist of version 14.44 or newer under ${VC_INSTALL_DIR}/Redist/MSVC")
endif()

file(REMOVE_RECURSE "${DEPLOY_DIR}")
file(MAKE_DIRECTORY "${DEPLOY_DIR}/apps" "${DEPLOY_DIR}/Lilith/Web")

# 1. Our files.
foreach(exe lil-image lil-core lil lil-mcp)
    file(COPY "${BIN_DIR}/${exe}.exe" DESTINATION "${DEPLOY_DIR}")
endforeach()
file(COPY "${SOURCE_DIR}/apps/lil-image/image.toml" DESTINATION "${DEPLOY_DIR}/apps")
file(COPY "${SOURCE_DIR}/apps/lil-image/qt.conf" DESTINATION "${DEPLOY_DIR}")
file(COPY "${SHIM_DLL}" "${KDDW_DLL}" DESTINATION "${DEPLOY_DIR}")
# The bundled Inter faces' licence (OFL-1.1 asks every copy of the fonts to carry it).
configure_file("${SOURCE_DIR}/apps/lil-qt-shim/fonts/inter/OFL.txt" "${DEPLOY_DIR}/licenses/Inter-OFL.txt" COPYONLY)
get_filename_component(web_dir "${WEB_DLL}" DIRECTORY)
file(GLOB web_files "${web_dir}/qmldir" "${web_dir}/*.qmltypes" "${web_dir}/*.dll")
file(COPY ${web_files} DESTINATION "${DEPLOY_DIR}/Lilith/Web")

# 2. windeployqt. --qmldir: the QML folders whose imports it deploys (the UI kit's, the web
# module's, KDDockWidgets' views).
execute_process(
    COMMAND "${WINDEPLOYQT}" --release
        --qmldir "${SOURCE_DIR}/apps/lil-ui-kit/qml"
        --qmldir "${SOURCE_DIR}/apps/lil-web/qml"
        --qmldir "${KDDW_QML_DIR}"
        --no-translations --no-opengl-sw --no-system-dxc-compiler --no-ffmpeg
        --no-compiler-runtime
        --skip-plugin-types designer,generic,help,networkinformation,position,qmllint,qmlls,qmltooling,sqldrivers,webview
        --dir "${DEPLOY_DIR}"
        "${DEPLOY_DIR}/lil-image.exe"
    RESULT_VARIABLE wdq_result
    OUTPUT_VARIABLE wdq_output
    ERROR_VARIABLE wdq_output)
file(WRITE "${DEPLOY_DIR}/../windeployqt.log" "${wdq_output}")
if(NOT wdq_result EQUAL 0)
    message(FATAL_ERROR "windeployqt exited ${wdq_result}; its output is in windeployqt.log beside the deploy folder")
endif()
file(REMOVE "${DEPLOY_DIR}/resources/qtwebengine_devtools_resources.pak")
set(styles_dir "${DEPLOY_DIR}/qml/QtQuick/Controls")
set(styles_kept Basic Fusion Windows impl Native)
set(styles_removed FluentWinUI3 Imagine Material Universal)
file(GLOB style_names LIST_DIRECTORIES true RELATIVE "${styles_dir}" "${styles_dir}/*")
foreach(name ${style_names})
    if(IS_DIRECTORY "${styles_dir}/${name}" AND NOT name IN_LIST styles_kept
       AND NOT name IN_LIST styles_removed)
        message(FATAL_ERROR "deploy.cmake: windeployqt deployed the Qt Quick Controls style folder ${name}, which is on neither the keep nor the remove list; decide which and add it")
    endif()
endforeach()
foreach(name ${styles_removed})
    set(style_files "${styles_dir}/${name}" "${DEPLOY_DIR}/Qt6QuickControls2${name}.dll"
        "${DEPLOY_DIR}/Qt6QuickControls2${name}StyleImpl.dll")
    foreach(path ${style_files})
        if(NOT EXISTS "${path}")
            message(FATAL_ERROR "deploy.cmake: ${path} isn't there to remove; check what this Qt deploys of the ${name} style")
        endif()
    endforeach()
    file(REMOVE_RECURSE ${style_files})
endforeach()

# 3. The VC++ runtime, app-local.
file(GLOB crt_dirs LIST_DIRECTORIES true "${redist_dir}/x64/Microsoft.VC14*.CRT")
list(LENGTH crt_dirs crt_count)
if(NOT crt_count EQUAL 1)
    message(FATAL_ERROR "deploy.cmake: expected one Microsoft.VC14*.CRT folder under ${redist_dir}/x64, found ${crt_count}")
endif()
message(STATUS "VC++ runtime ${redist_version} from ${crt_dirs}")
file(GLOB crt_dlls "${crt_dirs}/*.dll")
file(COPY ${crt_dlls} DESTINATION "${DEPLOY_DIR}")

file(GLOB_RECURSE deployed LIST_DIRECTORIES false "${DEPLOY_DIR}/*")
set(bytes 0)
foreach(f ${deployed})
    file(SIZE "${f}" size)
    math(EXPR bytes "${bytes} + ${size}")
endforeach()
list(LENGTH deployed count)
math(EXPR kib "${bytes} / 1024")
message(STATUS "Deployed ${count} files, ${kib} KiB, to ${DEPLOY_DIR}")
