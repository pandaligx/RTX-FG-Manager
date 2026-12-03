#!/usr/bin/env bash
# Run under Xvfb inside the runtime-only container, with Docker networking off.
set -euo pipefail
export HOME=/tmp/rtxfg-home XDG_RUNTIME_DIR=/tmp/rtxfg-runtime
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
cd "$HOME"
test "$(ls /sys/class/net)" = lo
image=$1
"$image" --appimage-extract >/dev/null
libs=(libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1)
ldconfig -p >host-libraries
for lib in "${libs[@]}"; do
    if grep -Fq "$lib " host-libraries; then
        echo "Test image unexpectedly contains $lib" >&2
        exit 1
    fi
    test -s "squashfs-root/usr/lib/$lib"
done
binary=squashfs-root/usr/bin/RTXManager
ldd "$binary" >without-bundle
grep -F 'libxkbcommon-x11.so.0 => not found' without-bundle
LD_LIBRARY_PATH="$PWD/squashfs-root/usr/lib" ldd "$binary" >with-bundle
if grep -F 'not found' with-bundle; then exit 1; fi

export APPIMAGE_EXTRACT_AND_RUN=1 LIBGL_ALWAYS_SOFTWARE=1 XDG_SESSION_TYPE=x11
"$image" >startup.log 2>&1 &
launcher=$!
trap 'kill "$launcher" 2>/dev/null || true; cat startup.log' EXIT
window=$(timeout 60 xdotool search --sync --onlyvisible --name 'RTX.*Manager' | head -n1)
kill -0 "$launcher"
xwininfo -id "$window" | tee window.txt
grep -F 'Map State: IsViewable' window.txt
awk '/Width:/ {w=$2} /Height:/ {h=$2} END {exit !(w>=400 && h>=250)}' window.txt
# Prove these libraries belong to the process that owns the mapped window.
pid=$(xdotool getwindowpid "$window")
for lib in "${libs[@]}"; do
    grep -F "/usr/lib/$lib" "/proc/$pid/maps" | head -n1
done
sleep 2
xwininfo -id "$window" | grep -F 'Map State: IsViewable'
