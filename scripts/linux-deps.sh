#!/usr/bin/env bash
# Installs what building nahshot on Debian/Ubuntu needs (CI and local setups):
# Tauri's WebKitGTK stack and tray, the X11/PipeWire/D-Bus libraries xcap links,
# the X11 libraries the overlay's winit loads at run time (the AppImage ships
# libxkbcommon-x11 from here), and a font for the overlay's text (DejaVu Sans).
set -euo pipefail

SUDO=""
[ "$(id -u)" -eq 0 ] || SUDO="sudo"

$SUDO apt-get update
$SUDO apt-get install -y --no-install-recommends \
  build-essential curl wget file pkg-config patchelf \
  libssl-dev \
  libwebkit2gtk-4.1-dev \
  libxdo-dev \
  libayatana-appindicator3-dev \
  librsvg2-dev \
  libxcb1-dev libxrandr-dev \
  libxkbcommon-x11-0 libxcursor1 libxi6 \
  libdbus-1-dev \
  libpipewire-0.3-dev libclang-dev \
  libwayland-dev libegl-dev libgbm-dev \
  fonts-dejavu-core \
  rpm
