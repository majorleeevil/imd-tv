#!/bin/sh
# Makes dist/IMD-TV-x86_64.AppImage, and a .deb, an .rpm and an Arch package, with mpv inside. They run on systems as new as
# the one they are built on, or newer: those for others come from Ubuntu 24.04, on GitHub.
set -eu
cd "$(dirname "$0")/.."
# mpv 0.37 tells only a program's first player about a 404: that test runs by itself.
cargo test --release --workspace -- --skip a_missing_channel
cargo test --release -p imd-player a_missing_channel
cargo build --release -p imd-tv
tools=target/linuxdeploy
app=target/AppDir
mkdir -p "$tools" dist
if [ ! -x "$tools/linuxdeploy" ]; then
    # A dated release, as "continuous" is another file every month. The one of November 2025 makes a program that crashes at once.
    curl -fsSL -o "$tools/linuxdeploy.part" https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20250213-2/linuxdeploy-x86_64.AppImage
    echo "4648f278ab3ef31f819e67c30d50f462640e5365a77637d7e6f2ad9fd0b4522a  $tools/linuxdeploy.part" | sha256sum -c -
    chmod +x "$tools/linuxdeploy.part"
    mv "$tools/linuxdeploy.part" "$tools/linuxdeploy"
fi
rm -rf "$app"
mkdir -p "$app/usr/share/doc/imd-tv"
cp LICENSE NOTICE app/ui/*-OFL.txt "$app/usr/share/doc/imd-tv/"
python3 package/licences.py > "$app/usr/share/doc/imd-tv/THIRD-PARTY.txt"
# Its own strip is too old for libraries from newer systems.
export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 LDAI_OUTPUT=dist/IMD-TV-x86_64.AppImage
# The system's own: an older one beside a newer libxkbcommon-x11 crashes at the start.
"$tools/linuxdeploy" --appdir "$app" --executable target/release/imd-tv \
    --exclude-library 'libxkbcommon*' --exclude-library 'libwayland-*' \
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
