#!/bin/bash
set -euo pipefail
pacman -Syu --noconfirm --needed rust curl polkit nftables iproute2 sing-box pyside6 qt6-wayland weston ttf-dejavu
sing-box version
useradd -m builder
cd /home/builder
cp -r /project/{arch,src,assets,installer,fonts} .
chown -R builder:builder arch
runuser -u builder -- bash -c 'cd arch && makepkg --noconfirm --cleanbuild'
pacman -U --noconfirm arch/panel-vpn-*.pkg.tar.zst
runuser -u builder -- python arch/network_test.py local
python arch/network_test.py tun
runuser -u builder -- bash -ec '
  export XDG_RUNTIME_DIR=$(mktemp -d)
  export WAYLAND_DISPLAY=wayland-panel
  export QT_QPA_PLATFORM=wayland
  weston --backend=headless --socket=$WAYLAND_DISPLAY --idle-time=0 --width=1440 --height=900 &
  pid=$!
  for _ in {1..100}; do test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" && break; sleep .1; done
  python arch/gui_test.py
  kill "$pid"
'
cp arch/panel-vpn-*.pkg.tar.zst /output/
cp page-*.png /output/
cd /output
sha256sum panel-vpn-*.pkg.tar.zst > SHA256SUMS.txt
