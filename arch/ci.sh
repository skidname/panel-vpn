#!/bin/bash
set -euo pipefail
pacman -Syu --noconfirm --needed rust curl polkit nftables iproute2 sing-box pyside6 qt6-wayland weston ttf-dejavu
sing-box version
useradd -m builder
cd /home/builder
cp -r /project/{arch,src,assets,installer} .
chown -R builder:builder arch
runuser -u builder -- cargo test --locked --manifest-path arch/Cargo.toml
echo '{"out":{"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":80},"routes":{"only":false,"selected":[],"custom":[],"zapret":{"enabled":false,"discord":true,"youtube":true,"openai":true,"telegram":true}}}' | runuser -u builder -- arch/target/debug/panel-core check
sing-box version >/output/core-version.txt
