#!/bin/bash
set -euo pipefail
pacman -Syu --noconfirm --needed rustup mingw-w64-gcc wine xorg-xwayland hyprland weston dbus mesa xorg-server-xvfb xorg-xauth xdotool imagemagick curl polkit nftables iproute2 sing-box ttf-dejavu python
sing-box version
useradd -m builder
cd /home/builder
cp -r /project/{arch,src,assets,installer,fonts,Cargo.toml,Cargo.lock,build.rs,panel.manifest,panel.ico} .
chown -R builder:builder arch
runuser -u builder -- rustup toolchain install stable --profile minimal --target x86_64-pc-windows-gnu
runuser -u builder -- rustup default stable
runuser -u builder -- bash -c 'cd arch && makepkg --noconfirm --cleanbuild'
pacman -U --noconfirm arch/panel-vpn-*.pkg.tar.zst
runuser -u builder -- python arch/network_test.py local
python arch/network_test.py tun
trap 'cp -f page-*.png /output/ 2>/dev/null || true' EXIT
runuser -u builder -- xvfb-run -a -s '-screen 0 1366x850x24' bash arch/gui_test.sh
runuser -u builder -- dbus-run-session -- bash arch/hypr_test.sh
cp arch/panel-vpn-*.pkg.tar.zst /output/
cp page-*.png /output/
trap - EXIT
cd /output
sha256sum panel-vpn-*.pkg.tar.zst > SHA256SUMS.txt
