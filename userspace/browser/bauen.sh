#!/bin/bash
# Browser übersetzen (gegen glibc, läuft im Arch-Container): bauen.sh zieldatei
set -eu
D="$(dirname "$0")"
mkdir -p "$(dirname "$1")"
F="$(pkg-config --cflags gtk4 webkitgtk-6.0)"
L="$(pkg-config --libs gtk4 webkitgtk-6.0)"
W="-std=gnu11 -Wall -Wno-unused-parameter -Werror=implicit-function-declaration -Werror=incompatible-pointer-types"
gcc $W -O2 -DTEST $F "$D/browser.c" -o "$1.test" $L
"$1.test"
rm "$1.test"
gcc $W -O2 -s $F "$D/browser.c" -o "$1" $L -Wl,--as-needed
