#!/bin/sh
set -eu

[ "$(uname -s)" = Darwin ] || { echo 'macOS에서 빌드하세요.' >&2; exit 1; }
cd "$(dirname "$0")"
base=$(pwd -P)
app="$base/target/release/Home Server Preview.app"
cargo build --release --locked --target-dir "$base/target"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 644 terminal-licenses.txt "$app/Contents/Resources/terminal-licenses.txt"
install -m 755 target/release/home-server-preview "$app/Contents/MacOS/home-server-preview"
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
sdk_version=$(xcrun --sdk macosx --show-sdk-version)
if [ "${sdk_version%%.*}" -ge 26 ]; then
    # macOS가 앱 실행 전에도 아이콘 스타일에 맞는 배경을 선택한다.
    xcrun actool "$base/icons/AppIcon.icon" --compile "$app/Contents/Resources" \
        --platform macosx --target-device mac --minimum-deployment-target 11.0 \
        --app-icon AppIcon --output-partial-info-plist "$base/target/release/icon-info.plist" \
        --output-format human-readable-text --warnings --notices
    plutil -insert CFBundleIconName -string AppIcon "$app/Contents/Info.plist"
else
    # 이전 SDK로 다시 빌드할 때 새 SDK에서 생성한 아이콘이 남지 않게 한다.
    rm -f "$app/Contents/Resources/Assets.car"
    install -m 644 icons/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
fi
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
printf '%s\n' "$app"
