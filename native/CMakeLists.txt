cmake_minimum_required(VERSION 3.16)
project(tonic_native LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

# AOSP bionic uses C11 _Atomic inside C++ headers, which requires Clang.
if(NOT CMAKE_CXX_COMPILER_ID MATCHES "Clang")
  message(FATAL_ERROR
    "native/ requires Clang (found ${CMAKE_CXX_COMPILER_ID}). "
    "AOSP bionic does not build with GCC.")
endif()

if(NOT TONIC_LINKER_DIR)
  set(TONIC_LINKER_DIR ${CMAKE_CURRENT_SOURCE_DIR}/../third_party/mcpelauncher-linker)
endif()

# Keep -Werror on Tonic's own targets without letting warnings from third_party
# headers fail Tonic compilation.
function(tonic_mark_imported_includes_system target)
  get_target_property(_tonic_dirs ${target} INTERFACE_INCLUDE_DIRECTORIES)
  if(_tonic_dirs)
    set_target_properties(${target} PROPERTIES INTERFACE_INCLUDE_DIRECTORIES "")
    foreach(_tonic_dir IN LISTS _tonic_dirs)
      if(_tonic_dir MATCHES "^\\$<")
        target_include_directories(${target} SYSTEM INTERFACE "${_tonic_dir}")
      else()
        target_include_directories(${target} SYSTEM INTERFACE
          "$<BUILD_INTERFACE:${_tonic_dir}>")
      endif()
    endforeach()
  endif()
endfunction()

add_subdirectory(${TONIC_LINKER_DIR}
                 ${CMAKE_CURRENT_BINARY_DIR}/mcpelauncher-linker)
tonic_mark_imported_includes_system(linker)

# Override upstream PATH_MAX=256 so fortified glibc realpath/readlink calls on
# host paths do not abort on stack buffer checks.
get_target_property(_linker_defs linker COMPILE_DEFINITIONS)
list(REMOVE_ITEM _linker_defs "PATH_MAX=256")
list(APPEND _linker_defs "PATH_MAX=4096")
set_target_properties(linker PROPERTIES COMPILE_DEFINITIONS "${_linker_defs}")

add_library(tonic_linker_shim STATIC shim.cpp thread_trace.cpp)
target_link_libraries(tonic_linker_shim PUBLIC linker pthread)
target_compile_options(tonic_linker_shim PRIVATE -Wall -Wextra -Werror)

add_library(tonic_elf_probe STATIC elf_probe.cpp)
target_compile_options(tonic_elf_probe PRIVATE -Wall -Wextra -Werror)

set(JNIVM_ENABLE_DEBUG ON CACHE BOOL "" FORCE)
option(TONIC_JNI_TRACE "Log every JNI call libjnivm handles (very slow)" OFF)
set(JNIVM_ENABLE_TRACE ${TONIC_JNI_TRACE} CACHE BOOL "" FORCE)
set(JNIVM_ENABLE_TESTS OFF CACHE BOOL "" FORCE)
set(JNIVM_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)

add_library(logger STATIC jnivm_logger/log.cpp)
target_include_directories(logger PUBLIC ${CMAKE_CURRENT_SOURCE_DIR}/jnivm_logger)
target_compile_options(logger PRIVATE -Wall -Wextra -Werror)

add_subdirectory(${CMAKE_CURRENT_SOURCE_DIR}/../third_party/libjnivm
                 ${CMAKE_CURRENT_BINARY_DIR}/libjnivm EXCLUDE_FROM_ALL)
tonic_mark_imported_includes_system(jnivm)

add_library(tonic_egl_headless STATIC egl_headless.cpp egl_window.cpp)
target_link_libraries(tonic_egl_headless PUBLIC ${CMAKE_DL_LIBS} pthread)
target_compile_options(tonic_egl_headless PRIVATE -Wall -Wextra -Werror)

add_library(tonic_aaudio STATIC aaudio.cpp)
target_compile_options(tonic_aaudio PRIVATE -Wall -Wextra -Werror)
target_link_libraries(tonic_aaudio PUBLIC pthread)

add_library(tonic_opensl STATIC opensles.cpp)
target_compile_options(tonic_opensl PRIVATE -Wall -Wextra -Werror)
target_link_libraries(tonic_opensl PUBLIC pthread)

add_library(tonic_audio_smoke STATIC audio_smoke.cpp)
target_link_libraries(tonic_audio_smoke PUBLIC tonic_aaudio tonic_opensl)
target_compile_options(tonic_audio_smoke PRIVATE -Wall -Wextra -Werror)

# Non-audio, non-desktop Bionic/glibc boundary shims adapted from Cordial.
# legacy_stdio.cpp calls back into Rust's `cordial_legacy_sf_base/stride`,
# which is exported by tonic-runtime's bionic module; native CTest does not
# link this archive directly.
add_library(tonic_liblog STATIC
  liblog.cpp
  system_paths.cpp
  netdb_compat.cpp
  foreign_alloc.cpp
  legacy_stdio.cpp)
target_compile_options(tonic_liblog PRIVATE -Wall -Wextra -Werror)
target_link_libraries(tonic_liblog PUBLIC pthread)

# libjnivm Android framework + virtual GameActivity bridge.
add_library(tonic_jni_shim STATIC
  jni_shim.cpp
  android_classes.cpp
  device_profile.cpp
  game_activity.cpp
  init_params.cpp
  cookies.cpp
  deeplink.cpp
  messagebus.cpp
  permissions_transport.cpp
  local_storage.cpp
  platform_classes.cpp
  battery.cpp
  unanswered_classes.cpp
  desktop_stubs.cpp)
target_link_libraries(tonic_jni_shim PUBLIC jnivm logger tonic_aaudio)
target_compile_options(tonic_jni_shim PRIVATE -Wall -Wextra -Werror)

install(TARGETS tonic_linker_shim tonic_jni_shim tonic_elf_probe
        tonic_egl_headless tonic_aaudio tonic_opensl tonic_audio_smoke
        tonic_liblog jnivm logger linker
        ARCHIVE DESTINATION lib)

option(TONIC_BUILD_NATIVE_TESTS "Build and run native C++ smoke tests" OFF)
if(TONIC_BUILD_NATIVE_TESTS)
  enable_testing()
  add_executable(tonic_native_test test_native.cpp)
  target_link_libraries(tonic_native_test PRIVATE
    tonic_linker_shim
    tonic_jni_shim
    tonic_elf_probe
    tonic_egl_headless
    tonic_liblog
    z
    dl
    pthread)
  target_compile_options(tonic_native_test PRIVATE -Wall -Wextra -Werror -UNDEBUG)
  add_test(NAME tonic_native_test COMMAND tonic_native_test)

  add_executable(tonic_headless_test test_headless.cpp)
  target_link_libraries(tonic_headless_test PRIVATE
    tonic_egl_headless
    tonic_aaudio
    tonic_opensl
    tonic_jni_shim
    ${CMAKE_DL_LIBS}
    pthread)
  target_compile_options(tonic_headless_test PRIVATE -Wall -Wextra -Werror -UNDEBUG)
  add_test(NAME tonic_headless_test COMMAND tonic_headless_test)

  add_executable(tonic_foreign_alloc_test foreign_alloc_test.cpp foreign_alloc.cpp)
  target_compile_options(tonic_foreign_alloc_test PRIVATE -Wall -Wextra -Werror -UNDEBUG)
  add_test(NAME tonic_foreign_alloc_test COMMAND tonic_foreign_alloc_test)

  add_executable(tonic_x11_test test_x11_window.cpp)
  target_link_libraries(tonic_x11_test PRIVATE
    tonic_egl_headless
    ${CMAKE_DL_LIBS}
    pthread)
  target_compile_options(tonic_x11_test PRIVATE -Wall -Wextra -Werror -UNDEBUG)
  add_test(NAME tonic_x11_test COMMAND tonic_x11_test)
endif()
