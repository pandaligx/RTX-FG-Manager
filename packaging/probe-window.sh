#!/usr/bin/env bash
set -euo pipefail
export HOME=/tmp/profile XDG_RUNTIME_DIR=/tmp/xdg DISPLAY=:89 XDG_SESSION_TYPE=x11
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
cd "$HOME"
test "$(ls /sys/class/net)" = lo
Xvfb "$DISPLAY" -screen 0 800x600x24 -nolisten tcp -ac >xserver.log 2>&1 &
for ((i=0;i<25;i++)); do if xdpyinfo >/dev/null 2>&1; then break; fi; sleep 0.2; done
if command -v icewm >/dev/null; then icewm >wm.log 2>&1 & sleep 1; fi
export APPIMAGE_EXTRACT_AND_RUN=1 LIBGL_ALWAYS_SOFTWARE=1 LANG=C.UTF-8
/dist/manager.AppImage >app.log 2>&1 &
runner=$!
trap 'cat app.log; kill "$runner" 2>/dev/null || true' EXIT
for ((i=0;i<100;i++)); do
    id=$(xwininfo -root -tree | awk '/"rtx-fg-manager"/{print $1;exit}')
    [[ -n "$id" ]] && break
    sleep 0.2
done
test -n "$id"
pid=$(xprop -id "$id" _NET_WM_PID | awk '{print $NF}')
echo "window=$id pid=$pid"
for delay in 2 9 18; do
    sleep "$delay"
    xwininfo -id "$id" | grep -E 'Width:|Height:|Map State:'
    for target in "$id" root; do
        import -window "$target" "/out/${target}-$delay.png"
        python3 - "/out/${target}-$delay.png" <<'PY'
from PIL import Image
from collections import Counter
import sys
im = Image.open(sys.argv[1]).convert("RGB")
w,h=im.size
pixels=im.crop((20,45,w-20,h-20))
top=Counter(pixels.getdata()).most_common(4)
print(sys.argv[1],im.size, [(p, round(n/(pixels.width*pixels.height),4)) for p,n in top], flush=True)
PY
    done
    ps -o pid,pcpu,stat,wchan:24,comm -p "$pid"
    cat app.log
done
grep -E 'swrast|libvulkan|libEGL|libGLX|libxcb-xkb|libxkbcommon|libLLVM' "/proc/$pid/maps" | awk '{print $NF}' | sort -u
