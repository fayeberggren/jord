cmake_minimum_required(VERSION 3.25)

project(jord VERSION 0.1.0 LANGUAGES C CXX)

include(FetchContent)
include(GNUInstallDirs)
include(CTest)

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
file(MAKE_DIRECTORY "${generated_shader_dir}")
include(cmake/TerrainConstants.cmake)
configure_file(cmake/terrain_constants.hpp.in
               "${generated_shader_dir}/terrain_constants.hpp" @ONLY)
configure_file(cmake/terrain_constants.glsl.in
               "${generated_shader_dir}/terrain_constants.glsl" @ONLY)
set(vertex_shader "${generated_shader_dir}/scene.vert.inc")
set(fragment_shader "${generated_shader_dir}/scene.frag.inc")
set(page_build_shader "${generated_shader_dir}/page_build.comp.inc")

add_custom_command(
    OUTPUT "${vertex_shader}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${generated_shader_dir}"
    COMMAND "${GLSLC}" -O -mfmt=c "${CMAKE_CURRENT_SOURCE_DIR}/shaders/scene.vert" -o "${vertex_shader}"
    DEPENDS shaders/scene.vert
    VERBATIM
)
add_custom_command(
    OUTPUT "${fragment_shader}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${generated_shader_dir}"
    COMMAND "${GLSLC}" -O --target-env=vulkan1.1 -I "${generated_shader_dir}" -I "${CMAKE_CURRENT_SOURCE_DIR}/src" -mfmt=c "${CMAKE_CURRENT_SOURCE_DIR}/shaders/scene.frag" -o "${fragment_shader}"
    DEPENDS shaders/scene.frag src/lod_policy_shared.inc src/page_layout_shared.inc "${generated_shader_dir}/terrain_constants.glsl"
    VERBATIM
)
add_custom_command(
    OUTPUT "${page_build_shader}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${generated_shader_dir}"
    COMMAND "${GLSLC}" -O -I "${generated_shader_dir}" -I "${CMAKE_CURRENT_SOURCE_DIR}/src" -mfmt=c "${CMAKE_CURRENT_SOURCE_DIR}/shaders/page_build.comp" -o "${page_build_shader}"
    DEPENDS shaders/page_build.comp src/page_layout_shared.inc "${generated_shader_dir}/terrain_constants.glsl"
    VERBATIM
)
add_custom_target(jord_shaders DEPENDS
    "${vertex_shader}"
    "${fragment_shader}"
    "${page_build_shader}"
)

add_library(jord_world STATIC
    src/lod_policy.cpp
    src/residency.cpp
    src/terrain.cpp
    src/voxel_hierarchy.cpp
    src/voxel_traversal.cpp
    src/world_coordinates.cpp
    src/world.cpp
)
target_compile_features(jord_world PUBLIC cxx_std_23)
set_target_properties(jord_world PROPERTIES CXX_EXTENSIONS OFF)
target_include_directories(jord_world PUBLIC
    "${CMAKE_CURRENT_SOURCE_DIR}/src"
    "${generated_shader_dir}"
)

add_executable(jord WIN32
    src/main.cpp
    src/renderer.cpp
)
add_dependencies(jord jord_shaders)

target_compile_features(jord PRIVATE cxx_std_23)
set_target_properties(jord PROPERTIES CXX_EXTENSIONS OFF)

target_include_directories(jord PRIVATE "${generated_shader_dir}")
target_link_libraries(jord PRIVATE jord_world glfw Vulkan::Headers)

if(BUILD_TESTING AND NOT CMAKE_CROSSCOMPILING)
    add_executable(jord_world_test
        tests/world_test.cpp
    )
    target_link_libraries(jord_world_test PRIVATE jord_world)
    add_test(NAME world COMMAND jord_world_test)

    add_executable(jord_terrain_test
        tests/terrain_test.cpp
    )
    target_link_libraries(jord_terrain_test PRIVATE jord_world)
    add_test(NAME terrain COMMAND jord_terrain_test)

    add_executable(jord_world_coordinates_test
        tests/world_coordinates_test.cpp
    )
    target_link_libraries(jord_world_coordinates_test PRIVATE jord_world)
    add_test(NAME world_coordinates COMMAND jord_world_coordinates_test)

    add_executable(jord_voxel_hierarchy_test
        tests/voxel_hierarchy_test.cpp
    )
    target_link_libraries(jord_voxel_hierarchy_test PRIVATE jord_world)
    add_test(NAME voxel_hierarchy COMMAND jord_voxel_hierarchy_test)

    add_executable(jord_voxel_traversal_test
        tests/voxel_traversal_test.cpp
    )
    target_link_libraries(jord_voxel_traversal_test PRIVATE jord_world)
    add_test(NAME voxel_traversal COMMAND jord_voxel_traversal_test)

    add_executable(jord_residency_test
        tests/residency_test.cpp
    )
    target_link_libraries(jord_residency_test PRIVATE jord_world)
    add_test(NAME residency COMMAND jord_residency_test)

    add_executable(jord_lod_policy_test
        tests/lod_policy_test.cpp
    )
    target_link_libraries(jord_lod_policy_test PRIVATE jord_world)
    add_test(NAME lod_policy COMMAND jord_lod_policy_test)

    add_executable(jord_shader_traversal_test
        tests/shader_traversal_test.cpp
    )
    target_compile_definitions(jord_shader_traversal_test PRIVATE
        JORD_SCENE_SHADER="${CMAKE_CURRENT_SOURCE_DIR}/shaders/scene.frag"
        JORD_PAGE_BUILD_SHADER="${CMAKE_CURRENT_SOURCE_DIR}/shaders/page_build.comp"
    )
    add_test(NAME shader_traversal COMMAND jord_shader_traversal_test)
endif()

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
