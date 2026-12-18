#!/bin/bash
set -euo pipefail
export XDG_RUNTIME_DIR=$(mktemp -d)
export LANG=C.UTF-8
export LIBGL_ALWAYS_SOFTWARE=1
weston --backend=headless --socket=wayland-nested --idle-time=0 --width=1440 --height=900 > weston.log 2>&1 &
parent=$!
for _ in {1..100}; do test -S "$XDG_RUNTIME_DIR/wayland-nested" && break; sleep .1; done
export WAYLAND_DISPLAY=wayland-nested
export DISPLAY=:77
Xwayland "$DISPLAY" -geometry 1366x850 -nolisten tcp -noreset -glamor off &
nested=$!
trap 'tail -15 weston.log; kill "$nested" "$parent" 2>/dev/null || true' EXIT
for _ in {1..80}; do test -S /tmp/.X11-unix/X77 && break; sleep .1; done
panel-vpn &
app=$!
win=$(timeout 35 xdotool search --sync --onlyvisible --name '^Panel$' | head -1)
test -n "$win"
sleep 2
magick import -window "$win" page-wayland.png
xdotool windowfocus "$win" key alt+F4
timeout 15 tail --pid=$app -f /dev/null
wait "$app"
echo 'Original desktop opened and closed through XWayland'
