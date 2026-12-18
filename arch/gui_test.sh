#!/bin/bash
set -eu
export XDG_RUNTIME_DIR=$(mktemp -d)
export LANG=C.UTF-8
panel-vpn &
pid=$!
win=$(timeout 70 xdotool search --sync --onlyvisible --name '^Panel$' | head -1)
test -n "$win"
sleep 2
magick import -window "$win" page-0.png
xdotool mousemove --window "$win" 152 33 click 1
sleep 1
magick import -window "$win" page-1.png
test "$(sha256sum < page-0.png)" != "$(sha256sum < page-1.png)"
xdotool windowfocus "$win" key alt+F4
timeout 15 tail --pid=$pid -f /dev/null
wait "$pid"
echo 'Original Panel desktop opened, switched tabs and closed'
