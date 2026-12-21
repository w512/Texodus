#!/bin/bash
set -euo pipefail
sudo apt-get update
sudo apt-get install -y clang cmake libclang-dev pkg-config libasound2-dev \
  libfontconfig1-dev libfreetype-dev libssl-dev libzstd-dev libvulkan-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev \
  libxcb1-dev libxcb-xkb-dev libxcb-xinput-dev libxcb-randr0-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxcb-render0-dev libxcb-shm0-dev \
  libxi-dev libx11-dev libxrandr-dev libxcursor-dev
