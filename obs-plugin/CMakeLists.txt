cmake_minimum_required(VERSION 3.28)

file(READ "${CMAKE_CURRENT_SOURCE_DIR}/data/manifest.json" AE_MANIFEST_JSON)
string(JSON AE_OBS_VERSION GET "${AE_MANIFEST_JSON}" version)
string(REGEX MATCH "^[0-9]+\\.[0-9]+\\.[0-9]+" AE_OBS_NUMERIC_VERSION "${AE_OBS_VERSION}")
if(NOT AE_OBS_NUMERIC_VERSION)
  message(FATAL_ERROR "Failed to parse numeric version from data/manifest.json: ${AE_OBS_VERSION}")
endif()

project(allaganeye-obs VERSION "${AE_OBS_NUMERIC_VERSION}" LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

set(OBS_SOURCE_DIR "" CACHE PATH "Path to extracted OBS Studio 33.0.3 source tree")
set(OBS_LIB_DIR "" CACHE PATH "Path containing obs.lib and obs-frontend-api.lib")
set(OBS_CONFIG_INCLUDE_DIR "" CACHE PATH "Path containing generated obsconfig.h")
set(RUST_CORE_LIB "" CACHE FILEPATH "Path to allaganeye_obs_core.lib")
set(RUST_CORE_INCLUDE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../crates/allaganeye-obs-core/include" CACHE PATH "Path containing allaganeye_obs.h")

if(NOT OBS_SOURCE_DIR OR NOT OBS_LIB_DIR OR NOT OBS_CONFIG_INCLUDE_DIR OR NOT RUST_CORE_LIB)
  message(FATAL_ERROR "OBS_SOURCE_DIR, OBS_LIB_DIR, OBS_CONFIG_INCLUDE_DIR, and RUST_CORE_LIB must be set.")
endif()

find_package(Qt6 REQUIRED COMPONENTS Widgets Core Gui)

add_library(allaganeye-obs MODULE
  src/plugin-main.cpp
  src/dock-widget.cpp
  src/dock-widget.hpp
)

target_include_directories(allaganeye-obs PRIVATE
  "${OBS_SOURCE_DIR}/libobs"
  "${OBS_SOURCE_DIR}/frontend/api"
  "${OBS_CONFIG_INCLUDE_DIR}"
  "${CMAKE_CURRENT_SOURCE_DIR}/third_party"
  "${RUST_CORE_INCLUDE_DIR}"
)

target_link_libraries(allaganeye-obs PRIVATE
  Qt6::Widgets
  Qt6::Core
  Qt6::Gui
  "${OBS_LIB_DIR}/obs.lib"
  "${OBS_LIB_DIR}/obs-frontend-api.lib"
  "${RUST_CORE_LIB}"
)

if(MSVC)
  target_compile_options(allaganeye-obs PRIVATE /utf-8 /W4)
  target_link_libraries(allaganeye-obs PRIVATE
    ws2_32
    bcrypt
    userenv
    ntdll
    advapi32
    shell32
    synchronization
  )
endif()

set_target_properties(allaganeye-obs PROPERTIES
  PREFIX ""
  OUTPUT_NAME "allaganeye-obs"
)
