#!/bin/bash
set -euo pipefail
export XDG_RUNTIME_DIR=$(mktemp -d)
export LANG=C.UTF-8
panel-vpn &
pid=$!
win=$(timeout 70 xdotool search --sync --onlyvisible --name '^Panel$' | head -1)
test -n "$win"
sleep 2
click() {
  xdotool mousemove --window "$win" "$1" "$2" click 1
  sleep .55
}
snap() { magick import -window "$win" "page-$1.png"; }
snap 0
click 410 32
snap access
click 50 32
click 152 33
snap 1
test "$(sha256sum < page-0.png)" != "$(sha256sum < page-1.png)"
click 921 110
click 355 269
xdotool type --delay 25 "socks5://127.0.0.1:23456#Berlin"
sleep .5
snap 2
click 550 401
sleep 1
snap 3
click 50 31
click 449 380
snap 4
click 461 464
snap 5
click 510 329
sleep 2
snap 6
ss -H -ltn 'sport = :10808' | grep -q '127.0.0.1:10808'
click 510 329
sleep 1
if ss -H -ltn 'sport = :10808' | grep -q '127.0.0.1:10808'; then exit 1; fi
# Reproduce adding a subscription via Wine's clipboard to a nonempty profile store.
click 152 33
click 921 110
click 355 269
store=$(find "$HOME/.local/share/panel-vpn/desktop/drive_c/users/" -name profiles.dat -type f -print -quit)
test -s "$store"
before=$(stat -c %s "$store")
printf '%s' "$PANEL_TEST_URL" | xclip -selection clipboard -in -quiet &
clip=$!
sleep .4
xdotool windowfocus "$win" key --clearmodifiers ctrl+v
sleep .5
snap paste
click 550 401
for i in {1..80}; do
  if [ "$(stat -c %s "$store")" -gt "$((before + 1500))" ]; then break; fi
  sleep .15
done
sleep .5
snap subscription
kill "$clip" 2>/dev/null || true
test "$(stat -c %s "$store")" -gt "$((before + 1500))"
echo "Clipboard subscription saved through the installed Wine UI"
xdotool windowfocus "$win" key alt+F4
timeout 15 tail --pid=$pid -f /dev/null
wait "$pid"
echo 'Original Panel UI launched and stopped native proxy'
