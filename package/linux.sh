#!/bin/sh
# Makes dist/IMD-TV-x86_64.AppImage, with mpv inside. It runs on systems as new as the one it is built on, or newer.
set -eu
cd "$(dirname "$0")/.."
cargo test --release --workspace
cargo build --release -p imd-tv
tools=target/linuxdeploy
app=target/AppDir
mkdir -p "$tools" dist
if [ ! -x "$tools/linuxdeploy" ]; then
    # Build 375. The release of November 2025 makes a program that crashes at once. When this one is gone, try the new one and change the sum.
    curl -fsSL -o "$tools/linuxdeploy.part" https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
    echo "36afdc02a991409fc418c110ecc23b1d0e89b792b437551d64a165c585efb0a1  $tools/linuxdeploy.part" | sha256sum -c -
    chmod +x "$tools/linuxdeploy.part"
    mv "$tools/linuxdeploy.part" "$tools/linuxdeploy"
fi
rm -rf "$app"
mkdir -p "$app/usr/share/doc/imd-tv"
cp LICENSE app/ui/inter-OFL.txt "$app/usr/share/doc/imd-tv/"
# Its own strip is too old for libraries from newer systems.
export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 LDAI_OUTPUT=dist/IMD-TV-x86_64.AppImage
"$tools/linuxdeploy" --appdir "$app" --executable target/release/imd-tv \
    --desktop-file package/imd-tv.desktop --icon-file package/imd-tv.png --output appimage
ls -l dist
# It needs a screen; GitHub's machines have none.
[ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || dist/IMD-TV-x86_64.AppImage --selftest --quiet
