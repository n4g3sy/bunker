#!/usr/bin/env bash
# System packages and toolchain for Bunker on Debian 13. Safe to run again.
set -euo pipefail

sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
  build-essential pkg-config cmake clang mold \
  libmpv-dev mpv ffmpeg \
  libegl-dev libgbm-dev libdrm-dev libva-dev libvulkan-dev \
  libwayland-dev wayland-protocols libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev \
  libfontconfig-dev libfreetype-dev libdbus-1-dev libsqlite3-dev libudev-dev \
  mesa-vulkan-drivers intel-media-va-driver \
  sway grim wtype imagemagick vainfo vulkan-tools playerctl

# The version pinned by GPUI 0.3.0.
rustup toolchain install 1.100.0 --profile minimal -c rustfmt -c clippy

echo "mpv $(pkg-config --modversion mpv) (client API)"
[ -w /dev/dri/renderD128 ] && echo "GPU: /dev/dri/renderD128" || echo "No GPU: video checks will not work here" >&2
