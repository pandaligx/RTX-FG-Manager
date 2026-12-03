#!/usr/bin/env bash
# Start a private X server inside the runtime-only container with networking off.
set -euo pipefail
export HOME=/tmp/rtxfg-home XDG_RUNTIME_DIR=/tmp/rtxfg-runtime
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
cd "$HOME"
test "$(ls /sys/class/net)" = lo
echo "Offline runtime: only loopback is present"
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
    echo "Host lacks $lib; bundle contains it"
done
binary=squashfs-root/usr/bin/RTXManager
ldd "$binary" >without-bundle
grep -F 'libxkbcommon-x11.so.0 => not found' without-bundle
LD_LIBRARY_PATH="$PWD/squashfs-root/usr/lib" ldd "$binary" >with-bundle
if grep -F 'not found' with-bundle; then exit 1; fi

export APPIMAGE_EXTRACT_AND_RUN=1 LIBGL_ALWAYS_SOFTWARE=1 XDG_SESSION_TYPE=x11 DISPLAY=:42
Xvfb "$DISPLAY" -screen 0 1280x800x24 -nolisten tcp -ac >display.log 2>&1 &
server=$!
trap 'kill "$server" 2>/dev/null || true; cat display.log' EXIT
for ((i=0; i<20; i++)); do
    if xdpyinfo >/dev/null 2>&1; then break; fi
    kill -0 "$server"
    sleep 1
done
xdpyinfo >/dev/null
echo "X11 display ready; launching the AppImage"
"$image" >startup.log 2>&1 &
launcher=$!
trap 'kill "$launcher" "$server" 2>/dev/null || true; cat startup.log display.log' EXIT
window=
for ((i=0; i<60; i++)); do
    kill -0 "$launcher"
    window=$(xwininfo -root -tree | awk '/"RTX-FG-Manager"/ && !id {id=$1} END {print id}')
    if [[ -n "$window" ]] && xwininfo -id "$window" | grep -Fq 'Map State: IsViewable'; then
        break
    fi
    sleep 1
done
test -n "$window"
kill -0 "$launcher"
xwininfo -id "$window" | tee window.txt
grep -F 'Map State: IsViewable' window.txt
awk '/Width:/ {w=$2} /Height:/ {h=$2} END {exit !(w>=400 && h>=250)}' window.txt
# Prove these libraries belong to the process that owns the mapped window.
pid=$(xprop -id "$window" _NET_WM_PID | awk '{print $NF}')
[[ "$pid" =~ ^[0-9]+$ ]]
for lib in "${libs[@]}"; do
    grep -F "/usr/lib/$lib" "/proc/$pid/maps" | head -n1
done
sleep 2
xwininfo -id "$window" | grep -F 'Map State: IsViewable'
