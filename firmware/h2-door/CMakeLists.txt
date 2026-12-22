# The control board's Matter radio (ESP32-H2): the door over Thread.
# Built with ESP-IDF v5.5.5 and esp-matter 1.6 (see README.md).
cmake_minimum_required(VERSION 3.5)

# The release build sets WAYZN_VERSION, such as 2026.12.21. Matter also wants it as a number that only goes up: 2026122100,
# with the last two digits for a second release on the same day (2026.12.21.1 is 2026122101).
if("$ENV{WAYZN_VERSION}" MATCHES "^([0-9][0-9][0-9][0-9])\\.([0-9][0-9])\\.([0-9][0-9])(\\.([0-9]))?$")
  set(PROJECT_VER "$ENV{WAYZN_VERSION}")
  set(PROJECT_VER_NUMBER "${CMAKE_MATCH_1}${CMAKE_MATCH_2}${CMAKE_MATCH_3}0${CMAKE_MATCH_5}")
  if(NOT CMAKE_MATCH_5)
    set(PROJECT_VER_NUMBER "${PROJECT_VER_NUMBER}0")
  endif()
else()
  set(PROJECT_VER "dev")
  set(PROJECT_VER_NUMBER 1)
endif()

include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(h2_door)

idf_build_set_property(CXX_COMPILE_OPTIONS "-std=gnu++17;-Os;-DCHIP_HAVE_CONFIG_H" APPEND)
idf_build_set_property(C_COMPILE_OPTIONS "-Os" APPEND)
idf_build_set_property(COMPILE_OPTIONS "-Wno-format-nonliteral;-Wno-format-security" APPEND)
