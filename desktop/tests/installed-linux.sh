#!/bin/sh
# Run inside Xvfb. Weston supplies a separate Wayland display with an input seat.
set -eu
binary=${1:-/usr/bin/droidpilot-desktop}
runtime=$(mktemp -d)
app=
weston_pid=
cleanup() {
    for pid in "$app" "$weston_pid"; do
        if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$runtime"
}
trap cleanup EXIT
unset WAYLAND_DISPLAY WAYLAND_SOCKET
export XDG_RUNTIME_DIR="$runtime"
export XDG_SESSION_TYPE=x11
"$binary" > "$runtime/app-x11.log" 2>&1 &
app=$!
for attempt in $(seq 1 60); do
    if xwininfo -root -tree | grep -q 'DroidPilot · 设备管理'; then break; fi
    if ! kill -0 "$app" || [ "$attempt" = 60 ]; then cat "$runtime/app-x11.log"; exit 1; fi
    sleep 0.5
done
timeout 10 "$binary"
kill -0 "$app"
test "$(xwininfo -root -tree | grep -c 'DroidPilot · 设备管理')" = 1
echo "Repeated X11 launch kept the original process and a single manager window"
kill "$app"; wait "$app" || true
app=
echo "Device manager opened on X11"

export WAYLAND_DISPLAY=droidpilot-test
weston --backend=x11-backend.so --renderer=pixman --socket="$WAYLAND_DISPLAY" --idle-time=0 --log="$runtime/weston.log" &
weston_pid=$!
for attempt in $(seq 1 50); do
    [ ! -S "$runtime/$WAYLAND_DISPLAY" ] || break
    if ! kill -0 "$weston_pid" || [ "$attempt" = 50 ]; then cat "$runtime/weston.log"; exit 1; fi
    sleep 0.2
done
env -u DISPLAY XDG_SESSION_TYPE=wayland WAYLAND_DEBUG=client "$binary" > "$runtime/app-wayland.log" 2>&1 &
app=$!
for attempt in $(seq 1 60); do
    surface=$(sed -nE 's/.*get_xdg_surface\(new id xdg_surface[@#][0-9]+, (wl_surface[@#][0-9]+)\).*/\1/p' "$runtime/app-wayland.log" | head -n 1)
    if grep -q 'set_title("DroidPilot · 设备管理")' "$runtime/app-wayland.log" &&
       [ -n "$surface" ] && awk -v surface="$surface" '
           index($0, surface ".attach(wl_buffer") { attached = 1 }
           attached && index($0, surface ".commit(") { presented = 1 }
           END { exit !presented }
       ' "$runtime/app-wayland.log"; then
        timeout 10 env -u DISPLAY XDG_SESSION_TYPE=wayland "$binary"
        kill -0 "$app"
        echo "Repeated Wayland launch returned to the original process"
        echo "Device manager presented a frame on Wayland"
        exit 0
    fi
    if ! kill -0 "$app" || [ "$attempt" = 60 ]; then tail -50 "$runtime/app-wayland.log"; exit 1; fi
    sleep 0.5
done
