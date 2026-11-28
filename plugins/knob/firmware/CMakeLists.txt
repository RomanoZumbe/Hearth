# Hearth knob firmware (Elecrow CrowPanel 1.46" ESP32-S3 rotary display).
# Built in Docker by tools/knob/build.sh; see plan/knob.md.
cmake_minimum_required(VERSION 3.16)
set(PROJECT_VER "0.1.0-test")
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(hearth-knob)
