cmake_minimum_required(VERSION 3.16)

if(DEFINED ENV{WAVE_FIRMWARE_VERSION} AND NOT "$ENV{WAVE_FIRMWARE_VERSION}" STREQUAL "")
    set(PROJECT_VER "$ENV{WAVE_FIRMWARE_VERSION}")
else()
    set(PROJECT_VER "0.1.0")
endif()

include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(stadia_wireless_adapter)
