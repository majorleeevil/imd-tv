#!/bin/sh
# Makes dist/imd-tv-proof-x86_64.AppImage, with mpv inside. It runs on systems as new as the one it is built on, or newer.
set -eu
cd "$(dirname "$0")/.."
cargo test --release
cargo build --release
tools=target/linuxdeploy
app=target/AppDir
mkdir -p "$tools" dist
if [ ! -x "$tools/linuxdeploy" ]; then
    curl -fsSL -o "$tools/linuxdeploy.part" https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
    chmod +x "$tools/linuxdeploy.part"
    mv "$tools/linuxdeploy.part" "$tools/linuxdeploy"
fi
rm -rf "$app"
# Its own strip is too old for libraries from newer systems.
export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 LDAI_OUTPUT=dist/imd-tv-proof-x86_64.AppImage
"$tools/linuxdeploy" --appdir "$app" --executable target/release/imd-tv-proof \
    --desktop-file package/imd-tv-proof.desktop --icon-file package/imd-tv-proof.png --output appimage
ls -l dist
