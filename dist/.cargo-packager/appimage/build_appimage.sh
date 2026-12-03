#!/usr/bin/env bash

# Copyright 2019-2023 Tauri Programme within The Commons Conservancy
# Copyright 2023-2023 CrabNebula Ltd.
# SPDX-License-Identifier: Apache-2.0
# SPDX-License-Identifier: MIT

set -euxo pipefail

export ARCH=x86_64

mkdir -p "nebula-launcher.AppDir"
cp -r ../appimage_deb/data/* "nebula-launcher.AppDir"

cd "nebula-launcher.AppDir"
mkdir -p "usr/bin"
mkdir -p "usr/lib"
mkdir -p "usr/lib64"

# Copy libs. Follow symlinks in case `/usr/lib64` is a symlink to `/usr/lib`

# Copy bins.

# We need AppRun to be installed as nebula-launcher.AppDir/AppRun.
# Otherwise the linuxdeploy scripts will default to symlinking our main bin instead and will crash on trying to launch.
cp "/home/dope/.cache/.cargo-packager/AppImage/AppRun-${ARCH}" AppRun

cp "usr/share/icons/hicolor/1024x1024/apps/nebula-launcher.png" .DirIcon
ln -sf "usr/share/icons/hicolor/1024x1024/apps/nebula-launcher.png" "nebula-launcher.png"

ln -sf "usr/share/applications/nebula-launcher.desktop" "nebula-launcher.desktop"

cd ..

# modify the linux deploy appimage ELF header so that binfmt no longer identifies it as an appimage
# and so appimagelauncher doesn't inject itself and the binary runs directly
dd if=/dev/zero bs=1 count=3 seek=8 conv=notrunc of="/home/dope/.cache/.cargo-packager/AppImage/linuxdeploy-x86_64.AppImage"

OUTPUT="/home/dope/Projects/Nebula-Launcher/dist/nebula-launcher_0.1.0_x86_64.AppImage" "/home/dope/.cache/.cargo-packager/AppImage/linuxdeploy-x86_64.AppImage" --appimage-extract-and-run --appdir "nebula-launcher.AppDir"   --output appimage
