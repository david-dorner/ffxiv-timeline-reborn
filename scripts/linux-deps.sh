#!/usr/bin/env bash
# Installs what building the app needs on Debian or Ubuntu (22.04 or later).
#
#   scripts/linux-deps.sh          build dependencies
#   scripts/linux-deps.sh smoke    plus what the screenshot smoke test needs
set -euo pipefail

sudo=""
[ "$(id -u)" -eq 0 ] || sudo="sudo"

packages=(
  build-essential pkg-config clang cmake
  libfontconfig-dev libfreetype-dev
  libxkbcommon-dev libxkbcommon-x11-dev
  libwayland-dev libx11-xcb-dev libxcb1-dev
  libvulkan1
)
if [ "${1:-}" = smoke ]; then
  # lavapipe is the software Vulkan driver of Mesa
  packages+=(xvfb xauth xdotool imagemagick sway grim mesa-vulkan-drivers libfuse2 desktop-file-utils)
fi

$sudo apt-get update
$sudo apt-get install -y --no-install-recommends "${packages[@]}"
