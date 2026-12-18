#!/bin/bash
# Test the installed package in a nested Hyprland session with software rendering.
set -euo pipefail
export LANG=C.UTF-8
export XDG_RUNTIME_DIR=$(mktemp -d)
export LIBGL_ALWAYS_SOFTWARE=1
export WLR_RENDERER_ALLOW_SOFTWARE=1
export XDG_SESSION_TYPE=wayland
export XDG_CURRENT_DESKTOP=Hyprland
weston --backend=headless --socket=wayland-parent --idle-time=0 --width=1440 --height=900 > weston.log 2>&1 &
parent=$!
for _ in {1..100}; do test -S "$XDG_RUNTIME_DIR/wayland-parent" && break; sleep .1; done
export WAYLAND_DISPLAY=wayland-parent
touch "$HOME/check.lua"
Hyprland --config "$HOME/check.lua" >hyprland.log 2>&1 &
hypr=$!
trap 'tail -30 hyprland.log; kill "$hypr" "$parent" 2>/dev/null || true' EXIT
for _ in {1..150}; do
  if hyprctl -i 0 monitors -j 2>/dev/null | grep -q '"width"'; then break; fi
  sleep .1
done
hyprctl -i 0 monitors
hyprctl -i 0 dispatch exec panel-vpn
for _ in {1..160}; do
  if hyprctl -i 0 clients -j | python -c '
import json, sys
for c in json.load(sys.stdin):
    if c["title"]=="Panel" and c["mapped"] and c["xwayland"] and min(c["size"])>300:
        print("Hyprland XWayland window", c["size"])
        sys.exit(0)
sys.exit(1)'; then
    sleep 1
    hyprctl -i 0 dispatch killactive
    exit 0
  fi
  sleep .2
done
hyprctl -i 0 clients
exit 1
