#!/bin/sh
# Builds the Remmina plugin for the running Debian system.  Usage: build.sh OUTPUT.so
set -e
cc -shared -fPIC -O2 -Wall -Wno-deprecated-declarations -Wno-unused-parameter "$(dirname "$0")/kvnc.c" -o "$1" \
  $(pkg-config --cflags --libs gtk+-3.0 gtk-vnc-2.0)
