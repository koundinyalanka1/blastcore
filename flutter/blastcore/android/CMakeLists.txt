cmake_minimum_required(VERSION 3.18)
project(sega_host C)
set(CMAKE_C_STANDARD 11)
set(ROOT ${CMAKE_CURRENT_SOURCE_DIR}/..)
set(RC ${ROOT}/third_party/rcheevos)

# Rust player library, built by tool/build_android.sh into jniLibs.
add_library(blastcore SHARED IMPORTED)
set_target_properties(blastcore PROPERTIES IMPORTED_LOCATION
    ${CMAKE_CURRENT_SOURCE_DIR}/src/main/jniLibs/${ANDROID_ABI}/libblastcore.so)

file(GLOB RC_SOURCES ${RC}/src/*/*.c)
add_library(sega_host SHARED ${ROOT}/src/sega_ra.c ${ROOT}/src/sega_android.c ${RC_SOURCES})
target_include_directories(sega_host PRIVATE ${ROOT}/src ${RC}/include ${RC}/src)
target_compile_definitions(sega_host PRIVATE RC_CLIENT_SUPPORTS_HASH)
target_compile_options(sega_host PRIVATE -O2 -w)
target_link_options(sega_host PRIVATE -Wl,-z,max-page-size=16384)
target_link_libraries(sega_host blastcore android log aaudio)
