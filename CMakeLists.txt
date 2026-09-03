cmake_minimum_required(VERSION 3.25)

project(jord VERSION 0.1.0 LANGUAGES C CXX)

include(FetchContent)
include(GNUInstallDirs)

set(BUILD_SHARED_LIBS OFF)
set(GLFW_BUILD_DOCS OFF CACHE BOOL "" FORCE)
set(GLFW_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(GLFW_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(GLFW_INSTALL OFF CACHE BOOL "" FORCE)

if(WIN32)
    set(GLFW_BUILD_X11 OFF CACHE BOOL "" FORCE)
    set(GLFW_BUILD_WAYLAND OFF CACHE BOOL "" FORCE)
else()
    set(GLFW_BUILD_X11 ON CACHE BOOL "" FORCE)
    set(GLFW_BUILD_WAYLAND ON CACHE BOOL "" FORCE)
endif()

FetchContent_Declare(
    glfw
    URL https://github.com/glfw/glfw/archive/7b6aead9fb88b3623e3b3725ebb42670cbe4c579.tar.gz
    URL_HASH SHA256=169d49096e339caabbc12e1762273c5cb9130a535a282ba46cf5c14ab6e55694
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE
)
FetchContent_Declare(
    vulkan_headers
    URL https://github.com/KhronosGroup/Vulkan-Headers/archive/354fab82dbd91d2526a41ee4dbfff1012a623798.tar.gz
    URL_HASH SHA256=13f2f4850da8f80512ac7a32caeec1c327a435d312b6a3a993c761fafaa06844
    DOWNLOAD_EXTRACT_TIMESTAMP TRUE
)
FetchContent_MakeAvailable(glfw vulkan_headers)

find_program(GLSLC glslc REQUIRED)

set(generated_shader_dir "${CMAKE_CURRENT_BINARY_DIR}/generated")
set(vertex_shader "${generated_shader_dir}/gradient.vert.inc")
set(fragment_shader "${generated_shader_dir}/gradient.frag.inc")

add_custom_command(
    OUTPUT "${vertex_shader}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${generated_shader_dir}"
    COMMAND "${GLSLC}" -O -mfmt=c "${CMAKE_CURRENT_SOURCE_DIR}/shaders/gradient.vert" -o "${vertex_shader}"
    DEPENDS shaders/gradient.vert
    VERBATIM
)
add_custom_command(
    OUTPUT "${fragment_shader}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${generated_shader_dir}"
    COMMAND "${GLSLC}" -O -mfmt=c "${CMAKE_CURRENT_SOURCE_DIR}/shaders/gradient.frag" -o "${fragment_shader}"
    DEPENDS shaders/gradient.frag
    VERBATIM
)
add_custom_target(jord_shaders DEPENDS "${vertex_shader}" "${fragment_shader}")

add_executable(jord WIN32
    src/main.cpp
)
add_dependencies(jord jord_shaders)

target_compile_features(jord PRIVATE cxx_std_23)
set_target_properties(jord PROPERTIES CXX_EXTENSIONS OFF)

target_include_directories(jord PRIVATE "${generated_shader_dir}")
target_link_libraries(jord PRIVATE glfw Vulkan::Headers)

if(CMAKE_CXX_COMPILER_ID MATCHES "GNU|Clang")
    target_link_options(jord PRIVATE -static-libgcc -static-libstdc++)
endif()
if(MINGW)
    target_link_options(jord PRIVATE -static)
endif()

install(
    TARGETS jord
    RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}"
)
install(
    FILES jord.desktop
    DESTINATION "${CMAKE_INSTALL_DATADIR}/applications"
)
