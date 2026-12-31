#!/bin/sh
# Makes dist/imd-tv-proof-macos-arm64.zip, with mpv inside. Needs Homebrew, on an Apple silicon Mac.
set -eu
cd "$(dirname "$0")/.."
brew install mpv dylibbundler
export RUSTFLAGS="-L native=$(brew --prefix)/lib"
cargo test --release
cargo build --release
app="target/IMD TV Proof.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" dist
cp target/release/imd-tv-proof "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>imd-tv-proof</string>
<key>CFBundleIdentifier</key><string>com.imd-tv.proof</string>
<key>CFBundleName</key><string>IMD TV Proof</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.0.1</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
dylibbundler -od -b -x "$app/Contents/MacOS/imd-tv-proof" -d "$app/Contents/libs" -p @executable_path/../libs/
codesign --force --deep -s - "$app"
out=target/macos
rm -rf "$out"
mkdir -p "$out"
cp -R "$app" tools/streams.py TESTING.md "$out/"
ditto -c -k "$out" dist/imd-tv-proof-macos-arm64.zip
ls -l dist
