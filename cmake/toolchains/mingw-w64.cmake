set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR x86_64)

find_program(
    JORD_MINGW_C_COMPILER
    NAMES x86_64-w64-mingw32-gcc x86_64-w64-mingw32-clang
)
find_program(
    JORD_MINGW_CXX_COMPILER
    NAMES x86_64-w64-mingw32-g++ x86_64-w64-mingw32-clang++
)

if(NOT JORD_MINGW_C_COMPILER OR NOT JORD_MINGW_CXX_COMPILER)
    message(FATAL_ERROR
        "A MinGW-w64 cross-compiler is required for the Windows release. "
        "Install mingw-w64-gcc or llvm-mingw and try again."
    )
endif()

set(CMAKE_C_COMPILER "${JORD_MINGW_C_COMPILER}")
set(CMAKE_CXX_COMPILER "${JORD_MINGW_CXX_COMPILER}")
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
