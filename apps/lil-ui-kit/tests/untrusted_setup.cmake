# tst_untrusted_qml's fixture (cmake -P): a file outside the worktree and every test folder,
# OUTSIDE/outside.txt, and a junction LINK that points at OUTSIDE from inside the test's build
# output folder. The test then checks that neither reaches untrusted QML.
file(WRITE "${OUTSIDE}/outside.txt" "outside the worktree\n")
get_filename_component(lil_link_parent "${LINK}" DIRECTORY)
file(MAKE_DIRECTORY "${lil_link_parent}")
file(TO_NATIVE_PATH "${LINK}" lil_link)
file(TO_NATIVE_PATH "${OUTSIDE}" lil_outside)
# rmdir takes away the junction itself, never what it points at.
if(IS_SYMLINK "${LINK}" OR IS_DIRECTORY "${LINK}")
    execute_process(COMMAND cmd /c rmdir "${lil_link}" RESULT_VARIABLE lil_removed)
endif()
execute_process(COMMAND cmd /c mklink /J "${lil_link}" "${lil_outside}"
    RESULT_VARIABLE lil_made OUTPUT_QUIET)
if(NOT lil_made EQUAL 0)
    message(FATAL_ERROR "mklink /J ${lil_link} ${lil_outside} failed: ${lil_made}")
endif()
