# Checks crates/lil-core/src/diagnostics/suite_qml.txt against the QML files CMake builds
# (test suite_qml_list_matches_cmake, label deploy; the root CMakeLists.txt lists the files):
#   cmake -DQRCS=<file listing Qt's generated .qrc files> -DSRC=<source dir> -DLIST=<the list>
#         -DNEW=<where to write the list's new text> -P check_suite_qml.cmake
# It takes each .qml, .js and .mjs file of the .qrc files, repo-relative with /, and fails when
# the sorted set differs from the list's lines, writing the list's new text to NEW (copy it
# over the list) and printing it. It
# fails too when it finds none: Qt may have renamed the property or changed the .qrc format.
# It can't see QML CMake doesn't build: a build.rs (cxx-qt) module's, QML read from disk, or a
# hand-written .qrc (none exists).
file(STRINGS "${QRCS}" qrcs)
set(found "")
foreach(qrc IN LISTS qrcs)
    file(READ "${qrc}" text)
    string(REGEX MATCHALL "<file[^>]*>[^<]+</file>" entries "${text}")
    foreach(entry IN LISTS entries)
        string(REGEX REPLACE "^<file[^>]*>([^<]+)</file>$" "\\1" path "${entry}")
        if(path MATCHES "\\.(qml|js|mjs)$")
            file(RELATIVE_PATH rel "${SRC}" "${path}")
            if(rel MATCHES "^\\.\\./" OR IS_ABSOLUTE "${rel}")
                message(FATAL_ERROR "${qrc} builds a QML file outside the source tree: ${path}")
            endif()
            list(APPEND found "${rel}")
        endif()
    endforeach()
endforeach()
list(REMOVE_DUPLICATES found)
list(SORT found)
list(LENGTH found count)
if(count EQUAL 0)
    message(FATAL_ERROR "No QML file in the .qrc files Qt generated (${QRCS}): has Qt renamed "
        "the target property _qt_generated_qrc_files or changed the .qrc format? Fix the "
        "listing in the root CMakeLists.txt.")
endif()
file(STRINGS "${LIST}" listed REGEX "[^ \t]")
list(SORT listed)
if(NOT found STREQUAL listed)
    set(added "${found}")
    if(listed)
        list(REMOVE_ITEM added ${listed})
    endif()
    set(removed "${listed}")
    list(REMOVE_ITEM removed ${found})
    list(JOIN found "\n" new_text)
    file(WRITE "${NEW}" "${new_text}\n")
    message(FATAL_ERROR "${LIST} is not the QML files CMake builds.\nadded: ${added}\n"
        "removed: ${removed}\nCopy ${NEW} over it; its text:\n${new_text}\n")
endif()
message(STATUS "${LIST} matches the ${count} QML files CMake builds")
