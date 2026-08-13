cmake_minimum_required(VERSION 3.25)

project(jord VERSION 0.1.0 LANGUAGES CXX)

find_package(Vulkan REQUIRED)

add_executable(jord
    src/main.cpp
)

target_compile_features(jord PRIVATE cxx_std_23)
set_target_properties(jord PROPERTIES CXX_EXTENSIONS OFF)

target_link_libraries(jord PRIVATE Vulkan::Vulkan)
