#!/bin/bash
set -euo pipefail
pacman -Syu --noconfirm --needed rustup mingw-w64-gcc wine xorg-xwayland hyprland weston dbus mesa seatd xorg-server-xvfb xorg-xauth xdotool xclip imagemagick curl polkit nftables iproute2 sing-box ttf-dejavu python
sing-box version
useradd -m builder
cd /home/builder
cp -r /project/{arch,src,assets,installer,fonts,Cargo.toml,Cargo.lock,build.rs,panel.manifest,panel.ico} .
chown -R builder:builder arch
runuser -u builder -- rustup toolchain install stable --profile minimal --target x86_64-pc-windows-gnu
runuser -u builder -- rustup default stable
runuser -u builder -- bash -c 'cd arch && makepkg --noconfirm --cleanbuild'
pacman -U --noconfirm arch/panel-vpn-*.pkg.tar.zst
geo=0
runuser -u builder -- python arch/geo_test.py || geo=$?
runuser -u builder -- python arch/network_test.py local
python arch/network_test.py tun
python arch/split_test.py
test "$geo" = 0
trap 'cp -f page-*.png /output/ 2>/dev/null || true' EXIT
runuser -u builder -- xvfb-run -a -s '-screen 0 1366x850x24' python arch/geo_test.py --desktop
# Exercise XWayland independently of the compositor's DRM driver.
runuser -u builder -- dbus-run-session -- bash arch/xwayland_test.sh
if compgen -G "/dev/dri/card*" >/dev/null; then
  export SEATD_VTBOUND=0
  seatd -g builder &
  sleep 1
  # Hyprland needs an EGL-capable DRM device. Hosted runners may only
  # support software XWayland. Distinguish an unavailable compositor from
  # a failed Panel launch on a running compositor.
  if runuser -u builder -- dbus-run-session -- bash arch/hypr_test.sh; then
    echo 'Hyprland desktop verified'
  else
    status=$?
    if [ "$status" != 77 ]; then exit "$status"; fi
    echo '::warning::Hyprland could not initialize virtual DRM. Only the X11 and XWayland sessions were verified.'
  fi
else
  echo '::warning::Hyprland requires a DRM device. No virtual GPU is present on this runner.'
fi
cp arch/panel-vpn-*.pkg.tar.zst /output/
cp page-*.png /output/
trap - EXIT
cd /output
sha256sum panel-vpn-*.pkg.tar.zst > SHA256SUMS.txt
