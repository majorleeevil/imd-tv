#!/bin/sh
# Makes dist/IMD-TV-macos-arm64.zip, with mpv inside. Needs Homebrew, on an Apple silicon Mac.
# Homebrew's libraries run on the macOS they are made on, or newer, so the app does too.
set -eu
cd "$(dirname "$0")/.."
brew install mpv dylibbundler
export RUSTFLAGS="-L native=$(brew --prefix)/lib"
cargo test --release --workspace
cargo build --release -p imd-tv
version=$(cargo pkgid -p imd-tv | sed "s/.*[#@]//")
app="target/IMD TV.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" dist
cp target/release/imd-tv "$app/Contents/MacOS/"
mkdir -p "$app/Contents/Resources" target/icon.iconset
for s in 16 32 128 256; do sips -z $s $s package/imd-tv.png --out "target/icon.iconset/icon_${s}x$s.png" > /dev/null; done
iconutil -c icns target/icon.iconset -o "$app/Contents/Resources/imd-tv.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>imd-tv</string>
<key>CFBundleIdentifier</key><string>org.imdtv.desktop</string>
<key>CFBundleName</key><string>IMD TV</string>
<key>CFBundleIconFile</key><string>imd-tv</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>$(sw_vers -productVersion | cut -d. -f1).0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
dylibbundler -od -b -x "$app/Contents/MacOS/imd-tv" -d "$app/Contents/libs" -p @executable_path/../libs/
# It gives mpv the same search path twice, and macOS 15 opens nothing with that. None is needed: every library is named by its place.
for f in "$app"/Contents/MacOS/imd-tv "$app"/Contents/libs/*; do
    while install_name_tool -delete_rpath @executable_path/../libs/ "$f" 2> /dev/null; do :; done
done
# Each library by itself: --deep passes over Contents/libs, and a Mac kills an app whose library was changed after it was signed.
codesign --force -s - "$app"/Contents/libs/*
codesign --force -s - "$app"
codesign --verify --strict "$app"/Contents/libs/* "$app"
out=target/macos
rm -rf "$out"
mkdir -p "$out"
python3 package/licences.py > "$out/THIRD-PARTY.txt"
cp -R "$app" LICENSE NOTICE app/ui/*-OFL.txt "$out/"
ditto -c -k "$out" dist/IMD-TV-macos-arm64.zip
ls -l dist
