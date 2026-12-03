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

export APPIMAGE_EXTRACT_AND_RUN=1 LIBGL_ALWAYS_SOFTWARE=1 XDG_SESSION_TYPE=x11 DISPLAY=:42 LC_ALL=C.UTF-8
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
    xwininfo -root -tree >windows.txt
    while read -r id; do
        pid=$(xprop -id "$id" _NET_WM_PID 2>/dev/null | awk '{print $NF}') || continue
        [[ "$pid" =~ ^[0-9]+$ ]] || continue
        [[ "$(readlink "/proc/$pid/exe")" == */usr/bin/RTXManager ]] || continue
        if xwininfo -id "$id" | grep -Fq 'Map State: IsViewable'; then
            window=$id
            break 2
        fi
    done < <(awk '$1 ~ /^0x[[:xdigit:]]+$/ {print $1}' windows.txt)
    sleep 1
done
cat windows.txt
test -n "$window"
kill -0 "$launcher"
xwininfo -id "$window" | tee window.txt
grep -F 'Map State: IsViewable' window.txt
class=$(sed -n 's/^StartupWMClass=//p' squashfs-root/rtx-fg-manager.desktop | tr -d '\r')
test -n "$class"
xprop -id "$window" WM_CLASS | grep -F "\"$class\", \"$class\""
awk '/Width:/ {w=$2} /Height:/ {h=$2} END {exit !(w>=400 && h>=250)}' window.txt
# Prove these libraries belong to the process that owns the mapped window.
pid=$(xprop -id "$window" _NET_WM_PID | awk '{print $NF}')
[[ "$pid" =~ ^[0-9]+$ ]]
for lib in "${libs[@]}"; do
    grep -F "/usr/lib/$lib" "/proc/$pid/maps" | head -n1
done
# A mapped GPU window can still present solid black. Read the client area so a
# desktop title or window decoration cannot pass for the game library.
width=$(awk '/Width:/ {print $2}' window.txt)
height=$(awk '/Height:/ {print $2}' window.txt)
until_time=$((SECONDS + 45))
while ((SECONDS < until_time)); do
    kill -0 "$launcher"
    import -window "$window" client-window.png
    convert client-window.png -crop "${width}x$((height-45))+0+45" +repage -alpha off -resize 150% client.png
    tesseract client.png stdout -l eng --psm 11 >client.txt 2>/dev/null
    if grep -Eiq '\b(game(s)?|library|scan|settings|search)\b' client.txt; then
        cat client.txt
        break
    fi
    sleep 2
done
grep -Eiq '\b(game(s)?|library|scan|settings|search)\b' client.txt
xwininfo -id "$window" | grep -F 'Map State: IsViewable'
