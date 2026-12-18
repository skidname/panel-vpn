#!/bin/bash
set -euo pipefail
pacman -Syu --noconfirm --needed rust curl polkit nftables iproute2 sing-box pyside6 qt6-wayland weston ttf-dejavu
sing-box version
useradd -m builder
cd /home/builder
cp -r /project/{arch,src,assets,installer} .
chown -R builder:builder arch
runuser -u builder -- cargo test --locked --manifest-path arch/Cargo.toml
runuser -u builder -- cargo build --locked --manifest-path arch/Cargo.toml
export TEST_CORE=/home/builder/arch/target/debug/panel-core
runuser -u builder -- python arch/network_test.py local
python arch/network_test.py tun
sing-box version >/output/core-version.txt
