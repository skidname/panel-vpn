#!/bin/bash
# Test the installed package with a virtual KMS adapter in a disposable runner.
set -euo pipefail
export LANG=C.UTF-8
export XDG_RUNTIME_DIR=$(mktemp -d)
export LIBGL_ALWAYS_SOFTWARE=1
export WLR_RENDERER_ALLOW_SOFTWARE=1
export XDG_SESSION_TYPE=wayland
export XDG_CURRENT_DESKTOP=Hyprland
export LIBSEAT_BACKEND=seatd
for card in /dev/dri/card*; do
  if readlink -f "/sys/class/drm/$(basename "$card")" | grep -q vkms; then
    export AQ_DRM_DEVICES="$card"
    break
  fi
done
export AQ_NO_MODIFIERS=1
export AQ_TRACE=1
export HYPRLAND_TRACE=1
touch "$HOME/check.lua"
Hyprland --config "$HOME/check.lua" >hyprland.log 2>&1 &
hypr=$!
trap 'tail -15 hyprland.log; tail -30 "$XDG_RUNTIME_DIR"/hypr/*/hyprland.log || true; kill "$hypr" 2>/dev/null || true' EXIT
for _ in {1..150}; do
  if ! kill -0 "$hypr" 2>/dev/null; then exit 77; fi
  if hyprctl -i 0 monitors -j 2>/dev/null | grep -q '"width"'; then break; fi
  sleep .1
done
hyprctl -i 0 monitors || exit 77
export DISPLAY=:0
for _ in {1..100}; do test -S /tmp/.X11-unix/X0 && break; sleep .1; done
panel-vpn &
for _ in {1..160}; do
  if hyprctl -i 0 clients -j | python -c '
import json, sys
for c in json.load(sys.stdin):
    if c["title"]=="Panel" and c["mapped"] and c["xwayland"] and min(c["size"])>300:
        print("Hyprland XWayland window", c["size"])
        sys.exit(0)
sys.exit(1)'; then
    sleep 1
    hyprctl -i 0 dispatch killactive || true
    exit 0
  fi
  sleep .2
done
hyprctl -i 0 clients
exit 1
