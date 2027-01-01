#!/bin/sh
# Makes dist/IMD-TV-x86_64.AppImage, and a .deb, an .rpm and an Arch package, with mpv inside. They run on systems as new as
# the one they are built on, or newer: those for others come from Ubuntu 24.04, on GitHub.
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
cp LICENSE NOTICE app/ui/*-OFL.txt "$app/usr/share/doc/imd-tv/"
python3 package/licences.py > "$app/usr/share/doc/imd-tv/THIRD-PARTY.txt"
# Its own strip is too old for libraries from newer systems.
export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 LDAI_OUTPUT=dist/IMD-TV-x86_64.AppImage
"$tools/linuxdeploy" --appdir "$app" --executable target/release/imd-tv \
    --desktop-file package/imd-tv.desktop --icon-file package/imd-tv.png --output appimage
if [ ! -x "$tools/nfpm" ]; then
    curl -fsSL -o "$tools/nfpm.tar.gz" https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_x86_64.tar.gz
    echo "494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15  $tools/nfpm.tar.gz" | sha256sum -c -
    tar -xzf "$tools/nfpm.tar.gz" -C "$tools" nfpm
fi
# The names app/src/updates.rs looks for. $VERSION: another than the app's, to try updating.
export VERSION="${VERSION:-$(cargo pkgid -p imd-tv | sed "s/.*[#@]//")}"
for x in deb:amd64.deb rpm:x86_64.rpm archlinux:x86_64.pkg.tar.zst; do
    echo "${x%%:*}" > target/package-kind
    "$tools/nfpm" package --config package/linux.yaml --packager "${x%%:*}" --target "dist/IMD-TV-${x#*:}"
done
ls -l dist
# It needs a screen; GitHub's machines have none.
[ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || dist/IMD-TV-x86_64.AppImage --selftest --quiet
