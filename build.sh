#!/bin/bash
# Builds "Login Control.app" into ./build, with an ad hoc signature. Pass "debug" for a debug build,
# or "zip" for a release build plus the zip file that goes on a GitHub release.
set -euo pipefail
cd "$(dirname "$0")"
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
KIND="${1:-release}"
ZIP=""
if [ "$KIND" = zip ]; then KIND=release; ZIP=yes; fi
VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
# Without this, the finished app would contain the name of the home folder it was built in.
export RUSTFLAGS="--remap-path-prefix=$HOME=~"
if [ "$KIND" = release ]; then cargo build --release --bin LoginControl; else cargo build --bin LoginControl; fi
# Set OUT to build somewhere else, for example while the usual copy is open.
OUT="${OUT:-build}"
APP="$OUT/$KIND/Login Control.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp assets/AppIcon.icns "$APP/Contents/Resources/"
cp "target/$KIND/LoginControl" "$APP/Contents/MacOS/LoginControl"
cat > "$APP/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.jamalxcode.logincontrol</string>
<key>CFBundleName</key><string>Login Control</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>CFBundleExecutable</key><string>LoginControl</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppleEventsUsageDescription</key><string>Login Control uses System Events to change which apps open at login, only when you ask it to.</string>
</dict></plist>
P
codesign --force --sign - "$APP"
echo "Built: $APP"
if [ -n "$ZIP" ]; then
  rm -f "$OUT/LoginControl.zip"
  ditto -c -k --norsrc --noextattr --keepParent "$APP" "$OUT/LoginControl.zip"
  echo "Zipped: $OUT/LoginControl.zip"
fi
