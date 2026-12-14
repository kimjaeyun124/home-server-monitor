#!/bin/sh
set -eu

[ "$(uname -s)" = Darwin ] || { echo 'macOS에서 빌드하세요.' >&2; exit 1; }
cd "$(dirname "$0")"
base=$(pwd -P)
app="$base/target/release/Home Server Preview.app"
cargo build --release --locked --target-dir "$base/target"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 target/release/home-server-preview "$app/Contents/MacOS/home-server-preview"
install -m 644 ../desktop/src-tauri/icons/icon.icns "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.homeservermonitor.gpui-preview</string>
    <key>CFBundleName</key><string>Home Server Preview</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleExecutable</key><string>home-server-preview</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
printf '%s\n' "$app"
