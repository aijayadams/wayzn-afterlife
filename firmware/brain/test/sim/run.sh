#!/bin/sh
# Builds and runs door_sim.cpp: run.sh [words of a scenario's name [v = print the firmware's log]]. ARDUINOJSON = its src folder.
set -e
here=$(cd "$(dirname "$0")" && pwd); src=${SRC:-$here/../../src}
json=${ARDUINOJSON:-$here/../../.pio/libdeps/brain/ArduinoJson/src}
out=$(mktemp -d); trap 'rm -rf "$out"' EXIT
cp "$src/main.cpp" "$out/main.cpp"  # out of src/, so that it finds the net.h and api.h here
c++ -std=c++17 -O2 -g -fsanitize=address,undefined "-DMAIN_CPP=\"$out/main.cpp\"" -DARDUINOJSON_ENABLE_ARDUINO_STRING=0 \
  -I"$here" -I"$src" -I"$json" -Wno-format "$here/door_sim.cpp" -o "$out/door_sim"
"$out/door_sim" "$@"
