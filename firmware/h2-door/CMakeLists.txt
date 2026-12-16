# H2 test firmware: a simulated dog door as a Matter Closure over Thread.
# Built with ESP-IDF v5.5.5 and esp-matter 1.6 (see README.md).
cmake_minimum_required(VERSION 3.5)

set(PROJECT_VER "0.1")
set(PROJECT_VER_NUMBER 1)

include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(h2_door)

idf_build_set_property(CXX_COMPILE_OPTIONS "-std=gnu++17;-Os;-DCHIP_HAVE_CONFIG_H" APPEND)
idf_build_set_property(C_COMPILE_OPTIONS "-Os" APPEND)
idf_build_set_property(COMPILE_OPTIONS "-Wno-format-nonliteral;-Wno-format-security" APPEND)
